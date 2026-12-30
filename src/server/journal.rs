// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use utoipa::{IntoParams, ToSchema};

/// Maximum number of UTF-8 bytes stored in [`JournalEntry::body_preview`].
pub const MAX_BODY_PREVIEW_BYTES: usize = 4096;

/// Formats raw HTTP request bytes into a bounded, UTF-8-safe preview string.
#[must_use]
pub fn format_body_preview(raw: &[u8]) -> Option<String> {
    if raw.is_empty() {
        return None;
    }

    if let Ok(text) = std::str::from_utf8(raw) {
        if text.len() <= MAX_BODY_PREVIEW_BYTES {
            return Some(text.to_string());
        }
        let mut cut = 0;
        for (idx, ch) in text.char_indices() {
            let end = idx + ch.len_utf8();
            if end > MAX_BODY_PREVIEW_BYTES {
                break;
            }
            cut = end;
        }
        Some(format!("{}...(truncated)", &text[..cut]))
    } else {
        Some(format!("<binary: {} bytes>", raw.len()))
    }
}

/// Captured metadata for an HTTP request handled by Molock.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct JournalEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub timestamp: String,
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: HashMap<String, String>,
    pub body_preview: Option<String>,
    pub body_size: usize,
    pub client_ip: String,
    pub matched: bool,
    pub endpoint_name: Option<String>,
    pub matched_route: String,
    pub status: u16,
    pub latency_ms: f64,
}

/// Query filters accepted by `GET /__molock/requests`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams, ToSchema)]
pub struct JournalFilter {
    pub method: Option<String>,
    pub path: Option<String>,
    pub endpoint: Option<String>,
    pub matched: Option<bool>,
    pub limit: Option<usize>,
    pub session: Option<String>,
}

/// Optional query parameters accepted by `DELETE /__molock/requests`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams, ToSchema)]
pub struct JournalClearQuery {
    pub session: Option<String>,
}

/// Request verification criteria accepted by `POST /__molock/requests/verify`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct VerifyRequest {
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub path_regex: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub matched: Option<bool>,
    #[serde(default)]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default)]
    pub body_contains: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub exact: Option<usize>,
    #[serde(default)]
    pub at_least: Option<usize>,
    #[serde(default)]
    pub at_most: Option<usize>,
}

/// Verification outcome returned by `POST /__molock/requests/verify`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VerifyResponse {
    pub verified: bool,
    pub matched_count: usize,
    pub expected: String,
    pub recent_requests: Vec<JournalEntry>,
}

/// Bounded in-memory ring buffer storing recent HTTP requests for CI/CD inspection and assertions.
#[derive(Debug)]
pub struct RequestJournal {
    capacity: usize,
    entries: Mutex<VecDeque<JournalEntry>>,
}

