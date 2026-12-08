// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::types::{Config, Endpoint, Response, ServerConfig, TelemetryConfig};
use crate::config::ConfigLoader;
use anyhow::Context;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

const HTTP_METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options"];

/// Imports OpenAPI 3.0 / 3.1 specifications (YAML or JSON) into Molock [`Config`] or [`Endpoint`] rules.
pub struct OpenApiImporter;

impl OpenApiImporter {
    /// Parses an OpenAPI 3.x document from string content and converts its operations into Molock [`Endpoint`]s.
    ///
    /// # Errors
    ///
    /// Returns an error if the document is invalid JSON/YAML, does not target OpenAPI `3.x`,
    /// lacks a `paths` object, or contains unresolvable `$ref` pointers.
    pub fn endpoints_from_str(content: &str) -> anyhow::Result<Vec<Endpoint>> {
        let root = parse_spec_value(content)?;
        let root_obj = root
            .as_object()
            .context("OpenAPI specification root must be a JSON/YAML object")?;

        let version = root_obj
            .get("openapi")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !version.starts_with("3.") {
            anyhow::bail!("Unsupported or missing 'openapi' version '{version}' (expected 3.x)");
        }

        let paths_obj = root_obj
            .get("paths")
            .and_then(Value::as_object)
            .context("OpenAPI specification must define a 'paths' object")?;

        let base_path = extract_server_base_path(root_obj);

        let mut sorted_paths: Vec<(&String, &Value)> = paths_obj.iter().collect();
        sorted_paths.sort_by_key(|(a, _)| *a);

        let mut endpoints = Vec::new();
        let mut used_names = HashSet::new();

        for (raw_path, path_item_val) in sorted_paths {
            let Some(path_item_resolved) = resolve_node_if_ref(path_item_val, &root)? else {
                continue;
            };
            let Some(path_item_obj) = path_item_resolved.as_object() else {
                continue;
            };

            let path_level_params = collect_parameters(path_item_obj.get("parameters"), &root)?;
            let combined_raw_path = join_base_and_path(&base_path, raw_path);
            let molock_path = openapi_path_to_molock(&combined_raw_path);

            for method in HTTP_METHODS {
                let Some(op_val) = path_item_obj.get(*method) else {
                    continue;
                };
                let Some(op_obj) = op_val.as_object() else {
                    continue;
                };

                let endpoint = build_endpoint(
                    &root,
                    method,
                    &combined_raw_path,
                    &molock_path,
                    &path_level_params,
                    op_obj,
                    &mut used_names,
                )?;
                endpoints.push(endpoint);
            }
        }

        Ok(endpoints)
    }

    /// Reads and converts an OpenAPI 3.x file into Molock [`Endpoint`] definitions.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read or fails OpenAPI parsing/conversion.
    pub fn endpoints_from_file<P: AsRef<Path>>(path: P) -> anyhow::Result<Vec<Endpoint>> {
        let content = fs::read_to_string(&path).with_context(|| {
            format!(
                "Failed to read OpenAPI specification file: {}",
                path.as_ref().display()
            )
        })?;
        Self::endpoints_from_str(&content)
    }

    /// Parses an OpenAPI 3.x document into a standalone, runnable [`Config`].
    ///
    /// # Errors
    ///
    /// Returns an error if the specification cannot be converted into valid Molock endpoints.
    pub fn config_from_str(content: &str) -> anyhow::Result<Config> {
        let endpoints = Self::endpoints_from_str(content)?;
        Ok(Config {
            server: ServerConfig::default(),
            telemetry: TelemetryConfig {
                enabled: false,
                ..TelemetryConfig::default()
            },
            proxy: None,
            openapi_specs: Vec::new(),
            endpoints,
        })
    }

    /// Reads an OpenAPI 3.x specification file into a standalone, runnable [`Config`].
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read or fails OpenAPI conversion.
    pub fn config_from_file<P: AsRef<Path>>(path: P) -> anyhow::Result<Config> {
        let content = fs::read_to_string(&path).with_context(|| {
            format!(
                "Failed to read OpenAPI specification file: {}",
                path.as_ref().display()
            )
        })?;
        Self::config_from_str(&content)
    }

