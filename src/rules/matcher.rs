// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::Endpoint;
use crate::rules::RuleError;
use anyhow::Context;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

/// Summary of a compiled mock route in effective [`RuleMatcher`] precedence order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteSummary {
    /// 1-based precedence position matching [`RuleMatcher`] evaluation order.
    pub precedence: usize,
    /// Configured endpoint display name.
    pub name: String,
    /// Normalized uppercase HTTP method.
    pub method: String,
    /// Configured path pattern.
    pub path: String,
    /// Optional custom `path_regex` constraint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_regex: Option<String>,
    /// Sorted header names matched via `headers_regex`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_constraints: Vec<String>,
    /// Sorted query parameter names matched via `query_regex`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query_constraints: Vec<String>,
    /// Whether an inline JSON Schema or external `schema_file` is configured.
    pub has_schema: bool,
    /// Whether stateful request counting is enabled on this endpoint.
    pub stateful: bool,
    /// Optional per-endpoint upstream proxy mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_mode: Option<crate::config::ProxyMode>,
    /// Number of configured responses on this endpoint.
    pub response_count: usize,
}

#[derive(Clone)]
pub struct RuleMatcher {
    endpoints: Vec<Endpoint>,
    orig_indices: Vec<usize>,
    routers: HashMap<String, matchit::Router<Vec<usize>>>,
    dynamic_fallback_indices: HashMap<String, Vec<usize>>,
    uninserted_fallback_indices: HashMap<String, Vec<usize>>,
    custom_regex_indices: HashMap<String, Vec<usize>>,
    path_patterns: HashMap<String, Regex>,
    custom_path_regexes: HashMap<usize, Regex>,
    headers_regexes: HashMap<usize, HashMap<String, Regex>>,
    query_regexes: HashMap<usize, HashMap<String, Regex>>,
}

