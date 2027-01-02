//! Cache garbage collection tool

use crate::cache::{CacheConfig, CacheEntry};
use crate::error::ExecError;
use serde::Serialize;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};
use tracing::{debug, info, warn};

/// Garbage collection options
#[derive(Debug, Clone, Default)]
pub struct GcOptions {
    /// Dry run (don't actually delete)
    pub dry_run: bool,
    /// Maximum age in days (None = no age limit)
    pub max_age_days: Option<u64>,
    /// Maximum size in bytes (None = no size limit)
    pub max_size_bytes: Option<u64>,
    /// Remove orphaned blobs (not referenced by any entry)
    pub remove_orphans: bool,
}

/// Garbage collection report
#[derive(Debug, Default, Serialize)]
pub struct GcReport {
    /// Number of expired entries removed
    pub expired_entries: u64,
    /// Bytes from expired entries
    pub expired_bytes: u64,
    /// Number of orphaned blobs removed
    pub orphan_blobs: u64,
    /// Bytes from orphaned blobs
    pub orphan_bytes: u64,
    /// Number of entries evicted for size
    pub evicted_entries: u64,
    /// Bytes evicted for size
    pub evicted_bytes: u64,
    /// Whether this was a dry run
    pub dry_run: bool,
}

/// Run cache garbage collection
pub fn run_cache_gc(options: GcOptions, verbose: bool) -> Result<GcReport, ExecError> {
    let config = CacheConfig::from_env();
    gc_cache_dir(&config.cache_dir, options, verbose)
}

/// How long [`open_index`] keeps retrying while the index lock is held.
const INDEX_LOCK_WAIT: Duration = Duration::from_secs(2);

/// Open the sled index at `path`, waiting briefly if its lock is still held.
///
/// sled can hold its exclusive file lock for a short while after the last
/// `Db` handle is dropped, so reopening an index in the same process right
/// after closing it can fail with "could not acquire lock". Retry that error
/// for up to [`INDEX_LOCK_WAIT`] before giving up; any other error, or a lock
/// that stays held (for example by a running daemon), is returned as is.
fn open_index(path: &std::path::Path) -> sled::Result<sled::Db> {
    let deadline = Instant::now() + INDEX_LOCK_WAIT;
    loop {
        match sled::open(path) {
            Err(sled::Error::Io(e))
                if e.to_string().contains("could not acquire lock")
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

/// Run cache garbage collection on the cache rooted at `cache_dir`.
fn gc_cache_dir(
    cache_dir: &std::path::Path,
    options: GcOptions,
    verbose: bool,
) -> Result<GcReport, ExecError> {
    if !cache_dir.exists() {
        eprintln!("Cache directory does not exist: {}", cache_dir.display());
        return Ok(GcReport {
            dry_run: options.dry_run,
            ..Default::default()
        });
    }

    let db_path = cache_dir.join("index");
    let db = open_index(&db_path).map_err(|e| {
        ExecError::SpawnError(std::io::Error::other(format!(
            "failed to open cache db: {}",
            e
        )))
    })?;

    let mut report = GcReport {
        dry_run: options.dry_run,
        ..Default::default()
    };

    let now = SystemTime::now();

    // Collect all referenced blob hashes
    let mut referenced_hashes: HashSet<String> = HashSet::new();
    let mut entries_to_remove: Vec<Vec<u8>> = Vec::new();

    // Phase 1: Find expired entries
    if let Some(max_age_days) = options.max_age_days {
        let max_age = Duration::from_secs(max_age_days * 86400);

        for (key, value) in db.iter().flatten() {
            match CacheEntry::deserialize(&value) {
                Ok(entry) => {
                    let age = now.duration_since(entry.created).unwrap_or_default();

                    if age > max_age {
                        report.expired_entries += 1;
                        report.expired_bytes += value.len() as u64;
                        entries_to_remove.push(key.to_vec());
                        if verbose {
                            debug!(
                                "Expired entry: {} (age: {} days)",
                                String::from_utf8_lossy(&key),
                                age.as_secs() / 86400
                            );
                        }
                    } else {
                        // Track referenced hashes
                        for (_, hash) in &entry.outputs {
                            referenced_hashes.insert(hash.clone());
                        }
                    }
                }
                Err(e) => {
                    warn!("Failed to deserialize cache entry: {}", e);
                }
            }
        }
    } else {
        // Just collect all referenced hashes
        for (_, value) in db.iter().flatten() {
            match CacheEntry::deserialize(&value) {
                Ok(entry) => {
                    for (_, hash) in &entry.outputs {
                        referenced_hashes.insert(hash.clone());
                    }
                }
                Err(e) => {
                    warn!("Failed to deserialize cache entry: {}", e);
                }
            }
        }
    }

    // Remove expired entries
    if !options.dry_run {
        for key in &entries_to_remove {
            if let Err(e) = db.remove(key) {
                eprintln!("Failed to remove entry: {}", e);
            }
        }
    }

    // Phase 2: Find orphaned blobs
    if options.remove_orphans {
        let blobs_dir = cache_dir.join("blobs");
        if blobs_dir.exists() {
            let orphans = find_orphan_blobs(&blobs_dir, &referenced_hashes);

            for (path, size) in &orphans {
                report.orphan_blobs += 1;
                report.orphan_bytes += size;

                if !options.dry_run {
                    if let Err(e) = std::fs::remove_file(path) {
                        eprintln!("Failed to remove blob {:?}: {}", path, e);
                    } else if verbose {
                        debug!("Removed orphan blob: {:?}", path);
                    }
                }
            }
        }
    }

    // Phase 3: LRU eviction if over max size
    if let Some(max_size) = options.max_size_bytes {
        let current_size = calculate_cache_size(cache_dir);
        if current_size > max_size {
            let to_free = current_size - max_size;
            let evicted = evict_lru(&db, to_free, options.dry_run)?;
            report.evicted_entries = evicted.0;
            report.evicted_bytes = evicted.1;
        }
    }

    // Flush database
    if !options.dry_run {
        let _ = db.flush();
    }

    // Print summary
    let action = if options.dry_run {
        "Would remove"
    } else {
        "Removed"
    };
    info!(
        "GC complete: {} {} expired entries ({} bytes), {} orphan blobs ({} bytes), {} evicted ({} bytes)",
        action,
        report.expired_entries,
        report.expired_bytes,
        report.orphan_blobs,
        report.orphan_bytes,
        report.evicted_entries,
        report.evicted_bytes
    );

    Ok(report)
}

fn find_orphan_blobs(dir: &std::path::Path, referenced: &HashSet<String>) -> Vec<(PathBuf, u64)> {
    let mut orphans = Vec::new();

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                orphans.extend(find_orphan_blobs(&path, referenced));
            } else if path.is_file() {
                if let Some(hash) = path.file_name().and_then(|n| n.to_str()) {
                    if !referenced.contains(hash) {
                        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                        orphans.push((path, size));
                    }
                }
            }
        }
    }

    orphans
}