    /// Converts an OpenAPI 3.x file into a Molock YAML configuration file and validates it.
    ///
    /// # Errors
    ///
    /// Returns an error if the OpenAPI spec is invalid, the output file cannot be written, or
    /// the generated YAML fails [`ConfigLoader::from_file`] validation.
    pub fn import_to_yaml_file<P: AsRef<Path>, Q: AsRef<Path>>(
        openapi_path: P,
        output_path: Q,
    ) -> anyhow::Result<Config> {
        let config = Self::config_from_file(openapi_path)?;
        let yaml = serde_saphyr::to_string(&config)
            .with_context(|| "Failed to serialize imported OpenAPI config to YAML")?;

        let out = output_path.as_ref();
        if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create output directory '{}'", parent.display())
            })?;
        }
        fs::write(out, yaml.as_bytes()).with_context(|| {
            format!(
                "Failed to write imported Molock config to '{}'",
                out.display()
            )
        })?;

        ConfigLoader::from_file(out).with_context(|| {
            format!(
                "Generated OpenAPI config failed validation: '{}'",
                out.display()
            )
        })
    }
}

fn parse_spec_value(content: &str) -> anyhow::Result<Value> {
    let trimmed = content.trim_start();
    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(content) {
            return Ok(v);
        }
        serde_saphyr::from_str::<Value>(content)
            .with_context(|| "Failed to parse OpenAPI specification as JSON or YAML")
    } else {
        if let Ok(v) = serde_saphyr::from_str::<Value>(content) {
            return Ok(v);
        }
        serde_json::from_str::<Value>(content)
            .with_context(|| "Failed to parse OpenAPI specification as YAML or JSON")
    }
}

fn resolve_node_if_ref(node: &Value, root: &Value) -> anyhow::Result<Option<Value>> {
    if node.is_null() {
        return Ok(None);
    }
    let mut stack = Vec::new();
    resolve_refs(node, root, &mut stack, 0).map(Some)
}

fn resolve_refs(
    node: &Value,
    root: &Value,
    stack: &mut Vec<String>,
    depth: usize,
) -> anyhow::Result<Value> {
    if depth > 32 {
        return Ok(serde_json::json!({ "type": "object" }));
    }

    match node {
        Value::Object(map) => {
            if let Some(ref_str) = map.get("$ref").and_then(Value::as_str) {
                let Some(ptr) = ref_str.strip_prefix('#') else {
                    anyhow::bail!("External OpenAPI $ref '{ref_str}' is not supported");
                };
                if stack.iter().any(|seen| seen == ref_str) {
                    return Ok(serde_json::json!({ "type": "object" }));
                }
                let target = root
                    .pointer(ptr)
                    .ok_or_else(|| anyhow::anyhow!("Unresolved OpenAPI $ref '{ref_str}'"))?;
                stack.push(ref_str.to_string());
                let resolved_target = resolve_refs(target, root, stack, depth + 1)?;
                stack.pop();

                if let Value::Object(mut target_map) = resolved_target {
                    for (k, v) in map {
                        if k != "$ref" && !target_map.contains_key(k) {
                            target_map.insert(k.clone(), resolve_refs(v, root, stack, depth + 1)?);
                        }
                    }
                    return Ok(Value::Object(target_map));
                }
                return Ok(resolved_target);
            }

            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), resolve_refs(v, root, stack, depth + 1)?);
            }
            Ok(Value::Object(out))
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(resolve_refs(item, root, stack, depth + 1)?);
            }
            Ok(Value::Array(out))
        }
        _ => Ok(node.clone()),
    }
}