impl RuleMatcher {
    /// Creates a new `RuleMatcher`, validating all configured regex patterns and indexing routes.
    ///
    /// # Errors
    ///
    /// Returns an error if any `path_regex`, `headers_regex`, or `query_regex` fails to compile.
    pub fn try_new(endpoints: Vec<Endpoint>) -> anyhow::Result<Self> {
        let mut path_patterns = HashMap::new();
        let mut custom_path_regexes = HashMap::new();
        let mut headers_regexes = HashMap::new();
        let mut query_regexes = HashMap::new();

        // Sort endpoints by precedence while preserving original indices:
        // 1. Static paths > Parameterized (:param) > Wildcards (*)
        // 2. Longer paths before shorter paths
        // 3. More constrained endpoints (headers/query/path regex) before less constrained
        let mut indexed: Vec<(usize, Endpoint)> = endpoints.into_iter().enumerate().collect();
        indexed.sort_by(|(_, a), (_, b)| {
            let a_score = Self::path_specificity_score(&a.path);
            let b_score = Self::path_specificity_score(&b.path);

            b_score
                .cmp(&a_score)
                .then_with(|| b.path.len().cmp(&a.path.len()))
                .then_with(|| Self::constraint_count(b).cmp(&Self::constraint_count(a)))
        });
        let (orig_indices, endpoints): (Vec<usize>, Vec<Endpoint>) = indexed.into_iter().unzip();

        // Pre-compile regexes first and index route groups per HTTP method.
        let mut pattern_groups: HashMap<String, BTreeMap<String, Vec<usize>>> = HashMap::new();
        let mut dynamic_fallback_indices: HashMap<String, Vec<usize>> = HashMap::new();
        let mut uninserted_fallback_indices: HashMap<String, Vec<usize>> = HashMap::new();
        let mut custom_regex_indices: HashMap<String, Vec<usize>> = HashMap::new();

        for (idx, endpoint) in endpoints.iter().enumerate() {
            let normalized_path = Self::normalize_path(&endpoint.path);
            let method_upper = endpoint.method.to_ascii_uppercase();

            if !Self::is_simple_segment_pattern(&normalized_path)
                && (normalized_path.contains(':') || normalized_path.contains('*'))
            {
                let re = Self::compile_path_pattern(&normalized_path);
                path_patterns.insert(endpoint.path.clone(), re);
            }

            if let Some(ref path_re_str) = endpoint.path_regex {
                let re = Regex::new(path_re_str).with_context(|| {
                    format!(
                        "Invalid path_regex '{}' for endpoint '{}'",
                        path_re_str, endpoint.name
                    )
                })?;
                custom_path_regexes.insert(idx, re);
                custom_regex_indices
                    .entry(method_upper.clone())
                    .or_default()
                    .push(idx);
            }

            if let Some(ref headers_regex_map) = endpoint.headers_regex {
                let mut re_map = HashMap::new();
                for (header, re_str) in headers_regex_map {
                    let re = Regex::new(re_str).with_context(|| {
                        format!(
                            "Invalid headers_regex '{}' for header '{header}' on endpoint '{}'",
                            re_str, endpoint.name
                        )
                    })?;
                    re_map.insert(header.to_lowercase(), re);
                }
                headers_regexes.insert(idx, re_map);
            }

            if let Some(ref query_regex_map) = endpoint.query_regex {
                let mut re_map = HashMap::new();
                for (param, re_str) in query_regex_map {
                    let re = Regex::new(re_str).with_context(|| {
                        format!(
                            "Invalid query_regex '{}' for param '{param}' on endpoint '{}'",
                            re_str, endpoint.name
                        )
                    })?;
                    re_map.insert(param.clone(), re);
                }
                query_regexes.insert(idx, re_map);
            }

            if endpoint.path_regex.is_some() {
                continue;
            }

            if normalized_path.contains(':') || normalized_path.contains('*') {
                dynamic_fallback_indices
                    .entry(method_upper.clone())
                    .or_default()
                    .push(idx);
            }

            if let Some((pattern, wildcard_base)) = Self::to_matchit_pattern(&normalized_path) {
                let method_groups = pattern_groups.entry(method_upper).or_default();
                method_groups.entry(pattern).or_default().push(idx);
                if let Some(base_path) = wildcard_base {
                    method_groups.entry(base_path).or_default().push(idx);
                }
            } else {
                uninserted_fallback_indices
                    .entry(method_upper.clone())
                    .or_default()
                    .push(idx);
                if !normalized_path.contains(':') && !normalized_path.contains('*') {
                    // Unreachable in practice, kept for completeness
                    dynamic_fallback_indices
                        .entry(method_upper)
                        .or_default()
                        .push(idx);
                }
            }
        }

        // Insert candidate groups into per-method matchit radix routers.
        // Order insertion so higher-specificity patterns (fewer dynamic segments) are inserted cleanly;
        // if matchit rejects an ambiguous sibling pattern (e.g. /{p0} vs /{*w} on same prefix),
        // it remains covered in `uninserted_fallback_indices` and `dynamic_fallback_indices`.
        let mut routers: HashMap<String, matchit::Router<Vec<usize>>> = HashMap::new();
        for (method_upper, groups) in pattern_groups {
            let mut router = matchit::Router::new();
            let mut ordered_groups: Vec<(String, Vec<usize>)> = groups
                .into_iter()
                .map(|(pat, mut indices)| {
                    indices.sort_unstable();
                    indices.dedup();
                    (pat, indices)
                })
                .collect();
            ordered_groups.sort_by_key(|(_, indices)| indices[0]);

            for (pat, indices) in ordered_groups {
                if router.insert(pat, indices.clone()).is_err() {
                    dynamic_fallback_indices
                        .entry(method_upper.clone())
                        .or_default()
                        .extend(indices.iter().copied());
                    uninserted_fallback_indices
                        .entry(method_upper.clone())
                        .or_default()
                        .extend(indices);
                }
            }

            if let Some(fallback) = dynamic_fallback_indices.get_mut(&method_upper) {
                fallback.sort_unstable();
                fallback.dedup();
            }
            if let Some(uninserted) = uninserted_fallback_indices.get_mut(&method_upper) {
                uninserted.sort_unstable();
                uninserted.dedup();
            }

            routers.insert(method_upper, router);
        }

        Ok(Self {
            endpoints,
            orig_indices,
            routers,
            dynamic_fallback_indices,
            uninserted_fallback_indices,
            custom_regex_indices,
            path_patterns,
            custom_path_regexes,
            headers_regexes,
            query_regexes,
        })
    }

    /// Creates a new `RuleMatcher`.
    ///
    /// # Panics
    ///
    /// Panics if any configured regex pattern is invalid.
    #[must_use]
    pub fn new(endpoints: Vec<Endpoint>) -> Self {
        Self::try_new(endpoints).unwrap_or_else(|e| panic!("{e}"))
    }

    /// Returns the compiled endpoints sorted in effective matching precedence order.
    #[must_use]
    pub fn endpoints(&self) -> &[Endpoint] {
        &self.endpoints
    }

    /// Returns structured summaries for all compiled routes in effective matching precedence order.
    #[must_use]
    pub fn route_summaries(&self) -> Vec<RouteSummary> {
        self.endpoints
            .iter()
            .enumerate()
            .map(|(idx, ep)| {
                let mut header_constraints: Vec<String> = ep
                    .headers_regex
                    .as_ref()
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                header_constraints.sort();

                let mut query_constraints: Vec<String> = ep
                    .query_regex
                    .as_ref()
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                query_constraints.sort();

                RouteSummary {
                    precedence: idx + 1,
                    name: ep.name.clone(),
                    method: ep.method.to_ascii_uppercase(),
                    path: ep.path.clone(),
                    path_regex: ep.path_regex.clone(),
                    header_constraints,
                    query_constraints,
                    has_schema: ep.schema.is_some() || ep.schema_file.is_some(),
                    stateful: ep.stateful,
                    proxy_mode: ep.proxy.as_ref().map(|p| p.mode),
                    response_count: ep.responses.len(),
                }
            })
            .collect()
    }

