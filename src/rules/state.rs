// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use dashmap::DashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StateEntryKey {
    scope: Option<String>,
    key: String,
}

#[derive(Clone)]
pub struct StateManager {
    counters: Arc<DashMap<StateEntryKey, CounterState>>,
    ttl: Duration,
}

#[derive(Debug, Clone)]
struct CounterState {
    count: u64,
    last_updated: Instant,
}

impl StateManager {
    /// Creates a new `StateManager` with a 1-hour TTL.
    #[must_use]
    pub fn new() -> Self {
        Self::with_ttl(Duration::from_hours(1))
    }

    /// Creates a new `StateManager` with a custom TTL.
    #[must_use]
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            counters: Arc::new(DashMap::new()),
            ttl,
        }
    }

    /// Increments the request count for a given unscoped key.
    #[must_use]
    pub fn increment_count(&self, key: &str) -> u64 {
        self.increment_scoped_opt(None, key)
    }

    /// Increments the request count for a key scoped to a specific endpoint.
    #[must_use]
    pub fn increment_scoped_count(&self, scope: &str, key: &str) -> u64 {
        self.increment_scoped_opt(Some(scope), key)
    }

    fn increment_scoped_opt(&self, scope: Option<&str>, key: &str) -> u64 {
        self.cleanup_expired();

        let now = Instant::now();
        let entry_key = StateEntryKey {
            scope: scope.map(str::to_string),
            key: key.to_string(),
        };

        let mut entry = self
            .counters
            .entry(entry_key)
            .or_insert_with(|| CounterState {
                count: 0,
                last_updated: now,
            });

        if now.duration_since(entry.last_updated) > self.ttl {
            entry.count = 0;
        }

        entry.count += 1;
        entry.last_updated = now;
        entry.count
    }

    /// Returns the request count for a given unscoped key without triggering a full cleanup scan.
    #[must_use]
    pub fn get_count(&self, key: &str) -> u64 {
        self.get_scoped_opt(None, key)
    }

    /// Returns the request count for a key scoped to a specific endpoint without triggering a full cleanup scan.
    #[must_use]
    pub fn get_scoped_count(&self, scope: &str, key: &str) -> u64 {
        self.get_scoped_opt(Some(scope), key)
    }

    fn get_scoped_opt(&self, scope: Option<&str>, key: &str) -> u64 {
        let now = Instant::now();
        let entry_key = StateEntryKey {
            scope: scope.map(str::to_string),
            key: key.to_string(),
        };

        self.counters.get(&entry_key).map_or(0, |entry| {
            if now.duration_since(entry.last_updated) > self.ttl {
                0
            } else {
                entry.count
            }
        })
    }

    /// Removes expired entries from the state.
    pub fn cleanup_expired(&self) {
        let now = Instant::now();
        self.counters
            .retain(|_, state| now.duration_since(state.last_updated) <= self.ttl);
    }

    /// Clears all tracked counters, returning the number of keys removed.
    #[must_use]
    pub fn reset_all(&self) -> usize {
        let count = self.counters.len();
        self.counters.clear();
        count
    }

    /// Removes all counters matching `key` across scopes, returning the number of entries removed.
    #[must_use]
    pub fn reset_matching(&self, key: &str) -> usize {
        let matching_keys: Vec<StateEntryKey> = self
            .counters
            .iter()
            .filter(|entry| entry.key().key == key)
            .map(|entry| entry.key().clone())
            .collect();

        let mut removed = 0;
        for entry_key in matching_keys {
            if self.counters.remove(&entry_key).is_some() {
                removed += 1;
            }
        }
        removed
    }

    /// Removes counters matching a single state key, returning `true` if any key existed.
    #[must_use]
    pub fn reset_key(&self, key: &str) -> bool {
        self.reset_matching(key) > 0
    }
}

impl Default for StateManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn test_increment_and_get_count() {
        let manager = StateManager::new();

        assert_eq!(manager.get_count("test"), 0);
        assert_eq!(manager.increment_count("test"), 1);
        assert_eq!(manager.increment_count("test"), 2);
        assert_eq!(manager.get_count("test"), 2);
    }

    #[test]
    fn test_cleanup_expired() {
        let manager = StateManager::with_ttl(Duration::from_millis(100));

        let _ = manager.increment_count("test1");
        let _ = manager.increment_count("test2");

        assert_eq!(manager.get_count("test1"), 1);
        assert_eq!(manager.get_count("test2"), 1);

        thread::sleep(Duration::from_millis(150));

        manager.cleanup_expired();

        assert_eq!(manager.get_count("test1"), 0);
        assert_eq!(manager.get_count("test2"), 0);
    }

    #[test]
    fn test_reset_all_and_reset_key() {
        let manager = StateManager::new();
        let _ = manager.increment_count("client-a");
        let _ = manager.increment_count("client-b");

        assert!(manager.reset_key("client-a"));
        assert!(!manager.reset_key("client-a"));
        assert_eq!(manager.get_count("client-a"), 0);
        assert_eq!(manager.get_count("client-b"), 1);

        assert_eq!(manager.reset_all(), 1);
        assert_eq!(manager.reset_all(), 0);
        assert_eq!(manager.get_count("client-b"), 0);
    }

    #[test]
    fn test_multiple_keys() {
        let manager = StateManager::new();

        let _ = manager.increment_count("key1");
        let _ = manager.increment_count("key2");
        let _ = manager.increment_count("key1");

        assert_eq!(manager.get_count("key1"), 2);
        assert_eq!(manager.get_count("key2"), 1);
    }

    #[test]
    fn test_concurrent_access() {
        let manager = StateManager::new();
        let mut handles = Vec::new();

        for i in 0..10 {
            let manager = manager.clone();
            handles.push(thread::spawn(move || {
                for _ in 0..100 {
                    let _ = manager.increment_count(&format!("key{}", i % 3));
                }
            }));
        }

        for handle in handles {
            handle.join().unwrap();
        }

        assert!(
            manager.get_count("key0") > 0
                || manager.get_count("key1") > 0
                || manager.get_count("key2") > 0
        );
    }

    #[test]
    fn test_scoped_isolation_and_reset_matching() {
        let manager = StateManager::new();

        assert_eq!(manager.increment_scoped_count("ep1", "127.0.0.1"), 1);
        assert_eq!(manager.increment_scoped_count("ep1", "127.0.0.1"), 2);
        assert_eq!(manager.increment_scoped_count("ep2", "127.0.0.1"), 1);
        assert_eq!(manager.increment_scoped_count("ep2", "other"), 1);

        assert_eq!(manager.get_scoped_count("ep1", "127.0.0.1"), 2);
        assert_eq!(manager.get_scoped_count("ep2", "127.0.0.1"), 1);
        assert_eq!(manager.get_count("127.0.0.1"), 0);

        assert_eq!(manager.reset_matching("127.0.0.1"), 2);
        assert_eq!(manager.get_scoped_count("ep1", "127.0.0.1"), 0);
        assert_eq!(manager.get_scoped_count("ep2", "127.0.0.1"), 0);
        assert_eq!(manager.get_scoped_count("ep2", "other"), 1);
    }

    #[test]
    fn test_get_count_respects_ttl_without_explicit_cleanup() {
        let manager = StateManager::with_ttl(Duration::from_millis(80));
        assert_eq!(manager.increment_scoped_count("ep", "k"), 1);
        assert_eq!(manager.get_scoped_count("ep", "k"), 1);

        thread::sleep(Duration::from_millis(120));

        assert_eq!(manager.get_scoped_count("ep", "k"), 0);
        assert_eq!(manager.increment_scoped_count("ep", "k"), 1);
    }
}