fn extract_server_base_path(root_obj: &Map<String, Value>) -> String {
    let Some(first_server) = root_obj
        .get("servers")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(Value::as_object)
    else {
        return String::new();
    };

    let Some(raw_url) = first_server.get("url").and_then(Value::as_str) else {
        return String::new();
    };

    let mut substituted = raw_url.to_string();
    if let Some(vars) = first_server.get("variables").and_then(Value::as_object) {
        for (name, var_obj) in vars {
            if let Some(default_val) = var_obj.get("default").and_then(Value::as_str) {
                substituted = substituted.replace(&format!("{{{name}}}"), default_val);
            }
        }
    }

    let path_part = if substituted.starts_with('/') {
        substituted
    } else if let Ok(parsed) = reqwest::Url::parse(&substituted) {
        parsed.path().to_string()
    } else {
        return String::new();
    };

    let trimmed = path_part.trim_end_matches('/');
    if trimmed == "/" || trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn join_base_and_path(base_path: &str, raw_path: &str) -> String {
    let clean_op = if raw_path.starts_with('/') {
        raw_path.to_string()
    } else {
        format!("/{raw_path}")
    };
    if base_path.is_empty() {
        clean_op
    } else if clean_op == "/" {
        base_path.to_string()
    } else {
        format!("{base_path}{clean_op}")
    }
}

fn openapi_path_to_molock(raw_path: &str) -> String {
    let mut out = String::with_capacity(raw_path.len());
    let mut chars = raw_path.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' {
            let mut param = String::new();
            for p_ch in chars.by_ref() {
                if p_ch == '}' {
                    break;
                }
                param.push(p_ch);
            }
            if !param.is_empty() {
                out.push(':');
                out.push_str(&param);
            }
        } else {
            out.push(c);
        }
    }
    if out.is_empty() {
        "/".to_string()
    } else {
        out
    }
}

fn collect_parameters(
    params_val: Option<&Value>,
    root: &Value,
) -> anyhow::Result<Vec<Map<String, Value>>> {
    let Some(arr) = params_val.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let mut stack = Vec::new();
        let resolved = resolve_refs(item, root, &mut stack, 0)?;
        if let Some(obj) = resolved.as_object() {
            out.push(obj.clone());
        }
    }
    Ok(out)
}

fn merge_parameters(
    path_params: &[Map<String, Value>],
    op_params: &[Map<String, Value>],
) -> Vec<Map<String, Value>> {
    let mut merged = path_params.to_vec();
    for op_p in op_params {
        let name = op_p.get("name").and_then(Value::as_str);
        let location = op_p.get("in").and_then(Value::as_str);
        if let Some(pos) = merged.iter().position(|existing| {
            existing.get("name").and_then(Value::as_str) == name
                && existing.get("in").and_then(Value::as_str) == location
        }) {
            merged[pos] = op_p.clone();
        } else {
            merged.push(op_p.clone());
        }
    }
    merged
}

fn make_unique_name(base: &str, used_names: &mut HashSet<String>) -> String {
    let clean_base = if base.trim().is_empty() {
        "OpenApiEndpoint"
    } else {
        base.trim()
    };
    if used_names.insert(clean_base.to_string()) {
        return clean_base.to_string();
    }
    let mut idx = 2_usize;
    loop {
        let candidate = format!("{clean_base} (#{idx})");
        if used_names.insert(candidate.clone()) {
            return candidate;
        }
        idx += 1;
    }
}

fn build_endpoint(
    root: &Value,
    method: &str,
    combined_raw_path: &str,
    molock_path: &str,
    path_level_params: &[Map<String, Value>],
    op_obj: &Map<String, Value>,
    used_names: &mut HashSet<String>,
) -> anyhow::Result<Endpoint> {
    let upper_method = method.to_ascii_uppercase();
    let base_name = op_obj
        .get("operationId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            op_obj
                .get("summary")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| format!("{upper_method} {molock_path}"));
    let name = make_unique_name(&base_name, used_names);

    let op_params = collect_parameters(op_obj.get("parameters"), root)?;
    let params = merge_parameters(path_level_params, &op_params);

    let mut path_param_patterns: HashMap<String, String> = HashMap::new();
    let mut query_regex_map: HashMap<String, String> = HashMap::new();
    let mut headers_regex_map: HashMap<String, String> = HashMap::new();

    for param in params {
        let Some(param_name) = param.get("name").and_then(Value::as_str) else {
            continue;
        };
        let location = param.get("in").and_then(Value::as_str).unwrap_or("");
        let required = param.get("required").and_then(Value::as_bool) == Some(true);
        let seg_re = param.get("schema").and_then(schema_to_unanchored_regex);

        match location {
            "path" => {
                if let Some(re) = seg_re {
                    path_param_patterns.insert(param_name.to_string(), re);
                }
            }
            "query" if required => {
                let full = seg_re.map_or_else(|| "^.+$".to_string(), |r| format!("^(?:{r})$"));
                query_regex_map.insert(param_name.to_string(), full);
            }
            "header" if required && !is_transport_header(param_name) => {
                let full = seg_re.map_or_else(|| "^.+$".to_string(), |r| format!("^(?:{r})$"));
                headers_regex_map.insert(param_name.to_string(), full);
            }
            _ => {}
        }
    }

    let path_regex = build_full_path_regex(combined_raw_path, &path_param_patterns);
    let request_schema = extract_request_body_schema(op_obj.get("requestBody"), root)?;
    let responses = extract_responses(op_obj.get("responses"), root)?;

    Ok(Endpoint {
        name,
        method: upper_method,
        path: molock_path.to_string(),
        stateful: false,
        state_key: None,
        schema: request_schema,
        schema_file: None,
        path_regex,
        headers_regex: (!headers_regex_map.is_empty()).then_some(headers_regex_map),
        query_regex: (!query_regex_map.is_empty()).then_some(query_regex_map),
        proxy: None,
        responses,
    })
}

