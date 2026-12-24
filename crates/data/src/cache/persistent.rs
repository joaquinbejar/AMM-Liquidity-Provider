//! File-based persistent cache implementation.
//!
//! This module provides a file-based cache that persists data to disk.

use super::{Cache, CacheEntry};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::warn;

/// Name of the cache file.
const FILE_NAME: &str = "cache.json";

/// File-based persistent cache.
///
/// Entries live in memory, and every change writes the file again. The file is
/// replaced in one step, so an interrupted write never damages it. If several
/// processes share the directory, the last one to write wins.
#[derive(Debug)]
pub struct FileCache {
    /// Directory where the cache file is stored.
    cache_dir: PathBuf,
    /// Entries. The lock also covers the file.
    entries: Mutex<HashMap<String, SerializedEntry>>,
}

/// Cache file format.
#[derive(Serialize, Deserialize, Default)]
struct CacheFile<E> {
    entries: E,
}

/// Serialized cache entry.
#[derive(Debug, Serialize, Deserialize)]
struct SerializedEntry {
    data: Vec<u8>,
    expires_at: u64,
}

impl FileCache {
    /// Creates a new file cache in the specified directory.
    ///
    /// # Arguments
    /// * `cache_dir` - Directory to store the cache file
    ///
    /// # Errors
    /// Returns an error if the directory cannot be created
    pub fn new(cache_dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&cache_dir)?;

        let path = cache_dir.join(FILE_NAME);
        let entries = match fs::read(&path) {
            Ok(content) => serde_json::from_slice(&content)
                .map(|file: CacheFile<_>| file.entries)
                .unwrap_or_else(|e| {
                    warn!(path = %path.display(), error = %e, "Ignoring a damaged cache");
                    HashMap::new()
                }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(e),
        };

        Ok(Self {
            cache_dir,
            entries: Mutex::new(entries),
        })
    }

    /// Returns the cache directory path.
    #[must_use]
    pub fn cache_dir(&self) -> &PathBuf {
        &self.cache_dir
    }

    /// Removes expired entries from disk.
    pub fn cleanup_expired(&self) {
        let mut entries = self.lock();
        entries.retain(|_, entry| !entry.is_expired());
        self.save(&entries);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, SerializedEntry>> {
        // Every change of the map is a single call, so it is always consistent
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the file. A cache that cannot be saved still works in memory.
    fn save(&self, entries: &HashMap<String, SerializedEntry>) {
        if let Err(e) = self.try_save(entries) {
            warn!(directory = %self.cache_dir.display(), error = %e, "Failed to save the cache");
        }
    }

    fn try_save(&self, entries: &HashMap<String, SerializedEntry>) -> io::Result<()> {
        // In the same directory: renaming between file systems is not atomic
        let temporary = self
            .cache_dir
            .join(format!("{FILE_NAME}.{}.tmp", std::process::id()));
        let content = serde_json::to_vec(&CacheFile { entries })?;
        let result = fs::write(&temporary, content)
            .and_then(|()| fs::rename(&temporary, self.cache_dir.join(FILE_NAME)));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

impl SerializedEntry {
    fn is_expired(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.expires_at <= now
    }
}

impl Cache for FileCache {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.lock()
            .get(key)
            .filter(|entry| !entry.is_expired())
            .map(|entry| entry.data.clone())
    }

    fn set(&self, key: &str, value: Vec<u8>, ttl: Duration) {
        let CacheEntry {
            data, expires_at, ..
        } = CacheEntry::new(value, ttl);
        let mut entries = self.lock();
        entries.insert(key.to_string(), SerializedEntry { data, expires_at });
        self.save(&entries);
    }

    fn remove(&self, key: &str) {
        let mut entries = self.lock();
        if entries.remove(key).is_some() {
            self.save(&entries);
        }
    }

    fn clear(&self) {
        let mut entries = self.lock();
        entries.clear();
        self.save(&entries);
    }

    fn len(&self) -> usize {
        self.lock().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_file_cache_basic() {
        let dir = tempdir().unwrap();
        let cache = FileCache::new(dir.path().to_path_buf()).unwrap();

        cache.set("key1", vec![1, 2, 3], Duration::from_secs(3600));
        assert_eq!(cache.get("key1"), Some(vec![1, 2, 3]));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn test_file_cache_miss() {
        let dir = tempdir().unwrap();
        let cache = FileCache::new(dir.path().to_path_buf()).unwrap();

        assert_eq!(cache.get("nonexistent"), None);
    }

    #[test]
    fn test_file_cache_remove() {
        let dir = tempdir().unwrap();
        let cache = FileCache::new(dir.path().to_path_buf()).unwrap();

        cache.set("key1", vec![1, 2, 3], Duration::from_secs(3600));
        assert!(cache.contains("key1"));

        cache.remove("key1");
        assert!(!cache.contains("key1"));
    }

    #[test]
    fn test_file_cache_clear() {
        let dir = tempdir().unwrap();
        let cache = FileCache::new(dir.path().to_path_buf()).unwrap();

        cache.set("key1", vec![1], Duration::from_secs(3600));
        cache.set("key2", vec![2], Duration::from_secs(3600));

        assert_eq!(cache.len(), 2);

        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn test_file_cache_expiration() {
        let dir = tempdir().unwrap();
        let cache = FileCache::new(dir.path().to_path_buf()).unwrap();

        // Set with 0 TTL (immediately expired)
        cache.set("expired", vec![1, 2, 3], Duration::from_secs(0));

        // Should not return expired entry
        assert_eq!(cache.get("expired"), None);
    }

    #[test]
    fn a_damaged_file_is_ignored_and_replaced() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(FILE_NAME), "{\"entries\": {").unwrap();

        let cache = FileCache::new(dir.path().to_path_buf()).unwrap();
        assert!(cache.is_empty());
        cache.set("key", vec![1], Duration::from_secs(3600));

        let reopened = FileCache::new(dir.path().to_path_buf()).unwrap();
        assert_eq!(reopened.get("key"), Some(vec![1]));
        // No temporary files left behind
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn concurrent_writes_are_all_kept() {
        let dir = tempdir().unwrap();
        let cache = FileCache::new(dir.path().to_path_buf()).unwrap();

        std::thread::scope(|scope| {
            for i in 0..16_u8 {
                let cache = &cache;
                scope.spawn(move || cache.set(&i.to_string(), vec![i], Duration::from_secs(60)));
            }
        });

        let reopened = FileCache::new(dir.path().to_path_buf()).unwrap();
        assert_eq!(reopened.len(), 16);
    }

    #[test]
    fn test_file_cache_persistence() {
        let dir = tempdir().unwrap();
        let cache_path = dir.path().to_path_buf();

        // Create cache and add data
        {
            let cache = FileCache::new(cache_path.clone()).unwrap();
            cache.set("persistent", vec![1, 2, 3], Duration::from_secs(3600));
        }

        // Create new cache instance and verify data persists
        {
            let cache = FileCache::new(cache_path).unwrap();
            assert_eq!(cache.get("persistent"), Some(vec![1, 2, 3]));
        }
    }
}
