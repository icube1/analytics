//! On-disk + in-memory cache for market benchmark data.
//! Port of `lib/market-data/cache.ts` (`market-benchmark-cache.json`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::market_data::moex::DailyClose;

const CACHE_FILE: &str = "market-benchmark-cache.json";

/// Serialized shape mirrors the Next cache file exactly (camelCase keys).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketDataCacheFile {
    pub cache_date: String,
    pub fetched_at: String,
    #[serde(default)]
    pub indices: HashMap<String, Vec<DailyClose>>,
    #[serde(default)]
    pub fx_dates: HashMap<String, HashMap<String, f64>>,
}

impl MarketDataCacheFile {
    pub fn new_today() -> Self {
        Self {
            cache_date: today_iso(),
            fetched_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            indices: HashMap::new(),
            fx_dates: HashMap::new(),
        }
    }
}

pub fn today_iso() -> String {
    Utc::now().date_naive().format("%Y-%m-%d").to_string()
}

/// TTL matches Next: a cache is fresh only until the end of the current UTC day.
pub fn is_cache_fresh(cache: Option<&MarketDataCacheFile>) -> bool {
    cache.is_some_and(|c| c.cache_date == today_iso())
}

#[derive(Clone)]
pub struct CacheStore {
    inner: Arc<CacheStoreInner>,
}

struct CacheStoreInner {
    /// Resolved cache file path, or `None` when no candidate dir is writable
    /// (then the cache degrades to in-memory only, like Next).
    path: Option<PathBuf>,
    memory: Mutex<Option<MarketDataCacheFile>>,
}

impl CacheStore {
    pub fn new(candidate_dirs: Vec<PathBuf>) -> Self {
        Self {
            inner: Arc::new(CacheStoreInner {
                path: resolve_cache_path(&candidate_dirs),
                memory: Mutex::new(None),
            }),
        }
    }

    /// Returns the fresh cache from memory, then disk, then whatever is in
    /// memory (possibly stale) — mirroring Next's read order.
    pub fn read(&self) -> Option<MarketDataCacheFile> {
        let mut memory = self.inner.memory.lock().expect("cache mutex poisoned");

        if is_cache_fresh(memory.as_ref()) {
            return memory.clone();
        }

        if let Some(path) = &self.inner.path {
            if path.exists() {
                if let Ok(contents) = fs::read_to_string(path) {
                    if let Ok(parsed) = serde_json::from_str::<MarketDataCacheFile>(&contents) {
                        if is_cache_fresh(Some(&parsed)) {
                            *memory = Some(parsed.clone());
                            return Some(parsed);
                        }
                    }
                }
            }
        }

        memory.clone()
    }

    pub fn write(&self, cache: MarketDataCacheFile) {
        {
            let mut memory = self.inner.memory.lock().expect("cache mutex poisoned");
            *memory = Some(cache.clone());
        }

        if let Some(path) = &self.inner.path {
            if let Ok(json) = serde_json::to_string_pretty(&cache) {
                let _ = fs::write(path, format!("{json}\n"));
            }
        }
    }

    /// Only for tests.
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }
}

fn resolve_cache_path(candidate_dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in candidate_dirs {
        if fs::create_dir_all(dir).is_err() {
            continue;
        }
        let probe = dir.join(".market-cache-write-probe");
        if fs::write(&probe, "ok").is_err() {
            continue;
        }
        let _ = fs::remove_file(&probe);
        return Some(dir.join(CACHE_FILE));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn cache_with_date(cache_date: &str) -> MarketDataCacheFile {
        MarketDataCacheFile {
            cache_date: cache_date.to_owned(),
            fetched_at: "2026-01-01T00:00:00.000Z".to_owned(),
            indices: HashMap::new(),
            fx_dates: HashMap::new(),
        }
    }

    #[test]
    fn freshness_tracks_today() {
        assert!(is_cache_fresh(Some(&MarketDataCacheFile::new_today())));
        assert!(!is_cache_fresh(Some(&cache_with_date("2000-01-01"))));
        assert!(!is_cache_fresh(None));
    }

    #[test]
    fn write_then_read_roundtrips_through_disk() {
        let dir = tempdir().unwrap();
        let store = CacheStore::new(vec![dir.path().to_path_buf()]);
        assert!(store.path().is_some());

        let cache = MarketDataCacheFile::new_today();
        store.write(cache.clone());

        let reloaded = CacheStore::new(vec![dir.path().to_path_buf()]);
        assert_eq!(reloaded.read().as_ref(), Some(&cache));
    }

    #[test]
    fn corrupt_cache_file_is_ignored() {
        let dir = tempdir().unwrap();
        let store = CacheStore::new(vec![dir.path().to_path_buf()]);
        let path = store.path().unwrap().to_path_buf();
        fs::write(&path, "{ not valid json").unwrap();

        assert_eq!(store.read(), None);
    }

    #[test]
    fn unwritable_dir_falls_back_to_memory() {
        // A file path (not a dir) cannot be created as a directory, so
        // resolution must yield `None` and writes must not panic.
        let dir = tempdir().unwrap();
        let file = dir.path().join("not-a-dir");
        fs::write(&file, "x").unwrap();

        let store = CacheStore::new(vec![file]);
        assert!(store.path().is_none());
        store.write(MarketDataCacheFile::new_today());
        assert!(store.read().is_some());
    }
}