fn is_transport_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("accept")
        || name.eq_ignore_ascii_case("content-type")
        || name.eq_ignore_ascii_case("authorization")
}

fn schema_to_unanchored_regex(schema: &Value) -> Option<String> {
    let obj = schema.as_object()?;

    if let Some(pat) = obj.get("pattern").and_then(Value::as_str) {
        let stripped = pat.strip_prefix('^').unwrap_or(pat);
        let stripped = stripped.strip_suffix('$').unwrap_or(stripped);
        let anchored = format!("^(?:{stripped})$");
        if regex::Regex::new(&anchored).is_ok() {
            return Some(stripped.to_string());
        }
    }

    if let Some(enum_arr) = obj.get("enum").and_then(Value::as_array) {
        if !enum_arr.is_empty() {
            let parts: Vec<String> = enum_arr
                .iter()
                .map(|v| {
                    let s = match v {
                        Value::String(st) => st.clone(),
                        other => other.to_string(),
                    };
                    regex::escape(&s)
                })
                .collect();
            return Some(parts.join("|"));
        }
    }

    let primary_type = match obj.get("type") {
        Some(Value::String(t)) => Some(t.as_str()),
        Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).find(|t| *t != "null"),
        _ => None,
    }?;

    match primary_type {
        "integer" => Some("-?[0-9]+".to_string()),
        "number" => Some("-?[0-9]+(?:\\.[0-9]+)?".to_string()),
        "boolean" => Some("true|false".to_string()),
        "string" if obj.get("format").and_then(Value::as_str) == Some("uuid") => Some(
            "[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"
                .to_string(),
        ),
        _ => None,
    }
}

fn build_full_path_regex(
    combined_raw_path: &str,
    path_param_patterns: &HashMap<String, String>,
) -> Option<String> {
    let has_mixed_segment = combined_raw_path
        .split('/')
        .filter(|s| !s.is_empty() && s.contains('{'))
        .any(|s| !(s.starts_with('{') && s.ends_with('}') && s.matches('{').count() == 1));

    if path_param_patterns.is_empty() && !has_mixed_segment {
        return None;
    }

    let mut re = String::from("^");
    let mut rest = combined_raw_path;
    while let Some(open_idx) = rest.find('{') {
        let prefix = &rest[..open_idx];
        re.push_str(&regex::escape(prefix));
        let after_open = &rest[open_idx + 1..];
        let close_idx = after_open.find('}')?;
        let param_name = &after_open[..close_idx];
        if let Some(sub_re) = path_param_patterns.get(param_name) {
            use std::fmt::Write;
            let _ = write!(re, "(?:{sub_re})");
        } else {
            re.push_str("[^/]+");
        }
        rest = &after_open[close_idx + 1..];
    }
    re.push_str(&regex::escape(rest));
    re.push('$');

    regex::Regex::new(&re).ok().map(|_| re)
}

fn extract_request_body_schema(
    req_body_val: Option<&Value>,
    root: &Value,
) -> anyhow::Result<Option<Value>> {
    let Some(raw_rb) = req_body_val else {
        return Ok(None);
    };
    let mut stack = Vec::new();
    let resolved_rb = resolve_refs(raw_rb, root, &mut stack, 0)?;
    let Some(content_obj) = resolved_rb.get("content").and_then(Value::as_object) else {
        return Ok(None);
    };

    let media = content_obj
        .get("application/json")
        .or_else(|| {
            content_obj
                .iter()
                .find(|(k, _)| k.ends_with("+json"))
                .map(|(_, v)| v)
        })
        .and_then(Value::as_object);

    let Some(schema_val) = media.and_then(|m| m.get("schema")) else {
        return Ok(None);
    };

    let normalized = normalize_openapi_schema(schema_val);
    if jsonschema::validator_for(&normalized).is_err() {
        return Ok(None);
    }
    Ok(Some(normalized))
}