impl RequestJournal {
    /// Creates a new [`RequestJournal`] retaining up to `capacity` entries (`0` disables recording).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: Mutex::new(VecDeque::with_capacity(capacity.min(1024))),
        }
    }

    /// Returns `true` if request journaling is enabled (`capacity > 0`).
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.capacity > 0
    }

    /// Returns the maximum configured capacity of this journal.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Returns the current number of stored journal entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.lock().map_or(0, |guard| guard.len())
    }

    /// Returns `true` when no journal entries are currently stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Records `entry`, evicting the oldest entry if `capacity` has been reached.
    pub fn record(&self, entry: JournalEntry) {
        if self.capacity == 0 {
            return;
        }
        if let Ok(mut guard) = self.entries.lock() {
            while guard.len() >= self.capacity {
                let _ = guard.pop_front();
            }
            guard.push_back(entry);
        }
    }

    /// Queries stored requests ordered newest-first, matching all specified `filter` fields.
    #[must_use]
    pub fn query(&self, filter: &JournalFilter) -> Vec<JournalEntry> {
        let Ok(guard) = self.entries.lock() else {
            return Vec::new();
        };

        let iter = guard
            .iter()
            .rev()
            .filter(|entry| {
                filter
                    .method
                    .as_deref()
                    .is_none_or(|m| entry.method.eq_ignore_ascii_case(m))
            })
            .filter(|entry| filter.path.as_deref().is_none_or(|p| entry.path == p))
            .filter(|entry| {
                filter
                    .endpoint
                    .as_deref()
                    .is_none_or(|ep| entry.endpoint_name.as_deref() == Some(ep))
            })
            .filter(|entry| filter.matched.is_none_or(|m| entry.matched == m))
            .filter(|entry| {
                filter
                    .session
                    .as_deref()
                    .is_none_or(|s| entry.session.as_deref() == Some(s))
            })
            .cloned();

        match filter.limit {
            Some(limit) => iter.take(limit).collect(),
            None => iter.collect(),
        }
    }

    /// Verifies recorded requests against [`VerifyRequest`] match criteria and count expectations.
    ///
    /// # Errors
    ///
    /// Returns an error if [`VerifyRequest::path_regex`] is provided with invalid regular expression syntax.
    pub fn verify(&self, req: &VerifyRequest) -> anyhow::Result<VerifyResponse> {
        let compiled_regex = req
            .path_regex
            .as_deref()
            .map(Regex::new)
            .transpose()
            .map_err(|e| anyhow::anyhow!("Invalid path_regex in verification request: {e}"))?;

        let (matched_count, recent_requests) = {
            let guard = self
                .entries
                .lock()
                .map_err(|e| anyhow::anyhow!("Journal lock poisoned: {e}"))?;

            let matched_count = guard
                .iter()
                .filter(|entry| entry_matches_verify(entry, req, compiled_regex.as_ref()))
                .count();

            let recent: Vec<JournalEntry> = guard
                .iter()
                .rev()
                .filter(|entry| {
                    req.session
                        .as_deref()
                        .is_none_or(|s| entry.session.as_deref() == Some(s))
                })
                .take(10)
                .cloned()
                .collect();
            (matched_count, recent)
        };

        let default_at_least =
            if req.exact.is_none() && req.at_least.is_none() && req.at_most.is_none() {
                Some(1)
            } else {
                req.at_least
            };

        let verified = req.exact.is_none_or(|n| matched_count == n)
            && default_at_least.is_none_or(|n| matched_count >= n)
            && req.at_most.is_none_or(|n| matched_count <= n);

        let expected = format_expected(req.exact, default_at_least, req.at_most);

        Ok(VerifyResponse {
            verified,
            matched_count,
            expected,
            recent_requests: if verified {
                Vec::new()
            } else {
                recent_requests
            },
        })
    }

    /// Removes all entries from the journal, returning how many were cleared.
    #[must_use]
    pub fn clear(&self) -> usize {
        if let Ok(mut guard) = self.entries.lock() {
            let count = guard.len();
            guard.clear();
            count
        } else {
            0
        }
    }

    /// Removes all entries belonging to `session`, returning how many were cleared.
    #[must_use]
    pub fn clear_session(&self, session: &str) -> usize {
        if let Ok(mut guard) = self.entries.lock() {
            let before = guard.len();
            guard.retain(|entry| entry.session.as_deref() != Some(session));
            before - guard.len()
        } else {
            0
        }
    }
}

