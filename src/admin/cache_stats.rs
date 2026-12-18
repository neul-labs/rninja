//! Cache statistics tool

use crate::cache::{CacheConfig, CacheEntry};
use crate::error::ExecError;
use serde::Serialize;
use std::time::{Duration, SystemTime};

/// Cache statistics report
#[derive(Debug, Serialize)]
pub struct CacheStatsReport {
    /// Cache directory path
    pub cache_dir: String,
    /// Number of index entries
    pub index_entries: u64,
    /// Size of index database on disk
    pub index_size_bytes: u64,
    /// Number of blobs
    pub blob_count: u64,
    /// Total size of blobs
    pub blob_size_bytes: u64,
    /// Age distribution of entries
    pub age_distribution: AgeDistribution,
}

/// Age distribution of cache entries
#[derive(Debug, Default, Serialize)]
pub struct AgeDistribution {
    pub under_1h: EntryBucket,
    pub under_1d: EntryBucket,
    pub under_1w: EntryBucket,
    pub over_1w: EntryBucket,
}

/// A bucket of entries
#[derive(Debug, Default, Serialize)]
pub struct EntryBucket {
    pub count: u64,
    pub size_bytes: u64,
}

/// Run the cache-stats tool
pub fn run_cache_stats(_verbose: bool, json: bool) -> Result<(), ExecError> {
    let config = CacheConfig::from_env();

    if !config.cache_dir.exists() {
        if json {
            println!(r#"{{"error": "cache directory does not exist"}}"#);
        } else {
            eprintln!(
                "Cache directory does not exist: {}",
                config.cache_dir.display()
            );
        }
        return Ok(());
    }

    let (mut report, db) = read_cache_usage(&config.cache_dir)?;
    if let Some(db) = db {
        report.age_distribution = age_distribution(&db);
    }

    // Output
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(s) => println!("{}", s),
            Err(e) => {
                eprintln!("Error serializing cache stats report: {}", e);
                return Err(ExecError::SpawnError(std::io::Error::other(format!(
                    "serialization error: {}",
                    e
                ))));
            }
        }
    } else {
        print_human_readable(&report);
    }

    Ok(())
}

/// Read persisted usage without creating an index in a new cache directory.
fn read_cache_usage(
    cache_dir: &std::path::Path,
) -> Result<(CacheStatsReport, Option<sled::Db>), ExecError> {
    let index = cache_dir.join("index");
    let db = if index.try_exists().map_err(ExecError::SpawnError)? {
        Some(sled::open(index).map_err(|e| {
            ExecError::SpawnError(std::io::Error::other(format!(
                "failed to open cache db: {e}"
            )))
        })?)
    } else {
        None
    };
    let (blob_count, blob_size_bytes) = count_files(&cache_dir.join("blobs"))?;
    let index_size_bytes = db
        .as_ref()
        .map(sled::Db::size_on_disk)
        .transpose()
        .map_err(|e| ExecError::SpawnError(std::io::Error::other(e)))?
        .unwrap_or(0);
    let report = CacheStatsReport {
        cache_dir: cache_dir.display().to_string(),
        index_entries: db.as_ref().map_or(0, |db| db.len() as u64),
        index_size_bytes,
        blob_count,
        blob_size_bytes,
        age_distribution: AgeDistribution::default(),
    };
    Ok((report, db))
}

fn age_distribution(db: &sled::Db) -> AgeDistribution {
    let mut distribution = AgeDistribution::default();
    let now = SystemTime::now();
    for (_, value) in db.iter().flatten() {
        if let Ok(entry) = CacheEntry::deserialize(&value) {
            let age = now.duration_since(entry.created).unwrap_or_default();
            let size = value.len() as u64;

            if age < Duration::from_secs(3600) {
                distribution.under_1h.count += 1;
                distribution.under_1h.size_bytes += size;
            } else if age < Duration::from_secs(86400) {
                distribution.under_1d.count += 1;
                distribution.under_1d.size_bytes += size;
            } else if age < Duration::from_secs(604800) {
                distribution.under_1w.count += 1;
                distribution.under_1w.size_bytes += size;
            } else {
                distribution.over_1w.count += 1;
                distribution.over_1w.size_bytes += size;
            }
        }
    }

    distribution
}

pub(crate) fn count_files(dir: &std::path::Path) -> Result<(u64, u64), ExecError> {
    let mut count = 0;
    let mut size = 0;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(e) => return Err(ExecError::SpawnError(e)),
    };
    for entry in entries {
        let result = entry.and_then(|entry| entry.metadata().map(|metadata| (entry, metadata)));
        let (entry, metadata) = match result {
            Ok(pair) => pair,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(ExecError::SpawnError(e)),
        };
        if metadata.is_dir() {
            let (c, s) = count_files(&entry.path())?;
            count += c;
            size += s;
        } else if metadata.is_file() {
            count += 1;
            size += metadata.len();
        }
    }
    Ok((count, size))
}

fn print_human_readable(report: &CacheStatsReport) {
    println!("Cache Statistics:");
    println!("  Location:      {}", report.cache_dir);
    println!("  Index entries: {}", report.index_entries);
    println!("  Index size:    {}", format_bytes(report.index_size_bytes));
    println!("  Blob count:    {}", report.blob_count);
    println!("  Blob size:     {}", format_bytes(report.blob_size_bytes));
    println!();
    println!("  Age distribution:");
    println!(
        "    < 1 hour:  {} entries ({})",
        report.age_distribution.under_1h.count,
        format_bytes(report.age_distribution.under_1h.size_bytes)
    );
    println!(
        "    < 1 day:   {} entries ({})",
        report.age_distribution.under_1d.count,
        format_bytes(report.age_distribution.under_1d.size_bytes)
    );
    println!(
        "    < 1 week:  {} entries ({})",
        report.age_distribution.under_1w.count,
        format_bytes(report.age_distribution.under_1w.size_bytes)
    );
    println!(
        "    > 1 week:  {} entries ({})",
        report.age_distribution.over_1w.count,
        format_bytes(report.age_distribution.over_1w.size_bytes)
    );
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}
