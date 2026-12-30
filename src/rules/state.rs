// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use dashmap::DashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Default maximum number of tracked state entries before oldest entries are evicted.
pub const DEFAULT_MAX_STATE_ENTRIES: usize = 100_000;
const CLEANUP_INTERVAL: Duration = Duration::from_secs(60);
const CLEANUP_OP_STRIDE: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StateEntryKey {
    session: Option<String>,
    scope: Option<String>,
    key: String,
}

#[derive(Clone)]
pub struct StateManager {
    counters: Arc<DashMap<StateEntryKey, CounterState>>,
    ttl: Duration,
    max_entries: usize,
    ops_since_cleanup: Arc<AtomicU64>,
    last_cleanup: Arc<Mutex<Instant>>,
    capacity_lock: Arc<Mutex<()>>,
}

#[derive(Debug, Clone)]
struct CounterState {
    count: u64,
    last_updated: Instant,
}

impl StateManager {
    /// Creates a new `StateManager` with a 1-hour TTL and [`DEFAULT_MAX_STATE_ENTRIES`] capacity.
    #[must_use]
    pub fn new() -> Self {
        Self::with_ttl(Duration::from_hours(1))
    }

    /// Creates a new `StateManager` with a custom TTL and [`DEFAULT_MAX_STATE_ENTRIES`] capacity.
    #[must_use]
    pub fn with_ttl(ttl: Duration) -> Self {
        Self::with_ttl_and_capacity(ttl, DEFAULT_MAX_STATE_ENTRIES)
    }