fn entry_matches_verify(
    entry: &JournalEntry,
    req: &VerifyRequest,
    path_re: Option<&Regex>,
) -> bool {
    if req
        .session
        .as_deref()
        .is_some_and(|s| entry.session.as_deref() != Some(s))
    {
        return false;
    }

    if req
        .method
        .as_deref()
        .is_some_and(|m| !entry.method.eq_ignore_ascii_case(m))
    {
        return false;
    }

    if req.path.as_deref().is_some_and(|p| entry.path != p) {
        return false;
    }

    if path_re.is_some_and(|re| !re.is_match(&entry.path)) {
        return false;
    }

    if req
        .endpoint
        .as_deref()
        .is_some_and(|ep| entry.endpoint_name.as_deref() != Some(ep))
    {
        return false;
    }

    if req.matched.is_some_and(|m| entry.matched != m) {
        return false;
    }

    if let Some(ref expected_headers) = req.headers {
        for (k, expected_val) in expected_headers {
            let found = entry
                .headers
                .iter()
                .find(|(hdr_k, _)| hdr_k.eq_ignore_ascii_case(k))
                .map(|(_, hdr_v)| hdr_v.as_str());
            if found != Some(expected_val.as_str()) {
                return false;
            }
        }
    }

    if let Some(ref needle) = req.body_contains {
        if !entry
            .body_preview
            .as_deref()
            .is_some_and(|body| body.contains(needle.as_str()))
        {
            return false;
        }
    }

    true
}