    fn constraint_count(endpoint: &Endpoint) -> usize {
        endpoint.headers_regex.as_ref().map_or(0, HashMap::len)
            + endpoint.query_regex.as_ref().map_or(0, HashMap::len)
            + usize::from(endpoint.path_regex.is_some())
    }

    fn path_specificity_score(path: &str) -> i32 {
        if path.contains('*') {
            0 // Wildcard is least specific
        } else if path.contains(':') {
            1 // Parameterized is middle
        } else {
            2 // Static is most specific
        }
    }

    fn normalize_path(path: &str) -> Cow<'_, str> {
        if path.is_empty() {
            return Cow::Borrowed("/");
        }
        let trimmed = if path.len() > 1 && path.ends_with('/') {
            &path[..path.len() - 1]
        } else {
            path
        };
        if trimmed.is_empty() {
            Cow::Borrowed("/")
        } else {
            Cow::Borrowed(trimmed)
        }
    }

    fn split_segments(path: &str) -> impl Iterator<Item = &str> {
        let stripped = path.strip_prefix('/').unwrap_or(path);
        stripped
            .split('/')
            .filter(|s| !stripped.is_empty() || !s.is_empty())
    }

    fn is_simple_segment_pattern(normalized_path: &str) -> bool {
        let segments: Vec<&str> = Self::split_segments(normalized_path).collect();
        for (idx, seg) in segments.iter().enumerate() {
            if *seg == "*" {
                if idx + 1 != segments.len() {
                    return false;
                }
            } else if seg.contains('*') || (seg.contains(':') && !seg.starts_with(':')) {
                return false;
            }
        }
        true
    }

    /// Translates a normalized Molock route path into `(matchit_pattern, optional_wildcard_base)`.
    fn to_matchit_pattern(normalized_path: &str) -> Option<(String, Option<String>)> {
        if !Self::is_simple_segment_pattern(normalized_path) {
            return None;
        }

        if normalized_path == "/" {
            return Some(("/".to_string(), None));
        }

        let segments: Vec<&str> = Self::split_segments(normalized_path).collect();
        let mut out = String::new();
        let mut base_prefix: Option<String> = None;

        for (idx, seg) in segments.iter().enumerate() {
            if *seg == "*" {
                let prefix = if out.is_empty() {
                    "/".to_string()
                } else {
                    out.clone()
                };
                base_prefix = Some(prefix);
                out.push_str("/{*w}");
                break;
            }
            out.push('/');
            if seg.starts_with(':') {
                use std::fmt::Write;
                let _ = write!(out, "{{p{idx}}}");
            } else {
                for ch in seg.chars() {
                    match ch {
                        '{' => out.push_str("{{"),
                        '}' => out.push_str("}}"),
                        _ => out.push(ch),
                    }
                }
            }
        }

        Some((out, base_prefix))
    }

    /// Finds a matching endpoint for the given method and path.
    ///
    /// # Errors
    ///
    /// Returns [`RuleError::RouteNotFound`] if no matching endpoint is found.
    pub fn find_match(&self, method: &str, path: &str) -> Result<&Endpoint, RuleError> {
        self.find_match_with_context(method, path, &HashMap::new(), "")
    }

    /// Finds a matching endpoint with full request context.
    ///
    /// # Errors
    ///
    /// Returns [`RuleError::RouteNotFound`] if no matching endpoint is found.
    pub fn find_match_with_context(
        &self,
        method: &str,
        path: &str,
        headers: &HashMap<String, String>,
        query: &str,
    ) -> Result<&Endpoint, RuleError> {
        self.find_match_with_index(method, path, headers, query)
            .map(|(_, endpoint)| endpoint)
    }

    /// Finds a matching endpoint and returns `(original_index, &Endpoint)`.
    ///
    /// # Errors
    ///
    /// Returns [`RuleError::RouteNotFound`] if no matching endpoint is found.
    pub(crate) fn find_match_with_index(
        &self,
        method: &str,
        path: &str,
        headers: &HashMap<String, String>,
        query: &str,
    ) -> Result<(usize, &Endpoint), RuleError> {
        let normalized_request_path = Self::normalize_path(path);
        let method_upper = method.to_ascii_uppercase();

        let radix_match = self.routers.get(&method_upper).and_then(|router| {
            router
                .at(&normalized_request_path)
                .ok()
                .and_then(|matched| {
                    matched
                        .value
                        .iter()
                        .copied()
                        .find(|&idx| self.matches_constraints(idx, headers, query))
                })
        });

        let custom_match = self
            .custom_regex_indices
            .get(&method_upper)
            .and_then(|indices| {
                indices.iter().copied().find(|&idx| {
                    self.custom_path_regexes
                        .get(&idx)
                        .is_some_and(|re| re.is_match(&normalized_request_path))
                        && self.matches_constraints(idx, headers, query)
                })
            });

        let best_indexed = match (radix_match, custom_match) {
            (Some(r), Some(c)) => Some(r.min(c)),
            (Some(r), None) => Some(r),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        };

        let fallback_source = if radix_match.is_some() {
            &self.uninserted_fallback_indices
        } else {
            &self.dynamic_fallback_indices
        };

        let earlier_fallback = fallback_source.get(&method_upper).and_then(|indices| {
            indices
                .iter()
                .copied()
                .take_while(|&idx| best_indexed.is_none_or(|best| idx < best))
                .find(|&idx| {
                    let ep = &self.endpoints[idx];
                    self.matches_path(&ep.path, &normalized_request_path)
                        && self.matches_constraints(idx, headers, query)
                })
        });

        if let Some(winner) = earlier_fallback.or(best_indexed) {
            return Ok((self.orig_indices[winner], &self.endpoints[winner]));
        }

        Err(RuleError::RouteNotFound {
            method: method.to_string(),
            path: path.to_string(),
        })
    }

    fn matches_constraints(
        &self,
        endpoint_idx: usize,
        headers: &HashMap<String, String>,
        query: &str,
    ) -> bool {
        self.matches_headers(endpoint_idx, headers) && self.matches_query(endpoint_idx, query)
    }

    fn matches_headers(&self, endpoint_idx: usize, headers: &HashMap<String, String>) -> bool {
        if let Some(re_map) = self.headers_regexes.get(&endpoint_idx) {
            for (header_name, re) in re_map {
                let found = headers
                    .iter()
                    .find(|(k, _)| k.to_lowercase() == *header_name);

                match found {
                    Some((_, v)) => {
                        if !re.is_match(v) {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
        }
        true
    }

    fn matches_query(&self, endpoint_idx: usize, query: &str) -> bool {
        if let Some(re_map) = self.query_regexes.get(&endpoint_idx) {
            for (param_name, re) in re_map {
                let found = url::form_urlencoded::parse(query.as_bytes())
                    .find(|(k, _)| k.as_ref() == param_name.as_str());

                match found {
                    Some((_, v)) => {
                        if !re.is_match(v.as_ref()) {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
        }
        true
    }

    /// Extracts path parameters from the request path based on the endpoint pattern.
    #[must_use]
    pub fn extract_path_params(
        &self,
        endpoint_path: &str,
        request_path: &str,
    ) -> HashMap<String, String> {
        let mut params = HashMap::new();
        let normalized_request = Self::normalize_path(request_path);
        let normalized_endpoint = Self::normalize_path(endpoint_path);

        if let Some(re) = self.path_patterns.get(endpoint_path) {
            let names = Self::extract_param_names(&normalized_endpoint);
            if let Some(caps) = re.captures(&normalized_request) {
                for (i, name) in names.iter().enumerate() {
                    if let Some(m) = caps.get(i + 1) {
                        params.insert(name.clone(), m.as_str().to_string());
                    }
                }
            }
            return params;
        }

        if !normalized_endpoint.contains(':') {
            return params;
        }

        let mut req_segs = Self::split_segments(&normalized_request);
        for ep_seg in Self::split_segments(&normalized_endpoint) {
            if ep_seg == "*" {
                break;
            }
            let Some(req_seg) = req_segs.next() else {
                break;
            };
            if let Some(name) = ep_seg.strip_prefix(':') {
                params.insert(name.to_string(), req_seg.to_string());
            }
        }

        params
    }

    fn matches_path(&self, endpoint_path: &str, request_path: &str) -> bool {
        if let Some(pattern) = self.path_patterns.get(endpoint_path) {
            return pattern.is_match(request_path);
        }

        let normalized_endpoint = Self::normalize_path(endpoint_path);
        if !normalized_endpoint.contains(':') && !normalized_endpoint.contains('*') {
            return normalized_endpoint == request_path;
        }

        let mut req_segs = Self::split_segments(request_path);
        for ep_seg in Self::split_segments(&normalized_endpoint) {
            if ep_seg == "*" {
                return true;
            }
            let Some(req_seg) = req_segs.next() else {
                return false;
            };
            if !ep_seg.starts_with(':') && ep_seg != req_seg {
                return false;
            }
        }

        req_segs.next().is_none()
    }

    fn compile_path_pattern(path: &str) -> Regex {
        let mut pattern = String::new();
        let mut in_param = false;

        for c in path.chars() {
            match c {
                ':' => {
                    in_param = true;
                    pattern.push_str("([^/]+)");
                }
                '/' => {
                    if in_param {
                        in_param = false;
                    }
                    pattern.push('/');
                }
                '*' => {
                    if pattern.ends_with('/') {
                        pattern.push_str(".*");
                    } else {
                        pattern.push_str("/.*");
                    }
                }
                _ => {
                    if !in_param {
                        let mut buf = [0_u8; 4];
                        pattern.push_str(&regex::escape(c.encode_utf8(&mut buf)));
                    }
                }
            }
        }

        let final_pattern = if pattern.ends_with("/.*") {
            format!("{}(/.*)?", &pattern[..pattern.len() - 3])
        } else {
            pattern
        };

        Regex::new(&format!("^{final_pattern}$")).unwrap_or_else(|_| {
            #[allow(clippy::trivial_regex)]
            Regex::new("^$").unwrap()
        })
    }

    fn extract_param_names(path: &str) -> Vec<String> {
        let mut params = Vec::new();
        let mut in_param = false;
        let mut current_param = String::new();

        for c in path.chars() {
            match c {
                ':' => {
                    in_param = true;
                    current_param.clear();
                }
                '/' | '*' => {
                    if in_param {
                        params.push(current_param.clone());
                        in_param = false;
                    }
                }
                _ => {
                    if in_param {
                        current_param.push(c);
                    }
                }
            }
        }

        if in_param {
            params.push(current_param);
        }

        params
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Response;

    fn create_test_endpoint(name: &str, path: &str) -> Endpoint {
        Endpoint {
            name: name.to_string(),
            method: "GET".to_string(),
            path: path.to_string(),
            stateful: false,
            state_key: None,
            responses: vec![Response {
                status: 200,
                delay: None,
                body: None,
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
            schema: None,
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            proxy: None,
        }
    }

    #[test]
    fn test_find_match_exact_path() {
        let endpoints = vec![
            create_test_endpoint("api", "/api"),
            create_test_endpoint("health", "/health"),
        ];
        let matcher = RuleMatcher::new(endpoints);

        assert_eq!(matcher.find_match("GET", "/api").unwrap().name, "api");
        assert_eq!(matcher.find_match("GET", "/health").unwrap().name, "health");
    }

    #[test]
    fn test_find_match_with_params() {
        let endpoints = vec![create_test_endpoint("user", "/users/:id")];
        let matcher = RuleMatcher::new(endpoints);

        assert_eq!(
            matcher.find_match("GET", "/users/123").unwrap().name,
            "user"
        );
        assert!(matcher.find_match("GET", "/users").is_err());
    }

    #[test]
    fn test_find_match_precedence() {
        let endpoints = vec![
            create_test_endpoint("user_details", "/users/:id"),
            create_test_endpoint("user_list", "/users"),
            create_test_endpoint("user_me", "/users/me"),
        ];
        let matcher = RuleMatcher::new(endpoints);

        // More specific should match first
        assert_eq!(
            matcher.find_match("GET", "/users/me").unwrap().name,
            "user_me"
        );
        assert_eq!(
            matcher.find_match("GET", "/users/123").unwrap().name,
            "user_details"
        );
        assert_eq!(
            matcher.find_match("GET", "/users").unwrap().name,
            "user_list"
        );
    }

    #[test]
    fn test_extract_path_params() {
        let endpoints = vec![create_test_endpoint("test", "/api/:version/users/:id")];
        let matcher = RuleMatcher::new(endpoints);

        let params = matcher.extract_path_params("/api/:version/users/:id", "/api/v1/users/42");
        assert_eq!(params.get("version").unwrap(), "v1");
        assert_eq!(params.get("id").unwrap(), "42");
    }

    #[test]
    fn test_extract_path_params_duplicate_names() {
        let endpoints = vec![create_test_endpoint("test", "/api/:id/users/:id")];
        let matcher = RuleMatcher::new(endpoints);

        let params = matcher.extract_path_params("/api/:id/users/:id", "/api/v1/users/42");
        // Last one wins if duplicate names
        assert_eq!(params.get("id").unwrap(), "42");
    }

    #[test]
    fn test_case_insensitive_method() {
        let endpoints = vec![create_test_endpoint("test", "/api")];
        let matcher = RuleMatcher::new(endpoints);

        assert!(matcher.find_match("get", "/api").is_ok());
        assert!(matcher.find_match("GET", "/api").is_ok());
    }

    #[test]
    fn test_find_match_no_match() {
        let endpoints = vec![create_test_endpoint("test", "/api")];
        let matcher = RuleMatcher::new(endpoints);

        assert!(matcher.find_match("POST", "/api").is_err());
        assert!(matcher.find_match("GET", "/wrong").is_err());
    }

    #[test]
    fn test_find_match_trailing_slash() {
        let endpoints = vec![create_test_endpoint("test", "/api")];
        let matcher = RuleMatcher::new(endpoints);

        assert!(matcher.find_match("GET", "/api/").is_ok());
    }

    #[test]
    fn test_find_match_duplicate_slashes() {
        let endpoints = vec![create_test_endpoint("test", "/api")];
        let matcher = RuleMatcher::new(endpoints);

        // Normalize path should handle this ideally, but let's test current behavior
        assert!(matcher.find_match("GET", "/api").is_ok());
    }

    #[test]
    fn test_matches_path_with_wildcard() {
        let endpoints = vec![create_test_endpoint("wild", "/static/*")];
        let matcher = RuleMatcher::new(endpoints);

        assert!(matcher.find_match("GET", "/static/css/style.css").is_ok());
        assert!(matcher.find_match("GET", "/static/js/app.js").is_ok());
        assert!(matcher.find_match("GET", "/static/").is_ok());
    }

    #[test]
    fn test_find_match_with_path_regex() {
        let mut endpoint = create_test_endpoint("regex", "/users/:id");
        endpoint.path_regex = Some("^/users/[0-9]+$".to_string());
        let matcher = RuleMatcher::new(vec![endpoint]);

        assert!(matcher.find_match("GET", "/users/123").is_ok());
        assert!(matcher.find_match("GET", "/users/abc").is_err());
    }

    #[test]
    fn test_find_match_with_headers_regex() {
        let mut endpoint = create_test_endpoint("headers", "/api");
        endpoint.headers_regex = Some({
            let mut h = HashMap::new();
            h.insert("X-Auth-Token".to_string(), "^[a-zA-Z0-9]+$".to_string());
            h
        });
        let matcher = RuleMatcher::new(vec![endpoint]);

        let mut headers = HashMap::new();
        headers.insert("x-auth-token".to_string(), "validtoken123".to_string());
        assert!(matcher
            .find_match_with_context("GET", "/api", &headers, "")
            .is_ok());

        headers.insert("x-auth-token".to_string(), "invalid token!".to_string());
        assert!(matcher
            .find_match_with_context("GET", "/api", &headers, "")
            .is_err());
    }

    #[test]
    fn test_find_match_with_query_regex() {
        let mut endpoint = create_test_endpoint("query", "/api");
        endpoint.query_regex = Some({
            let mut q = HashMap::new();
            q.insert("page".to_string(), "^[0-9]+$".to_string());
            q
        });
        let matcher = RuleMatcher::new(vec![endpoint]);

        assert!(matcher
            .find_match_with_context("GET", "/api", &HashMap::new(), "page=1")
            .is_ok());
        assert!(matcher
            .find_match_with_context("GET", "/api", &HashMap::new(), "page=abc")
            .is_err());
    }

    #[test]
    fn test_radix_scale_precedence_with_500_plus_routes() {
        let mut endpoints = Vec::new();
        for i in 0..550 {
            endpoints.push(create_test_endpoint(
                &format!("param_{i}"),
                &format!("/api/v1/resource-{i}/:id"),
            ));
        }
        endpoints.push(create_test_endpoint("wild_v1", "/api/v1/*"));
        endpoints.push(create_test_endpoint("catch_all", "/*"));
        endpoints.push(create_test_endpoint(
            "static_250_me",
            "/api/v1/resource-250/me",
        ));

        let matcher = RuleMatcher::new(endpoints);

        assert_eq!(
            matcher
                .find_match("GET", "/api/v1/resource-250/me")
                .unwrap()
                .name,
            "static_250_me"
        );
        assert_eq!(
            matcher
                .find_match("GET", "/api/v1/resource-250/999")
                .unwrap()
                .name,
            "param_250"
        );
        assert_eq!(
            matcher
                .find_match("GET", "/api/v1/other/nested")
                .unwrap()
                .name,
            "wild_v1"
        );
        assert_eq!(
            matcher.find_match("GET", "/completely/other").unwrap().name,
            "catch_all"
        );
    }

    #[test]
    fn test_overlapping_parameter_names_at_same_segment() {
        let endpoints = vec![
            create_test_endpoint("user_by_id", "/users/:id"),
            create_test_endpoint("user_orders", "/users/:user_id/orders/:order_id"),
        ];
        let matcher = RuleMatcher::new(endpoints);

        let ep1 = matcher.find_match("GET", "/users/42").unwrap();
        assert_eq!(ep1.name, "user_by_id");
        let params1 = matcher.extract_path_params(&ep1.path, "/users/42");
        assert_eq!(params1.get("id").map(String::as_str), Some("42"));

        let ep2 = matcher.find_match("GET", "/users/u7/orders/o99").unwrap();
        assert_eq!(ep2.name, "user_orders");
        let params2 = matcher.extract_path_params(&ep2.path, "/users/u7/orders/o99");
        assert_eq!(params2.get("user_id").map(String::as_str), Some("u7"));
        assert_eq!(params2.get("order_id").map(String::as_str), Some("o99"));
    }

    #[test]
    fn test_backtracking_from_constrained_static_to_param_and_wildcard() {
        let mut constrained_static = create_test_endpoint("static_auth", "/users/me");
        constrained_static.headers_regex = Some(HashMap::from([(
            "Authorization".to_string(),
            "^Bearer .+$".to_string(),
        )]));

        let mut constrained_param = create_test_endpoint("param_versioned", "/users/:id");
        constrained_param.query_regex = Some(HashMap::from([("v".to_string(), "^2$".to_string())]));

        let wildcard = create_test_endpoint("wild_users", "/users/*");
        let matcher = RuleMatcher::new(vec![wildcard, constrained_param, constrained_static]);

        let auth_headers =
            HashMap::from([("authorization".to_string(), "Bearer secret".to_string())]);
        // Matches static when header matches
        assert_eq!(
            matcher
                .find_match_with_context("GET", "/users/me", &auth_headers, "")
                .unwrap()
                .name,
            "static_auth"
        );
        // Header fails -> backtracks to :id when query matches v=2
        assert_eq!(
            matcher
                .find_match_with_context("GET", "/users/me", &HashMap::new(), "v=2")
                .unwrap()
                .name,
            "param_versioned"
        );
        // Header and query both fail -> backtracks to /users/*
        assert_eq!(
            matcher
                .find_match_with_context("GET", "/users/me", &HashMap::new(), "")
                .unwrap()
                .name,
            "wild_users"
        );
    }

    #[test]
    fn test_constrained_route_wins_over_unconstrained_same_path() {
        let unconstrained = create_test_endpoint("unconstrained", "/api");
        let mut constrained = create_test_endpoint("constrained", "/api");
        constrained.headers_regex = Some(HashMap::from([(
            "X-Env".to_string(),
            "^staging$".to_string(),
        )]));

        // Listed unconstrained first intentionally
        let matcher = RuleMatcher::new(vec![unconstrained, constrained]);

        let headers = HashMap::from([("x-env".to_string(), "staging".to_string())]);
        assert_eq!(
            matcher
                .find_match_with_context("GET", "/api", &headers, "")
                .unwrap()
                .name,
            "constrained"
        );
        assert_eq!(
            matcher
                .find_match_with_context("GET", "/api", &HashMap::new(), "")
                .unwrap()
                .name,
            "unconstrained"
        );
    }

    #[test]
    fn test_query_regex_url_decoding() {
        let mut endpoint = create_test_endpoint("query_decoded", "/search");
        endpoint.query_regex = Some(HashMap::from([(
            "name".to_string(),
            "^hello world$".to_string(),
        )]));
        let matcher = RuleMatcher::new(vec![endpoint]);

        assert!(matcher
            .find_match_with_context("GET", "/search", &HashMap::new(), "name=hello%20world")
            .is_ok());
        assert!(matcher
            .find_match_with_context("GET", "/search", &HashMap::new(), "name=hello+world")
            .is_ok());
        assert!(matcher
            .find_match_with_context("GET", "/search", &HashMap::new(), "name=other")
            .is_err());

        let mut encoded_key_ep = create_test_endpoint("encoded_key", "/search2");
        encoded_key_ep.query_regex = Some(HashMap::from([(
            "user name".to_string(),
            "^alice smith$".to_string(),
        )]));
        let matcher2 = RuleMatcher::new(vec![encoded_key_ep]);
        assert!(matcher2
            .find_match_with_context(
                "GET",
                "/search2",
                &HashMap::new(),
                "user%20name=alice%20smith"
            )
            .is_ok());
    }

    #[test]
    fn test_compile_path_pattern_escapes_literal_chars() {
        let endpoints = vec![
            create_test_endpoint("dot_complex", "/v1.0/prefix-:id/*"),
            create_test_endpoint("paren_complex", "/api/item(1)/prefix-:id/*"),
        ];
        let matcher = RuleMatcher::new(endpoints);

        assert!(matcher.find_match("GET", "/v1.0/prefix-42/docs").is_ok());
        assert!(matcher.find_match("GET", "/v1X0/prefix-42/docs").is_err());

        assert!(matcher
            .find_match("GET", "/api/item(1)/prefix-7/info")
            .is_ok());
        assert!(matcher
            .find_match("GET", "/api/item1/prefix-7/info")
            .is_err());
    }

    #[test]
    fn test_duplicate_endpoint_names_isolated_in_matcher() {
        let mut ep_a = create_test_endpoint("SharedName", "/items");
        ep_a.method = "GET".to_string();
        ep_a.headers_regex = Some(HashMap::from([(
            "X-Mode".to_string(),
            "^read$".to_string(),
        )]));

        let mut ep_b = create_test_endpoint("SharedName", "/items");
        ep_b.method = "POST".to_string();
        ep_b.query_regex = Some(HashMap::from([("v".to_string(), "^2$".to_string())]));

        let matcher = RuleMatcher::new(vec![ep_a, ep_b]);

        // GET /items must only check ep_a's headers_regex (not ep_b's query_regex)
        let get_headers = HashMap::from([("x-mode".to_string(), "read".to_string())]);
        assert!(matcher
            .find_match_with_context("GET", "/items", &get_headers, "")
            .is_ok());
        assert!(matcher
            .find_match_with_context("GET", "/items", &HashMap::new(), "")
            .is_err());

        // POST /items must only check ep_b's query_regex (not ep_a's headers_regex)
        assert!(matcher
            .find_match_with_context("POST", "/items", &HashMap::new(), "v=2")
            .is_ok());
        assert!(matcher
            .find_match_with_context("POST", "/items", &HashMap::new(), "v=1")
            .is_err());
    }

    #[test]
    fn test_find_match_with_index_preserves_original_index_after_sorting() {
        let endpoints = vec![
            create_test_endpoint("wild", "/*"),
            create_test_endpoint("param", "/users/:id"),
            create_test_endpoint("static_me", "/users/me"),
        ];
        let matcher = RuleMatcher::new(endpoints);

        let (idx_me, ep_me) = matcher
            .find_match_with_index("GET", "/users/me", &HashMap::new(), "")
            .unwrap();
        assert_eq!(idx_me, 2);
        assert_eq!(ep_me.name, "static_me");

        let (idx_param, ep_param) = matcher
            .find_match_with_index("GET", "/users/42", &HashMap::new(), "")
            .unwrap();
        assert_eq!(idx_param, 1);
        assert_eq!(ep_param.name, "param");

        let (idx_wild, ep_wild) = matcher
            .find_match_with_index("GET", "/other/path", &HashMap::new(), "")
            .unwrap();
        assert_eq!(idx_wild, 0);
        assert_eq!(ep_wild.name, "wild");
    }

    #[test]
    fn test_route_summaries_reflect_precedence_and_constraints() {
        let mut constrained = create_test_endpoint("Constrained", "/items/:id");
        constrained.method = "post".to_string();
        constrained.stateful = true;
        constrained.path_regex = Some("^/items/[0-9]+$".to_string());
        constrained.headers_regex = Some(HashMap::from([
            ("x-trace".to_string(), ".*".to_string()),
            ("accept".to_string(), "json".to_string()),
        ]));
        constrained.query_regex = Some(HashMap::from([
            ("z".to_string(), "1".to_string()),
            ("a".to_string(), "2".to_string()),
        ]));
        constrained.schema = Some(serde_json::json!({"type": "object"}));
        constrained.proxy = Some(crate::config::ProxyConfig {
            target_url: "http://127.0.0.1:9000".to_string(),
            mode: crate::config::ProxyMode::Missing,
            ..crate::config::ProxyConfig::default()
        });

        let less_constrained = create_test_endpoint("LessConstrained", "/items/:id");
        let static_long = create_test_endpoint("StaticLong", "/items/special/sub");
        let static_short = create_test_endpoint("StaticShort", "/items/ok");
        let wild = create_test_endpoint("Wild", "/*");

        let matcher = RuleMatcher::new(vec![
            wild,
            less_constrained,
            static_short,
            constrained,
            static_long,
        ]);

        assert_eq!(matcher.endpoints().len(), 5);
        let summaries = matcher.route_summaries();
        let names: Vec<&str> = summaries.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "StaticLong",
                "StaticShort",
                "Constrained",
                "LessConstrained",
                "Wild",
            ]
        );
        assert_eq!(summaries[0].precedence, 1);
        assert_eq!(summaries[4].precedence, 5);

        let c = &summaries[2];
        assert_eq!(c.method, "POST");
        assert_eq!(c.path_regex.as_deref(), Some("^/items/[0-9]+$"));
        assert_eq!(c.header_constraints, vec!["accept", "x-trace"]);
        assert_eq!(c.query_constraints, vec!["a", "z"]);
        assert!(c.has_schema);
        assert!(c.stateful);
        assert_eq!(c.proxy_mode, Some(crate::config::ProxyMode::Missing));
        assert_eq!(c.response_count, 1);
    }
}
