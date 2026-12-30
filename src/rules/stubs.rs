// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::{ConfigLoader, Endpoint};
use crate::rules::RuleEngine;
use arc_swap::ArcSwap;
use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;

/// Default maximum number of dynamic runtime stubs held concurrently in memory.
pub const DEFAULT_MAX_DYNAMIC_STUBS: usize = 1000;

/// Errors returned when validating, creating, updating, or deleting dynamic runtime stubs.
#[derive(Debug, thiserror::Error)]
pub enum StubError {
    /// Submitted stub definition failed validation or used forbidden external file fields.
    #[error("{0}")]
    Validation(String),
    /// A dynamic stub with the same name already exists (`POST`).
    #[error("Dynamic stub '{0}' already exists; use PUT to replace it")]
    Conflict(String),
    /// No dynamic stub exists with the requested name (`DELETE`).
    #[error("Dynamic stub '{0}' not found")]
    NotFound(String),
    /// Maximum number of dynamic runtime stubs has been reached.
    #[error("Dynamic stub limit reached (max {max})")]
    CapacityExceeded { max: usize },
}

struct StubLayers {
    base_endpoints: Vec<Endpoint>,
    dynamic_stubs: BTreeMap<String, Endpoint>,
}

/// Thread-safe layered registry keeping base YAML endpoints separate from dynamic runtime stubs.
///
/// Updates compile a brand-new [`RuleEngine`] (preserving the active [`crate::rules::state::StateManager`]
/// and [`crate::rules::rng::ChaosRng`]) before mutating the stored layers and swapping the lock-free
/// [`ArcSwap<RuleEngine>`], so invalid updates or reloads never disrupt active routes and runtime
/// stubs survive `--hot-reload` events.
pub struct DynamicStubStore {
    layers: Mutex<StubLayers>,
    max_stubs: usize,
}

/// Validates a dynamic stub submitted over HTTP before compiling it into a [`RuleEngine`].
///
/// Rejects `schema_file`, response `body_file`, and callback `body_file` up front to prevent
/// arbitrary local file reads (`CWE-22`) before delegating to [`ConfigLoader::validate_endpoint`].
///
/// # Errors
///
/// Returns [`StubError::Validation`] if forbidden file fields are present or endpoint validation fails.
pub fn validate_dynamic_stub(endpoint: &Endpoint) -> Result<(), StubError> {
    if endpoint.schema_file.is_some() {
        return Err(StubError::Validation(format!(
            "Dynamic stub '{}' cannot set 'schema_file' over HTTP (use inline 'schema' instead)",
            endpoint.name
        )));
    }
    for (idx, resp) in endpoint.responses.iter().enumerate() {
        if resp.body_file.is_some() {
            return Err(StubError::Validation(format!(
                "Dynamic stub '{}' response #{idx} cannot set 'body_file' over HTTP (use inline 'body' instead)",
                endpoint.name
            )));
        }
        for (cb_idx, cb) in resp.callbacks.iter().enumerate() {
            if cb.body_file.is_some() {
                return Err(StubError::Validation(format!(
                    "Dynamic stub '{}' response #{idx} callback #{cb_idx} cannot set 'body_file' over HTTP (use inline 'body' instead)",
                    endpoint.name
                )));
            }
        }
    }

    ConfigLoader::validate_endpoint(endpoint)
        .map_err(|err| StubError::Validation(format!("{err:#}")))
}

fn merge_endpoints(base: &[Endpoint], dynamic: &BTreeMap<String, Endpoint>) -> Vec<Endpoint> {
    let mut merged = Vec::with_capacity(base.len() + dynamic.len());
    // Emit dynamic stubs first so stable sorting in RuleMatcher gives them precedence
    // over same-specificity base YAML routes, and omit shadowed base entries with matching names.
    for ep in dynamic.values() {
        merged.push(ep.clone());
    }
    for ep in base {
        if !dynamic.contains_key(&ep.name) {
            merged.push(ep.clone());
        }
    }
    merged
}