fn calculate_cache_size(cache_dir: &std::path::Path) -> u64 {
    let mut size = 0u64;

    let db_path = cache_dir.join("index");
    if db_path.exists() {
        if let Ok(db) = sled::open(&db_path) {
            size += db.size_on_disk().unwrap_or(0);
        }
    }

    let blobs_dir = cache_dir.join("blobs");
    if blobs_dir.exists() {
        size += dir_size(&blobs_dir);
    }

    size
}

fn dir_size(dir: &std::path::Path) -> u64 {
    let mut size = 0u64;

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                size += dir_size(&path);
            } else if path.is_file() {
                size += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }

    size
}

fn evict_lru(db: &sled::Db, bytes_to_free: u64, dry_run: bool) -> Result<(u64, u64), ExecError> {
    // Collect entries with their creation time
    let mut entries: Vec<(Vec<u8>, SystemTime, u64)> = Vec::new();

    for (key, value) in db.iter().flatten() {
        match CacheEntry::deserialize(&value) {
            Ok(entry) => {
                entries.push((key.to_vec(), entry.created, value.len() as u64));
            }
            Err(e) => {
                warn!("Failed to deserialize cache entry during eviction: {}", e);
            }
        }
    }

    // Sort by creation time (oldest first)
    entries.sort_by_key(|(_, created, _)| *created);

    let mut freed = 0u64;
    let mut count = 0u64;

    for (key, _, size) in entries {
        if freed >= bytes_to_free {
            break;
        }

        if !dry_run {
            if let Err(e) = db.remove(&key) {
                eprintln!("Failed to evict entry: {}", e);
                continue;
            }
        }

        freed += size;
        count += 1;
    }

    Ok((count, freed))
}

/// Format a short human-readable summary of a garbage collection run.
pub fn format_gc_report(report: &GcReport) -> String {
    use crate::admin::cache_stats::format_bytes;

    let (title, verb) = if report.dry_run {
        ("Cache GC (dry run, nothing removed)", "would remove")
    } else {
        ("Cache GC", "removed")
    };
    let total_entries = report.expired_entries + report.orphan_blobs + report.evicted_entries;
    let total_bytes = report.expired_bytes + report.orphan_bytes + report.evicted_bytes;

    format!(
        "{title}\n  \
         Expired entries: {} ({})\n  \
         Orphan blobs:    {} ({})\n  \
         Evicted entries: {} ({})\n  \
         Total {verb}: {} items, {}",
        report.expired_entries,
        format_bytes(report.expired_bytes),
        report.orphan_blobs,
        format_bytes(report.orphan_bytes),
        report.evicted_entries,
        format_bytes(report.evicted_bytes),
        total_entries,
        format_bytes(total_bytes),
    )
}

