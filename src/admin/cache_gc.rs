//! Cache garbage collection tool

use crate::cache::{CacheConfig, CacheEntry};
use crate::error::ExecError;
use serde::Serialize;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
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

    if !config.cache_dir.exists() {
        eprintln!(
            "Cache directory does not exist: {}",
            config.cache_dir.display()
        );
        return Ok(GcReport {
            dry_run: options.dry_run,
            ..Default::default()
        });
    }

    let db_path = config.cache_dir.join("index");
    let db = sled::open(&db_path).map_err(|e| {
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
        let blobs_dir = config.cache_dir.join("blobs");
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
        let current_size = calculate_cache_size(&config.cache_dir);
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