impl DynamicStubStore {
    /// Creates a new [`DynamicStubStore`] initialized with `base_endpoints` and [`DEFAULT_MAX_DYNAMIC_STUBS`].
    #[must_use]
    pub fn new(base_endpoints: Vec<Endpoint>) -> Self {
        Self::with_max_stubs(base_endpoints, DEFAULT_MAX_DYNAMIC_STUBS)
    }

    /// Creates a new [`DynamicStubStore`] initialized with `base_endpoints` and an explicit `max_stubs` cap.
    #[must_use]
    pub fn with_max_stubs(base_endpoints: Vec<Endpoint>, max_stubs: usize) -> Self {
        Self {
            layers: Mutex::new(StubLayers {
                base_endpoints,
                dynamic_stubs: BTreeMap::new(),
            }),
            max_stubs,
        }
    }

    /// Returns the set of names currently registered as dynamic runtime stubs.
    #[must_use]
    pub fn dynamic_stub_names(&self) -> HashSet<String> {
        let guard = self
            .layers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.dynamic_stubs.keys().cloned().collect()
    }

    /// Returns `(effective_base_count, dynamic_count)` where shadowed base entries are excluded.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let guard = self
            .layers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let effective_base = guard
            .base_endpoints
            .iter()
            .filter(|ep| !guard.dynamic_stubs.contains_key(&ep.name))
            .count();
        (effective_base, guard.dynamic_stubs.len())
    }

    /// Registers a new dynamic stub and atomically swaps `rule_engine_swap`.
    ///
    /// # Errors
    ///
    /// Returns [`StubError::Validation`] if validation or engine compilation fails,
    /// [`StubError::Conflict`] if a dynamic stub with the same name already exists, or
    /// [`StubError::CapacityExceeded`] if `max_stubs` would be exceeded.
    pub fn create(
        &self,
        endpoint: Endpoint,
        rule_engine_swap: &ArcSwap<RuleEngine>,
    ) -> Result<Endpoint, StubError> {
        validate_dynamic_stub(&endpoint)?;

        let mut guard = self
            .layers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.dynamic_stubs.contains_key(&endpoint.name) {
            return Err(StubError::Conflict(endpoint.name));
        }
        if guard.dynamic_stubs.len() >= self.max_stubs {
            return Err(StubError::CapacityExceeded {
                max: self.max_stubs,
            });
        }

        let mut candidate = guard.dynamic_stubs.clone();
        candidate.insert(endpoint.name.clone(), endpoint.clone());
        Self::compile_and_swap(&guard.base_endpoints, &candidate, rule_engine_swap)
            .map_err(StubError::Validation)?;
        guard.dynamic_stubs = candidate;
        Ok(endpoint)
    }

    /// Creates or replaces the dynamic stub identified by `name` and atomically swaps `rule_engine_swap`.
    ///
    /// Returns `(stored_endpoint, created)` where `created` is `true` when inserting a new stub.
    ///
    /// # Errors
    ///
    /// Returns [`StubError::Validation`] if `name` is empty, mismatched with a non-empty `endpoint.name`,
    /// fails validation, or fails engine compilation, or [`StubError::CapacityExceeded`] if inserting a new
    /// stub would exceed `max_stubs`.
    pub fn upsert(
        &self,
        name: &str,
        mut endpoint: Endpoint,
        rule_engine_swap: &ArcSwap<RuleEngine>,
    ) -> Result<(Endpoint, bool), StubError> {
        if name.trim().is_empty() {
            return Err(StubError::Validation(
                "Dynamic stub name in path cannot be empty".to_string(),
            ));
        }
        if endpoint.name.trim().is_empty() {
            endpoint.name = name.to_string();
        } else if endpoint.name != name {
            return Err(StubError::Validation(format!(
                "Endpoint body name '{}' does not match path name '{name}'",
                endpoint.name
            )));
        }

        validate_dynamic_stub(&endpoint)?;

        let mut guard = self
            .layers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let created = !guard.dynamic_stubs.contains_key(name);
        if created && guard.dynamic_stubs.len() >= self.max_stubs {
            return Err(StubError::CapacityExceeded {
                max: self.max_stubs,
            });
        }

        let mut candidate = guard.dynamic_stubs.clone();
        candidate.insert(name.to_string(), endpoint.clone());
        Self::compile_and_swap(&guard.base_endpoints, &candidate, rule_engine_swap)
            .map_err(StubError::Validation)?;
        guard.dynamic_stubs = candidate;
        Ok((endpoint, created))
    }

    /// Removes the dynamic stub identified by `name`, restores any shadowed base endpoint,
    /// and atomically swaps `rule_engine_swap`.
    ///
    /// # Errors
    ///
    /// Returns [`StubError::NotFound`] if no dynamic stub with `name` exists, or
    /// [`StubError::Validation`] if recompiling the merged rules fails.
    pub fn delete(
        &self,
        name: &str,
        rule_engine_swap: &ArcSwap<RuleEngine>,
    ) -> Result<(), StubError> {
        let mut guard = self
            .layers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.dynamic_stubs.contains_key(name) {
            return Err(StubError::NotFound(name.to_string()));
        }

        let mut candidate = guard.dynamic_stubs.clone();
        candidate.remove(name);
        Self::compile_and_swap(&guard.base_endpoints, &candidate, rule_engine_swap)
            .map_err(StubError::Validation)?;
        guard.dynamic_stubs = candidate;
        Ok(())
    }

    /// Replaces the base YAML endpoints layer (used by `--hot-reload`) while preserving all
    /// registered dynamic runtime stubs, active `StateManager` counters, and `ChaosRng` seed.
    ///
    /// # Errors
    ///
    /// Returns an error if compiling the merged `(new_base, dynamic_stubs)` rule engine fails,
    /// leaving both the stored layers and `rule_engine_swap` unchanged.
    pub fn replace_base_endpoints(
        &self,
        new_base: Vec<Endpoint>,
        rule_engine_swap: &ArcSwap<RuleEngine>,
    ) -> anyhow::Result<()> {
        let mut guard = self
            .layers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let merged = merge_endpoints(&new_base, &guard.dynamic_stubs);
        let current = rule_engine_swap.load();
        let new_engine = RuleEngine::try_new_with_state_and_rng(
            &merged,
            current.state_manager(),
            current.chaos_rng(),
        )?;
        rule_engine_swap.store(std::sync::Arc::new(new_engine));
        guard.base_endpoints = new_base;
        Ok(())
    }

    fn compile_and_swap(
        base: &[Endpoint],
        dynamic: &BTreeMap<String, Endpoint>,
        rule_engine_swap: &ArcSwap<RuleEngine>,
    ) -> Result<(), String> {
        let merged = merge_endpoints(base, dynamic);
        let current = rule_engine_swap.load();
        let new_engine = RuleEngine::try_new_with_state_and_rng(
            &merged,
            current.state_manager(),
            current.chaos_rng(),
        )
        .map_err(|err| format!("{err:#}"))?;
        rule_engine_swap.store(std::sync::Arc::new(new_engine));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::types::{CallbackConfig, Response};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn ep(name: &str, path: &str, body: &str) -> Endpoint {
        Endpoint {
            name: name.to_string(),
            method: "GET".to_string(),
            path: path.to_string(),
            responses: vec![Response {
                status: 200,
                body: Some(body.to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        }
    }

    #[test]
    fn test_validate_dynamic_stub_rejects_external_file_fields() {
        let mut with_schema_file = ep("S1", "/s", "ok");
        with_schema_file.schema_file = Some("/etc/passwd".to_string());
        assert!(matches!(
            validate_dynamic_stub(&with_schema_file),
            Err(StubError::Validation(msg)) if msg.contains("schema_file")
        ));

        let mut with_body_file = ep("S2", "/b", "ok");
        with_body_file.responses[0].body = None;
        with_body_file.responses[0].body_file = Some("/etc/passwd".to_string());
        assert!(matches!(
            validate_dynamic_stub(&with_body_file),
            Err(StubError::Validation(msg)) if msg.contains("body_file")
        ));

        let mut with_cb_file = ep("S3", "/c", "ok");
        with_cb_file.responses[0].callbacks = vec![CallbackConfig {
            url: "https://example.com/hook".to_string(),
            body_file: Some("/etc/passwd".to_string()),
            ..CallbackConfig::default()
        }];
        assert!(matches!(
            validate_dynamic_stub(&with_cb_file),
            Err(StubError::Validation(msg)) if msg.contains("body_file")
        ));
    }

    #[tokio::test]
    async fn test_dynamic_stub_crud_override_restore_capacity_and_hot_reload() {
        let base = vec![ep("BaseHealth", "/health", "base-v1")];
        let store = DynamicStubStore::with_max_stubs(base.clone(), 2);
        let engine = Arc::new(RuleEngine::try_new_with_seed(&base, Some(77)).unwrap());
        let swap = ArcSwap::from(engine);

        assert_eq!(store.counts(), (1, 0));

        // Create dynamic stub overriding BaseHealth
        let created = store
            .create(ep("BaseHealth", "/health", "dyn-v1"), &swap)
            .unwrap();
        assert_eq!(created.name, "BaseHealth");
        assert_eq!(store.counts(), (0, 1));
        assert!(store.dynamic_stub_names().contains("BaseHealth"));

        let resp = swap
            .load()
            .execute("GET", "/health", "", &HashMap::new(), None, "127.0.0.1")
            .await
            .unwrap();
        assert_eq!(resp.body.as_deref(), Some("dyn-v1"));

        // Duplicate create returns Conflict
        assert!(matches!(
            store.create(ep("BaseHealth", "/health", "dup"), &swap),
            Err(StubError::Conflict(_))
        ));

        // Upsert with empty name fills from path parameter
        let mut unnamed = ep("", "/dyn", "first");
        unnamed.name = String::new();
        let (stored, was_created) = store.upsert("DynOnly", unnamed, &swap).unwrap();
        assert!(was_created);
        assert_eq!(stored.name, "DynOnly");
        assert_eq!(store.counts(), (0, 2));

        // Upsert replacing existing stub succeeds even when at capacity
        let (_, was_created_again) = store
            .upsert("DynOnly", ep("DynOnly", "/dyn", "second"), &swap)
            .unwrap();
        assert!(!was_created_again);

        // Creating a third distinct stub hits capacity bound
        assert!(matches!(
            store.create(ep("Third", "/third", "x"), &swap),
            Err(StubError::CapacityExceeded { max: 2 })
        ));

        // Mismatched body name vs path name fails cleanly
        assert!(matches!(
            store.upsert("Expected", ep("Wrong", "/w", "w"), &swap),
            Err(StubError::Validation(_))
        ));

        // Hot-reload replacing base endpoints preserves dynamic stubs and seed
        let new_base = vec![
            ep("BaseHealth", "/health", "base-v2"),
            ep("BaseNew", "/new", "from-yaml-v2"),
        ];
        store.replace_base_endpoints(new_base, &swap).unwrap();
        assert_eq!(swap.load().chaos_rng().seed(), Some(77));
        assert_eq!(
            swap.load()
                .execute("GET", "/health", "", &HashMap::new(), None, "127.0.0.1")
                .await
                .unwrap()
                .body
                .as_deref(),
            Some("dyn-v1")
        );
        assert_eq!(
            swap.load()
                .execute("GET", "/new", "", &HashMap::new(), None, "127.0.0.1")
                .await
                .unwrap()
                .body
                .as_deref(),
            Some("from-yaml-v2")
        );

        // Deleting overriding stub restores updated base-v2 route
        store.delete("BaseHealth", &swap).unwrap();
        assert_eq!(
            swap.load()
                .execute("GET", "/health", "", &HashMap::new(), None, "127.0.0.1")
                .await
                .unwrap()
                .body
                .as_deref(),
            Some("base-v2")
        );

        // Deleting missing or base-only endpoint returns NotFound
        assert!(matches!(
            store.delete("BaseNew", &swap),
            Err(StubError::NotFound(_))
        ));
    }
}