#[cfg(test)]
mod report_tests {
    use super::*;

    #[test]
    fn summary_lists_each_category_and_total() {
        let report = GcReport {
            expired_entries: 2,
            expired_bytes: 300,
            orphan_blobs: 1,
            orphan_bytes: 2048,
            evicted_entries: 0,
            evicted_bytes: 0,
            dry_run: false,
        };

        let text = format_gc_report(&report);

        assert!(text.starts_with("Cache GC\n"), "{text}");
        assert!(text.contains("Expired entries: 2 (300 B)"), "{text}");
        assert!(text.contains("Orphan blobs:    1 (2.0 KB)"), "{text}");
        assert!(text.contains("Evicted entries: 0 (0 B)"), "{text}");
        assert!(text.contains("Total removed: 3 items, 2.3 KB"), "{text}");
    }

    #[test]
    fn summary_says_when_it_was_a_dry_run() {
        let report = GcReport {
            expired_entries: 1,
            expired_bytes: 10,
            dry_run: true,
            ..Default::default()
        };

        let text = format_gc_report(&report);

        assert!(text.contains("dry run, nothing removed"), "{text}");
        assert!(text.contains("Total would remove: 1 items, 10 B"), "{text}");
    }

    #[test]
    fn report_serializes_as_one_json_object() {
        let report = GcReport {
            orphan_blobs: 4,
            dry_run: true,
            ..Default::default()
        };

        let value: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&report).unwrap()).unwrap();

        assert_eq!(value["orphan_blobs"], 4);
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["expired_entries"], 0);
    }
}

#[cfg(test)]
mod gc_tests {
    use super::*;
    use std::path::Path;
    use tempfile::TempDir;

    const DAY: u64 = 86400;

    fn entry(hash: &str, age_days: u64) -> CacheEntry {
        CacheEntry {
            command: format!("cc -o out-{hash}"),
            outputs: vec![(PathBuf::from(format!("out-{hash}")), hash.to_string())],
            created: SystemTime::now() - Duration::from_secs(age_days * DAY),
        }
    }