fn normalize_openapi_schema(node: &Value) -> Value {
    match node {
        Value::Object(map) => {
            let mut out = Map::new();
            let nullable = map.get("nullable").and_then(Value::as_bool) == Some(true);
            for (k, v) in map {
                if k == "nullable" {
                    continue;
                }
                if k == "type" && nullable {
                    match v {
                        Value::String(t) if t != "null" => {
                            out.insert(
                                "type".to_string(),
                                Value::Array(vec![
                                    Value::String(t.clone()),
                                    Value::String("null".to_string()),
                                ]),
                            );
                            continue;
                        }
                        Value::Array(arr) => {
                            let mut extended = arr.clone();
                            if !extended.iter().any(|item| item.as_str() == Some("null")) {
                                extended.push(Value::String("null".to_string()));
                            }
                            out.insert("type".to_string(), Value::Array(extended));
                            continue;
                        }
                        _ => {}
                    }
                }
                out.insert(k.clone(), normalize_openapi_schema(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(normalize_openapi_schema).collect()),
        _ => node.clone(),
    }
}

fn extract_responses(responses_val: Option<&Value>, root: &Value) -> anyhow::Result<Vec<Response>> {
    let Some(raw_map) = responses_val.and_then(Value::as_object) else {
        return Ok(vec![Response {
            status: 200,
            default: true,
            ..Response::default()
        }]);
    };

    let mut status_entries: BTreeMap<u16, Value> = BTreeMap::new();
    let mut default_val: Option<Value> = None;

    for (code_key, resp_val) in raw_map {
        let mut stack = Vec::new();
        let resolved = resolve_refs(resp_val, root, &mut stack, 0)?;
        if code_key.eq_ignore_ascii_case("default") {
            default_val = Some(resolved);
        } else if let Ok(code) = code_key.parse::<u16>() {
            if (100..600).contains(&code) {
                status_entries.insert(code, resolved);
            }
        }
    }

    if let Some(def) = default_val {
        let has_2xx = status_entries.keys().any(|c| (200..300).contains(c));
        let target = if has_2xx { 500 } else { 200 };
        status_entries.entry(target).or_insert(def);
    }

    if status_entries.is_empty() {
        return Ok(vec![Response {
            status: 200,
            default: true,
            ..Response::default()
        }]);
    }

    let primary_status = status_entries
        .keys()
        .copied()
        .find(|c| (200..300).contains(c))
        .unwrap_or_else(|| *status_entries.keys().next().unwrap_or(&200));

    let mut responses = Vec::with_capacity(status_entries.len());
    for (status, resp_val) in status_entries {
        let mut headers = HashMap::new();
        if let Some(hdr_map) = resp_val.get("headers").and_then(Value::as_object) {
            for (hdr_name, hdr_def) in hdr_map {
                let val = hdr_def
                    .get("example")
                    .or_else(|| hdr_def.get("schema").and_then(|s| s.get("example")))
                    .cloned()
                    .or_else(|| {
                        hdr_def
                            .get("schema")
                            .map(|s| synthesize_value_from_schema(s, 0))
                    })
                    .unwrap_or_else(|| Value::String("example".to_string()));
                let val_str = match val {
                    Value::String(s) => s,
                    other => other.to_string(),
                };
                headers.insert(hdr_name.clone(), val_str);
            }
        }

        let body = extract_response_body(&resp_val, &mut headers);
        let is_primary = status == primary_status;
        let condition = if is_primary {
            None
        } else {
            Some(format!(
                "headers['x-mock-status'] == '{status}' or headers['prefer'] contains 'code={status}'"
            ))
        };

        responses.push(Response {
            status,
            body,
            headers,
            condition,
            default: is_primary,
            ..Response::default()
        });
    }

    Ok(responses)
}

fn extract_response_body(
    resp_val: &Value,
    headers: &mut HashMap<String, String>,
) -> Option<String> {
    let content_obj = resp_val.get("content").and_then(Value::as_object)?;
    if content_obj.is_empty() {
        return None;
    }

    let (media_type, media_val) = content_obj
        .get_key_value("application/json")
        .or_else(|| content_obj.iter().find(|(k, _)| k.ends_with("+json")))
        .or_else(|| content_obj.get_key_value("text/plain"))
        .or_else(|| content_obj.iter().next())?;

    if !headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("content-type"))
    {
        headers.insert("Content-Type".to_string(), media_type.clone());
    }

    let media_obj = media_val.as_object()?;
    let example_val = media_obj
        .get("example")
        .cloned()
        .or_else(|| {
            media_obj
                .get("examples")
                .and_then(Value::as_object)
                .and_then(|exs| {
                    exs.values()
                        .next()
                        .map(|ex| ex.get("value").cloned().unwrap_or_else(|| ex.clone()))
                })
        })
        .or_else(|| {
            media_obj.get("schema").and_then(|schema| {
                schema
                    .get("example")
                    .cloned()
                    .or_else(|| {
                        schema
                            .get("examples")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first().cloned())
                    })
                    .or_else(|| schema.get("default").cloned())
                    .or_else(|| Some(synthesize_value_from_schema(schema, 0)))
            })
        })?;

    let is_text = media_type.starts_with("text/");
    let raw_body = if is_text {
        match example_val {
            Value::String(s) => s,
            other => other.to_string(),
        }
    } else {
        serde_json::to_string(&example_val).ok()?
    };

    if crate::rules::template::validate_template(&raw_body).is_err() {
        Some(format!("{{% raw %}}{raw_body}{{% endraw %}}"))
    } else {
        Some(raw_body)
    }
}

fn synthesize_value_from_schema(schema: &Value, depth: usize) -> Value {
    if depth > 8 {
        return Value::Object(Map::new());
    }
    let Some(obj) = schema.as_object() else {
        return Value::Null;
    };

    if let Some(ex) = obj.get("example") {
        return ex.clone();
    }
    if let Some(ex0) = obj
        .get("examples")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        return ex0.clone();
    }
    if let Some(def) = obj.get("default") {
        return def.clone();
    }
    if let Some(c) = obj.get("const") {
        return c.clone();
    }
    if let Some(e0) = obj
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        return e0.clone();
    }

    if let Some(all_of) = obj.get("allOf").and_then(Value::as_array) {
        let mut merged = Map::new();
        for sub in all_of {
            if let Value::Object(sub_map) = synthesize_value_from_schema(sub, depth + 1) {
                for (k, v) in sub_map {
                    merged.insert(k, v);
                }
            }
        }
        if !merged.is_empty() {
            return Value::Object(merged);
        }
    }

    if let Some(first_sub) = obj
        .get("oneOf")
        .or_else(|| obj.get("anyOf"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        return synthesize_value_from_schema(first_sub, depth + 1);
    }

    let primary_type = match obj.get("type") {
        Some(Value::String(t)) => t.as_str(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("null"),
        _ => {
            if obj.contains_key("properties") {
                "object"
            } else if obj.contains_key("items") {
                "array"
            } else {
                "string"
            }
        }
    };

    match primary_type {
        "object" => {
            let mut map = Map::new();
            if let Some(props) = obj.get("properties").and_then(Value::as_object) {
                let mut keys: Vec<&String> = props.keys().collect();
                keys.sort();
                for k in keys {
                    if let Some(prop_schema) = props.get(k) {
                        map.insert(
                            k.clone(),
                            synthesize_value_from_schema(prop_schema, depth + 1),
                        );
                    }
                }
            }
            Value::Object(map)
        }
        "array" => {
            let item_val = obj.get("items").map_or(Value::Null, |it| {
                synthesize_value_from_schema(it, depth + 1)
            });
            Value::Array(vec![item_val])
        }
        "integer" => {
            let num = obj.get("minimum").and_then(Value::as_i64).unwrap_or(0);
            Value::Number(num.into())
        }
        "number" => {
            let num = obj
                .get("minimum")
                .and_then(Value::as_f64)
                .and_then(serde_json::Number::from_f64)
                .unwrap_or_else(|| serde_json::Number::from(0));
            Value::Number(num)
        }
        "boolean" => Value::Bool(true),
        "null" => Value::Null,
        _ => {
            let format = obj.get("format").and_then(Value::as_str).unwrap_or("");
            let s = match format {
                "uuid" => "00000000-0000-0000-0000-000000000000",
                "date-time" => "2026-01-01T00:00:00Z",
                "date" => "2026-01-01",
                "email" => "user@example.com",
                "uri" | "url" => "https://example.com",
                _ => "string",
            };
            Value::String(s.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_import_openapi_3_yaml_and_roundtrip_config_loader() {
        let spec = r##"
openapi: "3.0.3"
info:
  title: Users API
  version: "1.0.0"
servers:
  - url: "https://api.example.com/{env}/v1"
    variables:
      env:
        default: prod
paths:
  /users/{id}:
    parameters:
      - name: id
        in: path
        required: true
        schema:
          type: integer
    get:
      operationId: getUser
      responses:
        "200":
          description: User found
          headers:
            X-RateLimit:
              schema:
                type: integer
                example: 100
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/User"
        "404":
          description: Missing
          content:
            application/json:
              examples:
                notFound:
                  value:
                    error: "not found"
  /users:
    post:
      summary: Create User
      requestBody:
        required: true
        content:
          application/json:
            schema:
              $ref: "#/components/schemas/CreateUser"
      responses:
        "201":
          description: Created
          content:
            application/json:
              example:
                id: 99
                email: "created@example.com"
components:
  schemas:
    User:
      type: object
      properties:
        id:
          type: integer
          minimum: 1
        email:
          type: string
          format: email
    CreateUser:
      type: object
      required:
        - email
      properties:
        email:
          type: string
          format: email
        nickname:
          type: string
          nullable: true
"##;

        let dir = tempfile::tempdir().unwrap();
        let spec_path = dir.path().join("openapi.yaml");
        let out_path = dir.path().join("molock-generated.yaml");
        fs::write(&spec_path, spec).unwrap();

        let cfg = OpenApiImporter::import_to_yaml_file(&spec_path, &out_path).unwrap();
        assert_eq!(cfg.endpoints.len(), 2);

        let post_ep = &cfg.endpoints[0];
        assert_eq!(post_ep.name, "Create User");
        assert_eq!(post_ep.method, "POST");
        assert_eq!(post_ep.path, "/prod/v1/users");
        assert!(post_ep.schema.is_some());
        let schema_str = post_ep.schema.as_ref().unwrap().to_string();
        assert!(schema_str.contains("\"null\""));
        assert!(!schema_str.contains("\"nullable\""));
        assert_eq!(post_ep.responses[0].status, 201);
        assert!(post_ep.responses[0].default);

        let get_ep = &cfg.endpoints[1];
        assert_eq!(get_ep.name, "getUser");
        assert_eq!(get_ep.path, "/prod/v1/users/:id");
        assert_eq!(
            get_ep.path_regex.as_deref(),
            Some("^/prod/v1/users/(?:-?[0-9]+)$")
        );
        assert_eq!(get_ep.responses.len(), 2);
        assert_eq!(get_ep.responses[0].status, 200);
        assert!(get_ep.responses[0].default);
        assert_eq!(
            get_ep.responses[0]
                .headers
                .get("X-RateLimit")
                .map(String::as_str),
            Some("100")
        );
        let body_200: Value =
            serde_json::from_str(get_ep.responses[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body_200["id"], 1);
        assert_eq!(body_200["email"], "user@example.com");

        assert_eq!(get_ep.responses[1].status, 404);
        assert!(!get_ep.responses[1].default);
        assert!(get_ep.responses[1].condition.is_some());
    }

    #[test]
    fn test_import_openapi_31_json_cycles_and_errors() {
        let json_spec = r##"{
  "openapi": "3.1.0",
  "info": { "title": "Search", "version": "1.0" },
  "paths": {
    "/items": {
      "get": {
        "operationId": "searchItems",
        "parameters": [
          { "name": "q", "in": "query", "required": true, "schema": { "type": "string", "pattern": "^[a-z]+$" } },
          { "name": "opt", "in": "query", "required": false, "schema": { "type": "integer" } },
          { "name": "X-Tenant", "in": "header", "required": true, "schema": { "type": "string", "enum": ["acme", "beta"] } }
        ],
        "responses": {
          "default": {
            "description": "fallback",
            "content": {
              "application/json": {
                "schema": { "$ref": "#/components/schemas/Node" }
              }
            }
          }
        }
      },
      "post": {
        "operationId": "searchItems",
        "responses": {
          "202": { "description": "accepted" }
        }
      }
    }
  },
  "components": {
    "schemas": {
      "Node": {
        "type": "object",
        "properties": {
          "id": { "type": ["string", "null"], "format": "uuid" },
          "next": { "$ref": "#/components/schemas/Node" }
        }
      }
    }
  }
}"##;
        let eps = OpenApiImporter::endpoints_from_str(json_spec).unwrap();
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[0].name, "searchItems");
        assert_eq!(eps[1].name, "searchItems (#2)");

        let qre = eps[0].query_regex.as_ref().unwrap();
        assert_eq!(qre.get("q").map(String::as_str), Some("^(?:[a-z]+)$"));
        assert!(!qre.contains_key("opt"));

        let hre = eps[0].headers_regex.as_ref().unwrap();
        assert_eq!(
            hre.get("X-Tenant").map(String::as_str),
            Some("^(?:acme|beta)$")
        );

        let body_json: Value =
            serde_json::from_str(eps[0].responses[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body_json["id"], "00000000-0000-0000-0000-000000000000");

        // Error cases
        assert!(OpenApiImporter::endpoints_from_str("swagger: \"2.0\"\npaths: {}").is_err());
        assert!(OpenApiImporter::endpoints_from_str("openapi: \"3.0.0\"").is_err());
        assert!(
            OpenApiImporter::endpoints_from_str(
                "openapi: \"3.0.0\"\npaths:\n  /x:\n    get:\n      responses:\n        \"200\":\n          $ref: \"#/components/responses/Missing\""
            )
            .is_err()
        );
        assert!(
            OpenApiImporter::endpoints_from_str(
                "openapi: \"3.0.0\"\npaths:\n  /x:\n    get:\n      responses:\n        \"200\":\n          $ref: \"./external.yaml#/R\""
            )
            .is_err()
        );
    }

    #[test]
    fn test_synthesize_all_schema_types_and_config_helpers() {
        let spec = r##"
openapi: "3.1.0"
info:
  title: Full Types
  version: "1.0"
servers:
  - url: "/v2"
paths:
  /v{ver}/report:
    get:
      responses:
        "200":
          description: combined payload
          content:
            application/json:
              schema:
                allOf:
                  - type: object
                    properties:
                      created_at:
                        type: string
                        format: date-time
                      on_date:
                        type: string
                        format: date
                      homepage:
                        type: string
                        format: uri
                  - type: object
                    properties:
                      score:
                        type: number
                        minimum: 4.5
                      active:
                        type: boolean
                      tags:
                        type: array
                        items:
                          type: string
                          enum: ["alpha", "beta"]
                      kind:
                        oneOf:
                          - const: "summary"
                      note:
                        type: string
                        default: "default-note"
                      empty_field:
                        type: "null"
  /plain:
    post:
      responses:
        "200":
          description: text response with literal braces
          content:
            text/plain:
              example: "literal {{unclosed"
"##;
        let cfg = OpenApiImporter::config_from_str(spec).unwrap();
        assert_eq!(cfg.endpoints.len(), 2);

        let plain = &cfg.endpoints[0];
        assert_eq!(plain.path, "/v2/plain");
        assert_eq!(
            plain.responses[0].body.as_deref(),
            Some("{% raw %}literal {{unclosed{% endraw %}")
        );

        let report = &cfg.endpoints[1];
        assert_eq!(report.path, "/v2/v:ver/report");
        assert!(report.path_regex.is_some());
        let body: Value =
            serde_json::from_str(report.responses[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body["created_at"], "2026-01-01T00:00:00Z");
        assert_eq!(body["on_date"], "2026-01-01");
        assert_eq!(body["homepage"], "https://example.com");
        assert_eq!(body["score"], 4.5);
        assert_eq!(body["active"], true);
        assert_eq!(body["tags"], serde_json::json!(["alpha"]));
        assert_eq!(body["kind"], "summary");
        assert_eq!(body["note"], "default-note");
        assert!(body["empty_field"].is_null());
    }
}