    /// Creates a new `StateManager` with a custom TTL and maximum entry capacity.
    #[must_use]
    pub fn with_ttl_and_capacity(ttl: Duration, max_entries: usize) -> Self {
        Self {
            counters: Arc::new(DashMap::new()),
            ttl,
            max_entries,
            ops_since_cleanup: Arc::new(AtomicU64::new(0)),
            last_cleanup: Arc::new(Mutex::new(Instant::now())),
            capacity_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Returns the number of entries currently stored in the state map.
    #[must_use]
    pub fn len(&self) -> usize {
        let _cap_guard = self
            .capacity_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.counters.len()
    }

    /// Returns `true` if no entries are currently stored in the state map.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counters.is_empty()
    }

    /// Increments the request count for a given unscoped key.
    #[must_use]
    pub fn increment_count(&self, key: &str) -> u64 {
        self.increment_scoped_opt(None, None, key)
    }

    /// Increments the request count for a key scoped to a specific endpoint.
    #[must_use]
    pub fn increment_scoped_count(&self, scope: &str, key: &str) -> u64 {
        self.increment_scoped_opt(None, Some(scope), key)
    }

    /// Increments the request count for a key scoped to an optional session and endpoint.
    #[must_use]
    pub fn increment_session_scoped_count(
        &self,
        session: Option<&str>,
        scope: &str,
        key: &str,
    ) -> u64 {
        self.increment_scoped_opt(session, Some(scope), key)
    }

    fn maybe_cleanup_expired(&self, now: Instant) {
        let ops = self.ops_since_cleanup.fetch_add(1, Ordering::Relaxed) + 1;
        let stride_due = ops.is_multiple_of(CLEANUP_OP_STRIDE);
        let mut should_cleanup = false;
        if let Ok(mut last) = self.last_cleanup.try_lock() {
            if stride_due || now.duration_since(*last) >= CLEANUP_INTERVAL {
                *last = now;
                should_cleanup = true;
            }
        }
        if should_cleanup {
            self.cleanup_expired_at(now);
        }
    }

    fn evict_if_at_capacity(&self, now: Instant) {
        if self.counters.len() < self.max_entries {
            return;
        }
        self.cleanup_expired_at(now);
        while self.counters.len() >= self.max_entries {
            let oldest_key = self
                .counters
                .iter()
                .min_by_key(|entry| entry.value().last_updated)
                .map(|entry| entry.key().clone());
            match oldest_key {
                Some(k) => {
                    let _ = self.counters.remove(&k);
                }
                None => break,
            }
        }
    }

    fn increment_scoped_opt(&self, session: Option<&str>, scope: Option<&str>, key: &str) -> u64 {
        let now = Instant::now();
        self.maybe_cleanup_expired(now);

        if self.max_entries == 0 {
            return 0;
        }

        let entry_key = StateEntryKey {
            session: session.map(str::to_string),
            scope: scope.map(str::to_string),
            key: key.to_string(),
        };

        if let Some(mut existing) = self.counters.get_mut(&entry_key) {
            if now.duration_since(existing.last_updated) > self.ttl {
                existing.count = 0;
            }
            existing.count += 1;
            existing.last_updated = now;
            return existing.count;
        }

        let _cap_guard = self
            .capacity_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(mut existing) = self.counters.get_mut(&entry_key) {
            if now.duration_since(existing.last_updated) > self.ttl {
                existing.count = 0;
            }
            existing.count += 1;
            existing.last_updated = now;
            return existing.count;
        }

        self.evict_if_at_capacity(now);

        self.counters.insert(
            entry_key,
            CounterState {
                count: 1,
                last_updated: now,
            },
        );
        1
    }

    /// Returns the request count for a given unscoped key without triggering a full cleanup scan.
    #[must_use]
    pub fn get_count(&self, key: &str) -> u64 {
        self.get_scoped_opt(None, None, key)
    }

    /// Returns the request count for a key scoped to a specific endpoint without triggering a full cleanup scan.
    #[must_use]
    pub fn get_scoped_count(&self, scope: &str, key: &str) -> u64 {
        self.get_scoped_opt(None, Some(scope), key)
    }

    /// Returns the request count for a key scoped to an optional session and endpoint without triggering a full cleanup scan.
    #[must_use]
    pub fn get_session_scoped_count(&self, session: Option<&str>, scope: &str, key: &str) -> u64 {
        self.get_scoped_opt(session, Some(scope), key)
    }

    fn get_scoped_opt(&self, session: Option<&str>, scope: Option<&str>, key: &str) -> u64 {
        let now = Instant::now();
        let entry_key = StateEntryKey {
            session: session.map(str::to_string),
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
        self.cleanup_expired_at(Instant::now());
    }

    fn cleanup_expired_at(&self, now: Instant) {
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

    /// Removes all counters matching `key` across scopes and sessions, returning the number of entries removed.
    #[must_use]
    pub fn reset_matching(&self, key: &str) -> usize {
        self.remove_where(|entry_key| entry_key.key == key)
    }

    /// Removes all counters belonging to `session`, returning the number of entries removed.
    #[must_use]
    pub fn reset_session(&self, session: &str) -> usize {
        self.remove_where(|entry_key| entry_key.session.as_deref() == Some(session))
    }

    /// Removes all counters matching `key` within `session`, returning the number of entries removed.
    #[must_use]
    pub fn reset_session_matching(&self, session: &str, key: &str) -> usize {
        self.remove_where(|entry_key| {
            entry_key.session.as_deref() == Some(session) && entry_key.key == key
        })
    }

    fn remove_where<F>(&self, predicate: F) -> usize
    where
        F: Fn(&StateEntryKey) -> bool,
    {
        let matching_keys: Vec<StateEntryKey> = self
            .counters
            .iter()
            .filter(|entry| predicate(entry.key()))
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
        assert_eq!(manager.counters.len(), 2);

        thread::sleep(Duration::from_millis(150));

        manager.cleanup_expired();

        assert_eq!(manager.len(), 0);
        assert_eq!(manager.counters.len(), 0);
        assert_eq!(manager.get_count("test1"), 0);
        assert_eq!(manager.get_count("test2"), 0);
    }

    #[test]
    fn test_amortized_cleanup_does_not_scan_every_increment_and_runs_on_stride() {
        let manager = StateManager::with_ttl(Duration::from_millis(50));
        assert_eq!(manager.increment_count("expired-a"), 1);

        thread::sleep(Duration::from_millis(80));

        // A single increment on another key should not run a full-map cleanup scan
        assert_eq!(manager.increment_count("fresh-b"), 1);
        assert_eq!(manager.len(), 2);
        // Lookup still enforces per-entry TTL even before cleanup_expired runs
        assert_eq!(manager.get_count("expired-a"), 0);

        // Reaching the 1024-increment stride triggers amortized cleanup
        for _ in 0..1024 {
            let _ = manager.increment_count("fresh-b");
        }
        assert_eq!(manager.len(), 1);
    }

    #[test]
    fn test_with_ttl_and_capacity_evicts_oldest_and_cleans_expired_first() {
        let manager = StateManager::with_ttl_and_capacity(Duration::from_secs(60), 3);
        assert_eq!(manager.increment_count("k1"), 1);
        thread::sleep(Duration::from_millis(5));
        assert_eq!(manager.increment_count("k2"), 1);
        thread::sleep(Duration::from_millis(5));
        assert_eq!(manager.increment_count("k3"), 1);
        assert_eq!(manager.len(), 3);

        // Updating existing key at capacity must not evict anything
        thread::sleep(Duration::from_millis(5));
        assert_eq!(manager.increment_count("k1"), 2);
        assert_eq!(manager.len(), 3);
        assert_eq!(manager.get_count("k2"), 1);

        // Inserting a brand-new key at capacity evicts the oldest entry (k2)
        assert_eq!(manager.increment_count("k4"), 1);
        assert_eq!(manager.len(), 3);
        assert_eq!(manager.get_count("k2"), 0);
        assert_eq!(manager.get_count("k1"), 2);
        assert_eq!(manager.get_count("k3"), 1);
        assert_eq!(manager.get_count("k4"), 1);

        // When expired entries exist at capacity, cleanup frees room without evicting live entries
        let ttl_mgr = StateManager::with_ttl_and_capacity(Duration::from_millis(40), 2);
        assert_eq!(ttl_mgr.increment_count("old1"), 1);
        assert_eq!(ttl_mgr.increment_count("old2"), 1);
        thread::sleep(Duration::from_millis(70));
        assert_eq!(ttl_mgr.increment_count("new1"), 1);
        assert_eq!(ttl_mgr.len(), 1);
        assert_eq!(ttl_mgr.get_count("new1"), 1);
    }

    #[test]
    fn test_cleanup_expired_retains_active_and_evicts_expired_entries() {
        let manager = StateManager::with_ttl(Duration::from_secs(5));
        let now = Instant::now();

        manager.counters.insert(
            StateEntryKey {
                session: None,
                scope: None,
                key: "expired".to_string(),
            },
            CounterState {
                count: 3,
                last_updated: now.checked_sub(Duration::from_secs(10)).unwrap(),
            },
        );
        manager.counters.insert(
            StateEntryKey {
                session: None,
                scope: Some("ep".to_string()),
                key: "active".to_string(),
            },
            CounterState {
                count: 7,
                last_updated: now,
            },
        );

        assert_eq!(manager.counters.len(), 2);
        manager.cleanup_expired();

        assert_eq!(manager.counters.len(), 1);
        assert_eq!(manager.get_count("expired"), 0);
        assert_eq!(manager.get_scoped_count("ep", "active"), 7);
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

    #[test]
    fn test_concurrent_new_keys_strictly_bounded_by_capacity() {
        use std::sync::Barrier;

        for round in 0..25 {
            let max_entries = 10;
            let num_threads = 16;
            let manager = StateManager::with_ttl_and_capacity(Duration::from_secs(60), max_entries);
            let barrier = Arc::new(Barrier::new(num_threads));
            let mut handles = Vec::with_capacity(num_threads);

            for tid in 0..num_threads {
                let mgr = manager.clone();
                let b = barrier.clone();
                handles.push(thread::spawn(move || {
                    b.wait();
                    for k in 0..20 {
                        let _ = mgr.increment_count(&format!("r{round}-t{tid}-k{k}"));
                        assert!(
                            mgr.len() <= max_entries,
                            "round {round}: concurrent StateManager len {} exceeded max_entries {max_entries}",
                            mgr.len()
                        );
                    }
                }));
            }

            for h in handles {
                h.join().unwrap();
            }

            assert!(
                manager.len() <= max_entries,
                "round {round}: final len {} exceeded max_entries {max_entries}",
                manager.len()
            );
        }
    }

    #[test]
    fn test_session_scoped_isolation_and_resets() {
        let manager = StateManager::new();
        assert_eq!(
            manager.increment_session_scoped_count(Some("s1"), "ep", "k1"),
            1
        );
        assert_eq!(
            manager.increment_session_scoped_count(Some("s1"), "ep", "k1"),
            2
        );
        assert_eq!(
            manager.increment_session_scoped_count(Some("s1"), "ep", "k2"),
            1
        );
        assert_eq!(
            manager.increment_session_scoped_count(Some("s2"), "ep", "k1"),
            1
        );
        assert_eq!(manager.increment_session_scoped_count(None, "ep", "k1"), 1);

        assert_eq!(manager.get_session_scoped_count(Some("s1"), "ep", "k1"), 2);
        assert_eq!(manager.get_session_scoped_count(Some("s2"), "ep", "k1"), 1);
        assert_eq!(manager.get_session_scoped_count(None, "ep", "k1"), 1);

        assert_eq!(manager.reset_session_matching("s1", "k1"), 1);
        assert_eq!(manager.get_session_scoped_count(Some("s1"), "ep", "k1"), 0);
        assert_eq!(manager.get_session_scoped_count(Some("s1"), "ep", "k2"), 1);
        assert_eq!(manager.get_session_scoped_count(Some("s2"), "ep", "k1"), 1);
        assert_eq!(manager.get_session_scoped_count(None, "ep", "k1"), 1);

        assert_eq!(manager.reset_session("s1"), 1);
        assert_eq!(manager.get_session_scoped_count(Some("s1"), "ep", "k2"), 0);
        assert_eq!(manager.get_session_scoped_count(Some("s2"), "ep", "k1"), 1);
        assert_eq!(manager.get_session_scoped_count(None, "ep", "k1"), 1);
    }
}