    fn write_blob(cache_dir: &Path, hash: &str, size: usize) {
        let dir = cache_dir.join("blobs").join(&hash[..2]);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(hash), vec![b'x'; size]).unwrap();
    }

    fn blob_exists(cache_dir: &Path, hash: &str) -> bool {
        cache_dir.join("blobs").join(&hash[..2]).join(hash).exists()
    }

    /// A cache with two fresh entries, one 30-day-old entry, their three
    /// blobs and one orphan blob that no entry references.
    fn sample_cache() -> TempDir {
        let tmp = TempDir::new().unwrap();
        let db = open_index(&tmp.path().join("index")).unwrap();
        for (key, hash, age) in [
            ("fresh1", "aa11", 1),
            ("fresh2", "bb22", 2),
            ("old", "cc33", 30),
        ] {
            db.insert(key, entry(hash, age).serialize().unwrap())
                .unwrap();
            write_blob(tmp.path(), hash, 10);
        }
        db.flush().unwrap();
        drop(db);
        write_blob(tmp.path(), "dd44", 25);
        tmp
    }

    fn keys(cache_dir: &Path) -> Vec<String> {
        let db = open_index(&cache_dir.join("index")).unwrap();
        db.iter()
            .keys()
            .map(|k| String::from_utf8(k.unwrap().to_vec()).unwrap())
            .collect()
    }

    #[test]
    fn open_index_waits_for_a_lock_that_is_released() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("index");
        let held = sled::open(&path).unwrap();
        assert!(sled::open(&path).is_err(), "index should be locked");

        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        let reopened = open_index(&path);
        releaser.join().unwrap();

        assert!(reopened.is_ok(), "{:?}", reopened.err());
    }

    #[test]
    fn expired_entries_are_removed_and_newer_ones_kept() {
        let cache = sample_cache();
        let options = GcOptions {
            max_age_days: Some(7),
            ..Default::default()
        };

        let report = gc_cache_dir(cache.path(), options, false).unwrap();

        assert_eq!(report.expired_entries, 1);
        assert!(report.expired_bytes > 0);
        assert_eq!(keys(cache.path()), vec!["fresh1", "fresh2"]);
        // Orphans are left alone unless remove_orphans is set.
        assert_eq!(report.orphan_blobs, 0);
        assert!(blob_exists(cache.path(), "dd44"));
    }

    #[test]
    fn orphan_blobs_are_removed_when_requested() {
        let cache = sample_cache();
        let options = GcOptions {
            remove_orphans: true,
            ..Default::default()
        };

        let report = gc_cache_dir(cache.path(), options, false).unwrap();

        assert_eq!(report.orphan_blobs, 1);
        assert_eq!(report.orphan_bytes, 25);
        assert!(!blob_exists(cache.path(), "dd44"));
        for hash in ["aa11", "bb22", "cc33"] {
            assert!(blob_exists(cache.path(), hash), "{hash} was removed");
        }
        assert_eq!(keys(cache.path()).len(), 3);
    }

    #[test]
    fn blobs_of_expired_entries_become_orphans() {
        let cache = sample_cache();
        let options = GcOptions {
            max_age_days: Some(7),
            remove_orphans: true,
            ..Default::default()
        };

        let report = gc_cache_dir(cache.path(), options, false).unwrap();

        assert_eq!(report.expired_entries, 1);
        assert_eq!(report.orphan_blobs, 2);
        assert!(!blob_exists(cache.path(), "cc33"));
        assert!(!blob_exists(cache.path(), "dd44"));
        assert!(blob_exists(cache.path(), "aa11"));
        assert!(blob_exists(cache.path(), "bb22"));
    }

    #[test]
    fn dry_run_reports_the_same_counts_but_deletes_nothing() {
        let options = GcOptions {
            max_age_days: Some(7),
            remove_orphans: true,
            ..Default::default()
        };

        let cache = sample_cache();
        let dry = gc_cache_dir(
            cache.path(),
            GcOptions {
                dry_run: true,
                ..options.clone()
            },
            false,
        )
        .unwrap();

        assert!(dry.dry_run);
        assert_eq!(keys(cache.path()).len(), 3);
        for hash in ["aa11", "bb22", "cc33", "dd44"] {
            assert!(blob_exists(cache.path(), hash), "dry run removed {hash}");
        }

        let real = gc_cache_dir(cache.path(), options, false).unwrap();
        assert!(!real.dry_run);
        assert_eq!(dry.expired_entries, real.expired_entries);
        assert_eq!(dry.expired_bytes, real.expired_bytes);
        assert_eq!(dry.orphan_blobs, real.orphan_blobs);
        assert_eq!(dry.orphan_bytes, real.orphan_bytes);
    }

    #[test]
    fn evict_lru_removes_oldest_entries_first() {
        let tmp = TempDir::new().unwrap();
        let db = sled::open(tmp.path().join("index")).unwrap();
        // Same-length commands, so every serialized entry has the same size.
        for (key, hash, age) in [("mid", "bb22", 5), ("new", "cc33", 1), ("old", "aa11", 9)] {
            db.insert(key, entry(hash, age).serialize().unwrap())
                .unwrap();
        }
        let one_entry = db.get("old").unwrap().unwrap().len() as u64;

        // Freeing one entry's worth removes only the oldest.
        assert_eq!(evict_lru(&db, one_entry, false).unwrap(), (1, one_entry));
        assert!(db.get("old").unwrap().is_none());
        assert!(db.get("mid").unwrap().is_some());

        // A little more than one entry's worth removes the next two oldest.
        assert_eq!(
            evict_lru(&db, one_entry + 1, false).unwrap(),
            (2, 2 * one_entry)
        );
        assert!(db.get("mid").unwrap().is_none());
        assert!(db.get("new").unwrap().is_none());
    }

    #[test]
    fn evict_lru_dry_run_keeps_entries() {
        let tmp = TempDir::new().unwrap();
        let db = sled::open(tmp.path().join("index")).unwrap();
        db.insert("old", entry("aa11", 9).serialize().unwrap())
            .unwrap();
        db.insert("new", entry("bb22", 1).serialize().unwrap())
            .unwrap();

        let (count, freed) = evict_lru(&db, u64::MAX, true).unwrap();

        assert_eq!(count, 2);
        assert!(freed > 0);
        assert_eq!(db.len(), 2);
    }

    #[test]
    fn max_size_evicts_entries_when_cache_is_too_big() {
        let cache = sample_cache();
        let options = GcOptions {
            max_size_bytes: Some(1),
            ..Default::default()
        };

        let report = gc_cache_dir(cache.path(), options, false).unwrap();

        assert!(report.evicted_entries > 0);
        assert!(report.evicted_bytes > 0);
        assert_eq!(keys(cache.path()).len() as u64, 3 - report.evicted_entries);
    }

    #[test]
    fn missing_cache_dir_is_not_an_error() {
        let tmp = TempDir::new().unwrap();
        let report = gc_cache_dir(
            &tmp.path().join("nope"),
            GcOptions {
                dry_run: true,
                ..Default::default()
            },
            false,
        )
        .unwrap();
        assert!(report.dry_run);
        assert_eq!(
            report.expired_entries + report.orphan_blobs + report.evicted_entries,
            0
        );
    }
}