fn format_expected(
    exact: Option<usize>,
    at_least: Option<usize>,
    at_most: Option<usize>,
) -> String {
    let mut parts = Vec::new();
    if let Some(n) = exact {
        parts.push(format!("exact == {n}"));
    }
    if let Some(n) = at_least {
        parts.push(format!("at_least >= {n}"));
    }
    if let Some(n) = at_most {
        parts.push(format!("at_most <= {n}"));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(
        id: &str,
        method: &str,
        path: &str,
        matched: bool,
        endpoint: Option<&str>,
    ) -> JournalEntry {
        JournalEntry {
            id: id.to_string(),
            session: None,
            timestamp: "2026-12-07T00:00:00Z".to_string(),
            method: method.to_string(),
            path: path.to_string(),
            query: String::new(),
            headers: HashMap::from([("X-Trace".to_string(), "abc-1".to_string())]),
            body_preview: Some(r#"{"event":"created"}"#.to_string()),
            body_size: 19,
            client_ip: "127.0.0.1".to_string(),
            matched,
            endpoint_name: endpoint.map(str::to_string),
            matched_route: if matched {
                path.to_string()
            } else {
                "unmatched".to_string()
            },
            status: if matched { 200 } else { 404 },
            latency_ms: 1.2,
        }
    }

    #[test]
    fn test_format_body_preview_empty_utf8_truncated_and_binary() {
        assert_eq!(format_body_preview(b""), None);
        assert_eq!(format_body_preview(b"hello").as_deref(), Some("hello"));

        let long = "a".repeat(MAX_BODY_PREVIEW_BYTES + 25);
        let preview = format_body_preview(long.as_bytes()).unwrap();
        assert!(preview.ends_with("...(truncated)"));
        assert!(preview.len() < long.len());

        let bin = vec![0xFF, 0x00, 0x9E, 0x10];
        assert_eq!(
            format_body_preview(&bin).as_deref(),
            Some("<binary: 4 bytes>")
        );
    }

    #[test]
    fn test_journal_disabled_capacity_zero() {
        let journal = RequestJournal::new(0);
        assert!(!journal.is_enabled());
        assert_eq!(journal.capacity(), 0);
        journal.record(sample_entry("1", "GET", "/a", true, Some("A")));
        assert!(journal.is_empty());
        assert_eq!(journal.len(), 0);
    }

    #[test]
    fn test_journal_ring_buffer_eviction_query_and_clear() {
        let journal = RequestJournal::new(3);
        assert!(journal.is_enabled());
        assert_eq!(journal.capacity(), 3);

        for i in 1..=5 {
            journal.record(sample_entry(
                &i.to_string(),
                if i % 2 == 0 { "POST" } else { "GET" },
                &format!("/r/{i}"),
                i != 4,
                if i != 4 { Some("Route") } else { None },
            ));
        }

        assert_eq!(journal.len(), 3);
        let all = journal.query(&JournalFilter::default());
        let ids: Vec<&str> = all.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["5", "4", "3"]);

        let unmatched = journal.query(&JournalFilter {
            matched: Some(false),
            ..JournalFilter::default()
        });
        assert_eq!(unmatched.len(), 1);
        assert_eq!(unmatched[0].id, "4");

        let limited = journal.query(&JournalFilter {
            limit: Some(1),
            ..JournalFilter::default()
        });
        assert_eq!(limited.len(), 1);

        assert_eq!(journal.clear(), 3);
        assert!(journal.is_empty());
    }

    #[test]
    fn test_journal_verify_criteria_and_diff() {
        let journal = RequestJournal::new(10);
        journal.record(sample_entry("1", "POST", "/webhooks/1", true, Some("Hook")));
        journal.record(sample_entry("2", "POST", "/webhooks/2", true, Some("Hook")));
        journal.record(sample_entry("3", "GET", "/missing", false, None));

        // Exact count success
        let ok_res = journal
            .verify(&VerifyRequest {
                method: Some("post".to_string()),
                path_regex: Some("^/webhooks/[0-9]+$".to_string()),
                endpoint: Some("Hook".to_string()),
                matched: Some(true),
                headers: Some(HashMap::from([(
                    "x-trace".to_string(),
                    "abc-1".to_string(),
                )])),
                body_contains: Some("created".to_string()),
                exact: Some(2),
                ..VerifyRequest::default()
            })
            .unwrap();
        assert!(ok_res.verified);
        assert_eq!(ok_res.matched_count, 2);
        assert!(ok_res.recent_requests.is_empty());

        // Count mismatch includes recent_requests diff
        let fail_res = journal
            .verify(&VerifyRequest {
                method: Some("POST".to_string()),
                exact: Some(3),
                ..VerifyRequest::default()
            })
            .unwrap();
        assert!(!fail_res.verified);
        assert_eq!(fail_res.matched_count, 2);
        assert_eq!(fail_res.expected, "exact == 3");
        assert_eq!(fail_res.recent_requests.len(), 3);

        // Default expectation requires at_least >= 1
        let default_ok = journal
            .verify(&VerifyRequest {
                path: Some("/missing".to_string()),
                matched: Some(false),
                ..VerifyRequest::default()
            })
            .unwrap();
        assert!(default_ok.verified);

        // Invalid path_regex fails cleanly
        assert!(journal
            .verify(&VerifyRequest {
                path_regex: Some("[invalid".to_string()),
                ..VerifyRequest::default()
            })
            .is_err());
    }

    #[test]
    fn test_journal_session_isolation_query_verify_and_clear() {
        let journal = RequestJournal::new(10);

        let mut e1 = sample_entry("1", "GET", "/orders", true, Some("Orders"));
        e1.session = Some("sess-a".to_string());
        let mut e2 = sample_entry("2", "GET", "/orders", true, Some("Orders"));
        e2.session = Some("sess-b".to_string());
        let e3 = sample_entry("3", "GET", "/orders", true, Some("Orders"));

        journal.record(e1);
        journal.record(e2);
        journal.record(e3);

        let q_a = journal.query(&JournalFilter {
            session: Some("sess-a".to_string()),
            ..JournalFilter::default()
        });
        assert_eq!(q_a.len(), 1);
        assert_eq!(q_a[0].id, "1");

        let v_a_fail = journal
            .verify(&VerifyRequest {
                session: Some("sess-a".to_string()),
                exact: Some(2),
                ..VerifyRequest::default()
            })
            .unwrap();
        assert!(!v_a_fail.verified);
        assert_eq!(v_a_fail.matched_count, 1);
        assert_eq!(v_a_fail.recent_requests.len(), 1);
        assert_eq!(
            v_a_fail.recent_requests[0].session.as_deref(),
            Some("sess-a")
        );

        assert_eq!(journal.clear_session("sess-a"), 1);
        assert_eq!(journal.len(), 2);
        assert!(journal
            .query(&JournalFilter {
                session: Some("sess-a".to_string()),
                ..JournalFilter::default()
            })
            .is_empty());
        assert_eq!(
            journal
                .query(&JournalFilter {
                    session: Some("sess-b".to_string()),
                    ..JournalFilter::default()
                })
                .len(),
            1
        );
    }
}
