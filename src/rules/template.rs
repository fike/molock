// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::Endpoint;
use crate::rules::rng::ChaosRng;
use crate::rules::ExecutionContext;
use anyhow::Context;
use minijinja::value::{Enumerator, Object, ObjectRepr};
use minijinja::{escape_formatter, Environment, Error, ErrorKind, State, Value};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, OnceLock};
use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};
use uuid::Uuid;

const MAX_RANDOM_STRING_LEN: usize = 4096;
const ALPHANUMERIC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// Returns `true` if `source` contains MiniJinja template delimiters (`{{` or `{%`).
#[must_use]
pub fn is_dynamic_template(source: &str) -> bool {
    source.contains("{{") || source.contains("{%")
}

/// Validates template syntax without registering templates permanently.
///
/// # Errors
///
/// Returns an error if `source` contains dynamic delimiters with invalid MiniJinja syntax.
pub fn validate_template(source: &str) -> anyhow::Result<()> {
    if !is_dynamic_template(source) {
        return Ok(());
    }
    let mut env = build_base_environment(ChaosRng::unseeded());
    env.add_template_owned("validation", source.to_string())
        .map_err(|e| anyhow::anyhow!("Invalid template syntax: {e}"))
}

/// Pre-compiled template engine for response `body` and `headers`.
#[derive(Clone, Debug)]
pub struct TemplateEngine {
    env: Environment<'static>,
    name_to_unique_idx: HashMap<String, usize>,
}

impl Default for TemplateEngine {
    fn default() -> Self {
        Self::empty()
    }
}

impl TemplateEngine {
    /// Creates an empty `TemplateEngine` (used by direct unit tests without pre-compilation).
    #[must_use]
    pub fn empty() -> Self {
        Self::empty_with_rng(ChaosRng::unseeded())
    }

    /// Creates an empty `TemplateEngine` backed by the provided [`ChaosRng`].
    #[must_use]
    pub fn empty_with_rng(rng: ChaosRng) -> Self {
        Self {
            env: build_base_environment(rng),
            name_to_unique_idx: HashMap::new(),
        }
    }

    /// Compiles all dynamic `body` and `headers` templates across `endpoints`.
    ///
    /// # Errors
    ///
    /// Returns an error if any dynamic template contains invalid syntax.
    pub fn try_new(endpoints: &[Endpoint]) -> anyhow::Result<Self> {
        Self::try_new_with_rng(endpoints, ChaosRng::unseeded())
    }

    /// Compiles all dynamic `body` and `headers` templates across `endpoints` with the provided [`ChaosRng`].
    ///
    /// # Errors
    ///
    /// Returns an error if any dynamic template contains invalid syntax.
    pub fn try_new_with_rng(endpoints: &[Endpoint], rng: ChaosRng) -> anyhow::Result<Self> {
        let mut env = build_base_environment(rng);
        let mut name_counts: HashMap<&str, usize> = HashMap::with_capacity(endpoints.len());
        for endpoint in endpoints {
            *name_counts.entry(endpoint.name.as_str()).or_insert(0) += 1;
        }
        let mut name_to_unique_idx = HashMap::with_capacity(endpoints.len());

        for (endpoint_idx, endpoint) in endpoints.iter().enumerate() {
            if name_counts.get(endpoint.name.as_str()).copied() == Some(1) {
                name_to_unique_idx.insert(endpoint.name.clone(), endpoint_idx);
            }
            for (resp_idx, response) in endpoint.responses.iter().enumerate() {
                if let Some(ref body) = response.body {
                    if is_dynamic_template(body) {
                        let key = body_template_key(endpoint_idx, resp_idx);
                        env.add_template_owned(key, body.clone()).with_context(|| {
                            format!(
                                "Invalid body template on endpoint '{}' response #{resp_idx}",
                                endpoint.name
                            )
                        })?;
                    }
                } else if let Some(ref body_file) = response.body_file {
                    if response.template {
                        let text = std::fs::read_to_string(body_file).with_context(|| {
                            format!(
                                "Failed to read templated body_file '{}' on endpoint '{}' response #{resp_idx}",
                                body_file, endpoint.name
                            )
                        })?;
                        if is_dynamic_template(&text) {
                            let key = body_template_key(endpoint_idx, resp_idx);
                            env.add_template_owned(key, text).with_context(|| {
                                format!(
                                    "Invalid body_file template on endpoint '{}' response #{resp_idx}",
                                    endpoint.name
                                )
                            })?;
                        }
                    }
                }

                for (hdr_name, hdr_val) in &response.headers {
                    if is_dynamic_template(hdr_val) {
                        let key = header_template_key(endpoint_idx, resp_idx, hdr_name);
                        env.add_template_owned(key, hdr_val.clone())
                            .with_context(|| {
                                format!(
                                    "Invalid header '{hdr_name}' template on endpoint '{}' response #{resp_idx}",
                                    endpoint.name
                                )
                            })?;
                    }
                }

                if let Some(ref events) = response.sse {
                    for (ev_idx, ev) in events.iter().enumerate() {
                        for (field, src) in [
                            ("data", Some(ev.data.as_str())),
                            ("event", ev.event.as_deref()),
                            ("id", ev.id.as_deref()),
                        ] {
                            if let Some(raw) = src.filter(|s| is_dynamic_template(s)) {
                                let key = sse_template_key(endpoint_idx, resp_idx, ev_idx, field);
                                env.add_template_owned(key, raw.to_string()).with_context(|| {
                                    format!(
                                        "Invalid SSE event #{ev_idx} {field} template on endpoint '{}' response #{resp_idx}",
                                        endpoint.name
                                    )
                                })?;
                            }
                        }
                    }
                }

                for (cb_idx, cb) in response.callbacks.iter().enumerate() {
                    if is_dynamic_template(&cb.url) {
                        let key = callback_template_key(endpoint_idx, resp_idx, cb_idx, "url");
                        env.add_template_owned(key, cb.url.clone()).with_context(|| {
                            format!(
                                "Invalid callback #{cb_idx} url template on endpoint '{}' response #{resp_idx}",
                                endpoint.name
                            )
                        })?;
                    }
                    if let Some(ref cb_body) = cb.body {
                        if is_dynamic_template(cb_body) {
                            let key = callback_template_key(endpoint_idx, resp_idx, cb_idx, "body");
                            env.add_template_owned(key, cb_body.clone()).with_context(|| {
                                format!(
                                    "Invalid callback #{cb_idx} body template on endpoint '{}' response #{resp_idx}",
                                    endpoint.name
                                )
                            })?;
                        }
                    } else if let Some(ref cb_file) = cb.body_file {
                        if cb.template {
                            let text = std::fs::read_to_string(cb_file).with_context(|| {
                                format!(
                                    "Failed to read templated callback #{cb_idx} body_file '{cb_file}' on endpoint '{}' response #{resp_idx}",
                                    endpoint.name
                                )
                            })?;
                            if is_dynamic_template(&text) {
                                let key = callback_template_key(
                                    endpoint_idx,
                                    resp_idx,
                                    cb_idx,
                                    "body_file",
                                );
                                env.add_template_owned(key, text).with_context(|| {
                                    format!(
                                        "Invalid callback #{cb_idx} body_file template on endpoint '{}' response #{resp_idx}",
                                        endpoint.name
                                    )
                                })?;
                            }
                        }
                    }
                    for (hdr_name, hdr_val) in &cb.headers {
                        if is_dynamic_template(hdr_val) {
                            let field = format!("hdr:{hdr_name}");
                            let key = callback_template_key(endpoint_idx, resp_idx, cb_idx, &field);
                            env.add_template_owned(key, hdr_val.clone()).with_context(|| {
                                format!(
                                    "Invalid callback #{cb_idx} header '{hdr_name}' template on endpoint '{}' response #{resp_idx}",
                                    endpoint.name
                                )
                            })?;
                        }
                    }
                }
            }
        }

        Ok(Self {
            env,
            name_to_unique_idx,
        })
    }

    /// Renders a response `body` for a specific endpoint index, bypassing MiniJinja for static text.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub(crate) fn render_body_at(
        &self,
        endpoint_idx: usize,
        response_idx: usize,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        let key = body_template_key(endpoint_idx, response_idx);
        self.render_key_or_fallback(&key, source, ctx)
    }

    /// Renders a response `body`, bypassing MiniJinja completely for static strings.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub fn render_body(
        &self,
        endpoint_name: &str,
        response_idx: usize,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        if let Some(&endpoint_idx) = self.name_to_unique_idx.get(endpoint_name) {
            return self.render_body_at(endpoint_idx, response_idx, source, ctx);
        }
        self.render_str(source, ctx)
    }

    /// Renders a response header value for a specific endpoint index, bypassing MiniJinja for static text.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub(crate) fn render_header_at(
        &self,
        endpoint_idx: usize,
        response_idx: usize,
        header_name: &str,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        let key = header_template_key(endpoint_idx, response_idx, header_name);
        self.render_key_or_fallback(&key, source, ctx)
    }

    /// Renders a response header value, bypassing MiniJinja completely for static strings.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub fn render_header(
        &self,
        endpoint_name: &str,
        response_idx: usize,
        header_name: &str,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        if let Some(&endpoint_idx) = self.name_to_unique_idx.get(endpoint_name) {
            return self.render_header_at(endpoint_idx, response_idx, header_name, source, ctx);
        }
        self.render_str(source, ctx)
    }

    /// Renders an SSE event field for a specific endpoint index, bypassing MiniJinja for static text.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub(crate) fn render_sse_field_at(
        &self,
        endpoint_idx: usize,
        response_idx: usize,
        event_idx: usize,
        field: &str,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        let key = sse_template_key(endpoint_idx, response_idx, event_idx, field);
        self.render_key_or_fallback(&key, source, ctx)
    }

    /// Renders an SSE event field (`data`, `event`, or `id`), bypassing MiniJinja for static text.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub fn render_sse_field(
        &self,
        endpoint_name: &str,
        response_idx: usize,
        event_idx: usize,
        field: &str,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        if let Some(&endpoint_idx) = self.name_to_unique_idx.get(endpoint_name) {
            return self.render_sse_field_at(
                endpoint_idx,
                response_idx,
                event_idx,
                field,
                source,
                ctx,
            );
        }
        self.render_str(source, ctx)
    }

    /// Renders a callback field for a specific endpoint index, bypassing MiniJinja for static text.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub(crate) fn render_callback_field_at(
        &self,
        endpoint_idx: usize,
        response_idx: usize,
        callback_idx: usize,
        field: &str,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        let key = callback_template_key(endpoint_idx, response_idx, callback_idx, field);
        self.render_key_or_fallback(&key, source, ctx)
    }

    /// Renders a callback field (`url`, `body`, `body_file`, or `hdr:<name>`), bypassing MiniJinja for static text.
    ///
    /// # Errors
    ///
    /// Returns an error if template evaluation fails.
    pub fn render_callback_field(
        &self,
        endpoint_name: &str,
        response_idx: usize,
        callback_idx: usize,
        field: &str,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        if let Some(&endpoint_idx) = self.name_to_unique_idx.get(endpoint_name) {
            return self.render_callback_field_at(
                endpoint_idx,
                response_idx,
                callback_idx,
                field,
                source,
                ctx,
            );
        }
        self.render_str(source, ctx)
    }

    /// Renders an ad-hoc template string directly against `ctx`.
    ///
    /// # Errors
    ///
    /// Returns an error if template parsing or evaluation fails.
    pub fn render_str(&self, source: &str, ctx: &Value) -> anyhow::Result<String> {
        if !is_dynamic_template(source) {
            return Ok(source.to_string());
        }
        self.env
            .render_str(source, ctx)
            .map_err(|e| anyhow::anyhow!("Template render error: {e}"))
    }

    fn render_key_or_fallback(
        &self,
        key: &str,
        source: &str,
        ctx: &Value,
    ) -> anyhow::Result<String> {
        if let Ok(tmpl) = self.env.get_template(key) {
            tmpl.render(ctx)
                .map_err(|e| anyhow::anyhow!("Template render error for '{key}': {e}"))
        } else {
            self.env
                .render_str(source, ctx)
                .map_err(|e| anyhow::anyhow!("Template render error: {e}"))
        }
    }
}

fn body_template_key(endpoint_idx: usize, resp_idx: usize) -> String {
    format!("b\0{endpoint_idx}\0{resp_idx}")
}

fn header_template_key(endpoint_idx: usize, resp_idx: usize, hdr_name: &str) -> String {
    format!("h\0{endpoint_idx}\0{resp_idx}\0{hdr_name}")
}

fn sse_template_key(endpoint_idx: usize, resp_idx: usize, event_idx: usize, field: &str) -> String {
    format!("s\0{endpoint_idx}\0{resp_idx}\0{event_idx}\0{field}")
}

fn callback_template_key(
    endpoint_idx: usize,
    resp_idx: usize,
    callback_idx: usize,
    field: &str,
) -> String {
    format!("c\0{endpoint_idx}\0{resp_idx}\0{callback_idx}\0{field}")
}

fn utc_with_offset(offset_secs: i64) -> Result<OffsetDateTime, Error> {
    OffsetDateTime::now_utc()
        .checked_add(Duration::seconds(offset_secs))
        .ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidOperation,
                format!("timestamp offset ({offset_secs}s) is out of range"),
            )
        })
}

fn format_utc_rfc3339(offset_secs: i64) -> Result<String, Error> {
    let ts = utc_with_offset(offset_secs)?;
    ts.format(&Rfc3339).map_err(|err| {
        Error::new(
            ErrorKind::InvalidOperation,
            format!("failed to format RFC 3339 timestamp: {err}"),
        )
    })
}

fn build_base_environment(rng: ChaosRng) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_formatter(|out, state, value| {
        escape_formatter(
            out,
            state,
            if value.is_none() {
                &Value::UNDEFINED
            } else {
                value
            },
        )
    });

    env.add_global("uuid", Value::from_object(UuidObject));
    env.add_global(
        "timestamp",
        Value::from_object(TimestampObject { offset_secs: 0 }),
    );
    env.add_global(
        "timestamp_plus_60s",
        Value::from_object(TimestampObject { offset_secs: 60 }),
    );

    env.add_function("now", |offset_secs: Option<i64>| -> Result<String, Error> {
        format_utc_rfc3339(offset_secs.unwrap_or(0))
    });
    env.add_function(
        "unix_timestamp",
        |offset_secs: Option<i64>| -> Result<i64, Error> {
            Ok(utc_with_offset(offset_secs.unwrap_or(0))?.unix_timestamp())
        },
    );
    let rng_int = rng.clone();
    env.add_function(
        "random_int",
        move |min: Option<i64>, max: Option<i64>| -> Result<i64, Error> {
            let lo = min.unwrap_or(0);
            let hi = max.unwrap_or(100);
            if lo > hi {
                return Err(Error::new(
                    ErrorKind::InvalidOperation,
                    format!("random_int min ({lo}) cannot exceed max ({hi})"),
                ));
            }
            Ok(rng_int.random_i64_inclusive(lo, hi))
        },
    );
    let rng_str = rng;
    env.add_function("random_string", move |len: Option<usize>| -> String {
        let target_len = len.unwrap_or(16).min(MAX_RANDOM_STRING_LEN);
        let mut out = String::with_capacity(target_len);
        for _ in 0..target_len {
            let idx = rng_str.random_usize_below(ALPHANUMERIC.len());
            out.push(ALPHANUMERIC[idx] as char);
        }
        out
    });

    env
}

#[derive(Debug)]
struct UuidObject;

impl Object for UuidObject {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &mut State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        if !args.is_empty() {
            return Err(Error::new(
                ErrorKind::TooManyArguments,
                "uuid() takes no arguments",
            ));
        }
        Ok(Value::from(Uuid::new_v4().to_string()))
    }

    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Uuid::new_v4())
    }
}

#[derive(Debug)]
struct TimestampObject {
    offset_secs: i64,
}

impl Object for TimestampObject {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &mut State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        let extra = match args {
            [] => 0_i64,
            [v] => i64::try_from(v.clone()).map_err(|_| {
                Error::new(
                    ErrorKind::InvalidOperation,
                    "timestamp(offset_secs) expects an integer offset",
                )
            })?,
            _ => {
                return Err(Error::new(
                    ErrorKind::TooManyArguments,
                    "timestamp() accepts at most 1 argument",
                ))
            }
        };
        let total_offset = self
            .offset_secs
            .checked_add(extra)
            .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "timestamp offset overflow"))?;
        Ok(Value::from(format_utc_rfc3339(total_offset)?))
    }

    fn render(self: &Arc<Self>, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let formatted = format_utc_rfc3339(self.offset_secs).map_err(|_| fmt::Error)?;
        f.write_str(&formatted)
    }
}

/// Lazily evaluates HTTP request variables exposed to response templates.
#[derive(Debug)]
pub struct RequestTemplateContext {
    method: String,
    path: String,
    client_ip: String,
    request_id: String,
    request_count: u64,
    raw_query: String,
    raw_body: Option<String>,
    pre_parsed_body: Option<serde_json::Value>,
    raw_headers: HashMap<String, String>,
    path_params: HashMap<String, String>,
    cached_headers: OnceLock<Value>,
    cached_query: OnceLock<Value>,
    cached_params: OnceLock<Value>,
    cached_body: OnceLock<Value>,
}

impl RequestTemplateContext {
    /// Builds a lazy `minijinja::Value` wrapping the HTTP request context.
    #[must_use]
    pub fn into_value(
        ctx: &ExecutionContext,
        request_count: u64,
        request_id: String,
        pre_parsed_body: Option<&serde_json::Value>,
    ) -> Value {
        Value::from_object(Self {
            method: ctx.method.clone(),
            path: ctx.path.clone(),
            client_ip: ctx.client_ip.clone(),
            request_id,
            request_count,
            raw_query: ctx.query.clone(),
            raw_body: ctx.body.clone(),
            pre_parsed_body: pre_parsed_body.cloned(),
            raw_headers: ctx.headers.clone(),
            path_params: ctx.path_params.clone(),
            cached_headers: OnceLock::new(),
            cached_query: OnceLock::new(),
            cached_params: OnceLock::new(),
            cached_body: OnceLock::new(),
        })
    }

    fn headers_value(&self) -> &Value {
        self.cached_headers.get_or_init(|| {
            let map: BTreeMap<String, String> = self
                .raw_headers
                .iter()
                .map(|(k, v)| (k.to_lowercase(), v.clone()))
                .collect();
            Value::from(map)
        })
    }

    fn query_value(&self) -> &Value {
        self.cached_query.get_or_init(|| {
            let map: BTreeMap<String, String> =
                url::form_urlencoded::parse(self.raw_query.as_bytes())
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
            Value::from(map)
        })
    }

    fn params_value(&self) -> &Value {
        self.cached_params.get_or_init(|| {
            let map: BTreeMap<String, String> = self
                .path_params
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            Value::from(map)
        })
    }

    fn body_value(&self) -> &Value {
        self.cached_body.get_or_init(|| {
            if let Some(ref val) = self.pre_parsed_body {
                return json_to_minijinja_value(val);
            }
            self.raw_body
                .as_deref()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                .map_or_else(
                    || Value::from(BTreeMap::<String, Value>::new()),
                    |val| json_to_minijinja_value(&val),
                )
        })
    }
}

fn json_to_minijinja_value(val: &serde_json::Value) -> Value {
    match val {
        serde_json::Value::Null => Value::from(()),
        serde_json::Value::Bool(b) => Value::from(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::from(i)
            } else if let Some(u) = n.as_u64() {
                Value::from(u)
            } else if let Some(f) = n.as_f64() {
                Value::from(f)
            } else {
                Value::from(())
            }
        }
        serde_json::Value::String(s) => Value::from(s.as_str()),
        serde_json::Value::Array(items) => Value::from(
            items
                .iter()
                .map(json_to_minijinja_value)
                .collect::<Vec<_>>(),
        ),
        serde_json::Value::Object(map) => {
            let btree: BTreeMap<String, Value> = map
                .iter()
                .map(|(k, v)| (k.clone(), json_to_minijinja_value(v)))
                .collect();
            Value::from(btree)
        }
    }
}

impl Object for RequestTemplateContext {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Map
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        self.get_value_by_str(key.as_str()?)
    }

    fn get_value_by_str(self: &Arc<Self>, key: &str) -> Option<Value> {
        match key {
            "method" => Some(Value::from(self.method.as_str())),
            "path" => Some(Value::from(self.path.as_str())),
            "client_ip" => Some(Value::from(self.client_ip.as_str())),
            "request_id" => Some(Value::from(self.request_id.as_str())),
            "request_count" => Some(Value::from(self.request_count)),
            "request_body" => Some(Value::from(self.raw_body.as_deref().unwrap_or(""))),
            "body" => Some(self.body_value().clone()),
            "headers" => Some(self.headers_value().clone()),
            "query" => Some(self.query_value().clone()),
            "params" => Some(self.params_value().clone()),
            other => self.path_params.get(other).map(|v| Value::from(v.as_str())),
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Values(vec![
            Value::from("method"),
            Value::from("path"),
            Value::from("client_ip"),
            Value::from("request_id"),
            Value::from("request_count"),
            Value::from("request_body"),
            Value::from("body"),
            Value::from("headers"),
            Value::from("query"),
            Value::from("params"),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Endpoint, Response};

    fn sample_ctx() -> ExecutionContext {
        ExecutionContext {
            method: "POST".to_string(),
            path: "/webhooks/stripe".to_string(),
            query: "page=2&sort=asc".to_string(),
            headers: HashMap::from([("Authorization".to_string(), "Bearer tok-123".to_string())]),
            body: Some(r#"{"event":"payment.paid","user":{"email":"a@b.c"}}"#.to_string()),
            client_ip: "10.0.0.5".to_string(),
            path_params: HashMap::from([("provider".to_string(), "stripe".to_string())]),
        }
    }

    #[test]
    fn test_distinct_uuid_rendering_and_call() {
        let engine = TemplateEngine::empty();
        let ctx_val =
            RequestTemplateContext::into_value(&sample_ctx(), 1, "req-1".to_string(), None);

        let rendered_vars: serde_json::Value = serde_json::from_str(
            &engine
                .render_str(r#"{"a":"{{uuid}}","b":"{{uuid}}"}"#, &ctx_val)
                .unwrap(),
        )
        .unwrap();
        assert_ne!(rendered_vars["a"], rendered_vars["b"]);
        assert!(Uuid::parse_str(rendered_vars["a"].as_str().unwrap()).is_ok());

        let rendered_calls: serde_json::Value = serde_json::from_str(
            &engine
                .render_str(r#"{"a":"{{uuid()}}","b":"{{uuid()}}"}"#, &ctx_val)
                .unwrap(),
        )
        .unwrap();
        assert_ne!(rendered_calls["a"], rendered_calls["b"]);
        assert!(Uuid::parse_str(rendered_calls["a"].as_str().unwrap()).is_ok());
    }

    #[test]
    fn test_body_headers_query_arithmetic_and_builtin_helpers() {
        let endpoint = Endpoint {
            name: "Hook".to_string(),
            method: "POST".to_string(),
            path: "/webhooks/:provider".to_string(),
            stateful: true,
            state_key: None,
            schema: None,
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            proxy: None,
            responses: vec![Response {
                status: 200,
                delay: None,
                body: Some(
                    r#"{"provider":"{{provider}}","event":"{{body.event}}","email":"{{body.user.email}}","auth":"{{headers.authorization}}","page":"{{query.page}}","missing":"{{body.absent}}"}"#
                        .to_string(),
                ),
                headers: HashMap::from([
                    ("Location".to_string(), "/events/{{uuid}}".to_string()),
                    (
                        "X-RateLimit-Remaining".to_string(),
                        "{{5 - request_count}}".to_string(),
                    ),
                    (
                        "X-RateLimit-Reset".to_string(),
                        "{{timestamp_plus_60s}}".to_string(),
                    ),
                ]),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
        };

        let engine = TemplateEngine::try_new(std::slice::from_ref(&endpoint)).unwrap();
        let ctx_val =
            RequestTemplateContext::into_value(&sample_ctx(), 2, "req-99".to_string(), None);

        let body_out = engine
            .render_body(
                "Hook",
                0,
                endpoint.responses[0].body.as_deref().unwrap(),
                &ctx_val,
            )
            .unwrap();
        let json: serde_json::Value = serde_json::from_str(&body_out).unwrap();
        assert_eq!(json["provider"], "stripe");
        assert_eq!(json["event"], "payment.paid");
        assert_eq!(json["email"], "a@b.c");
        assert_eq!(json["auth"], "Bearer tok-123");
        assert_eq!(json["page"], "2");
        assert_eq!(json["missing"], "");

        let rem = engine
            .render_header(
                "Hook",
                0,
                "X-RateLimit-Remaining",
                "{{5 - request_count}}",
                &ctx_val,
            )
            .unwrap();
        assert_eq!(rem, "3");

        let helpers_out = engine
            .render_str(
                "{{now()}}|{{now(-60)}}|{{unix_timestamp(60)}}|{{random_int(10, 20)}}|{{random_string(12)}}",
                &ctx_val,
            )
            .unwrap();
        let parts: Vec<&str> = helpers_out.split('|').collect();
        assert_eq!(parts.len(), 5);
        assert!(OffsetDateTime::parse(parts[0], &Rfc3339).is_ok());
        assert!(OffsetDateTime::parse(parts[1], &Rfc3339).is_ok());
        assert!(parts[2].parse::<i64>().is_ok());
        let ri: i64 = parts[3].parse().unwrap();
        assert!((10..=20).contains(&ri));
        assert_eq!(parts[4].len(), 12);
    }

    #[test]
    fn test_static_bypass_and_syntax_validation() {
        assert!(!is_dynamic_template(r#"{"static":"ok"}"#));
        assert!(is_dynamic_template("hello {{id}}"));
        assert!(is_dynamic_template("{% if ok %}1{% endif %}"));

        assert!(validate_template("static string").is_ok());
        assert!(validate_template("hello {{id}}").is_ok());
        assert!(validate_template("hello {{ unclosed").is_err());
    }

    #[test]
    fn test_template_engine_edge_cases_and_json_types() {
        let default_engine = TemplateEngine::default();
        let mut ctx = sample_ctx();
        ctx.body = Some(
            r#"{"flag":true,"nothing":null,"ratio":1.5,"tags":["alpha","beta"],"meta":{"k":"v"}}"#
                .to_string(),
        );
        let pre_parsed: serde_json::Value =
            serde_json::from_str(ctx.body.as_deref().unwrap()).unwrap();
        let ctx_val =
            RequestTemplateContext::into_value(&ctx, 1, "req-42".to_string(), Some(&pre_parsed));

        let rendered = default_engine
            .render_str(
                "{{method}}|{{path}}|{{client_ip}}|{{request_id}}|{{params.provider}}|{{body.flag}}|{{body.flag|tojson}}|{{body.nothing}}|{{body.ratio}}|{{body.tags[0]}}|{{body.meta.k}}|{{timestamp}}|{{timestamp()}}|{{timestamp(10)}}|{{random_int()}}|{{random_string()}}|{{request_body}}",
                &ctx_val,
            )
            .unwrap();
        let parts: Vec<&str> = rendered.split('|').collect();
        assert_eq!(parts[0], "POST");
        assert_eq!(parts[1], "/webhooks/stripe");
        assert_eq!(parts[2], "10.0.0.5");
        assert_eq!(parts[3], "req-42");
        assert_eq!(parts[4], "stripe");
        assert_eq!(parts[5], "True");
        assert_eq!(parts[6], "true");
        assert_eq!(parts[7], "");
        assert_eq!(parts[8], "1.5");
        assert_eq!(parts[9], "alpha");
        assert_eq!(parts[10], "v");
        assert!(OffsetDateTime::parse(parts[11], &Rfc3339).is_ok());
        assert!(OffsetDateTime::parse(parts[12], &Rfc3339).is_ok());
        assert!(OffsetDateTime::parse(parts[13], &Rfc3339).is_ok());
        assert!(parts[14].parse::<i64>().is_ok());
        assert_eq!(parts[15].len(), 16);
        assert!(parts[16].contains("\"ratio\":1.5"));

        // Static bypass & fallback rendering
        assert_eq!(
            default_engine
                .render_body("Missing", 0, "plain text", &ctx_val)
                .unwrap(),
            "plain text"
        );
        assert_eq!(
            default_engine
                .render_header("Missing", 0, "X-Static", "value", &ctx_val)
                .unwrap(),
            "value"
        );
        assert_eq!(
            default_engine.render_str("plain", &ctx_val).unwrap(),
            "plain"
        );

        // Helper & render error branches
        assert!(default_engine.render_str("{{uuid(1)}}", &ctx_val).is_err());
        assert!(default_engine
            .render_str("{{timestamp('bad')}}", &ctx_val)
            .is_err());
        assert!(default_engine
            .render_str("{{timestamp(1, 2)}}", &ctx_val)
            .is_err());
        assert!(default_engine
            .render_str("{{random_int(10, 1)}}", &ctx_val)
            .is_err());

        // Template enumeration + invalid JSON raw body fallback
        let mut bad_json_ctx = sample_ctx();
        bad_json_ctx.body = Some("not-json".to_string());
        let bad_val =
            RequestTemplateContext::into_value(&bad_json_ctx, 1, "req-0".to_string(), None);
        assert!(default_engine
            .render_str("{{body.field}}|{{debug()}}", &bad_val)
            .unwrap()
            .starts_with('|'));

        // Compile-time validation failures in TemplateEngine::try_new
        let bad_body_ep = Endpoint {
            name: "BadBody".to_string(),
            method: "GET".to_string(),
            path: "/b".to_string(),
            stateful: false,
            state_key: None,
            schema: None,
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
            proxy: None,
            responses: vec![Response {
                status: 200,
                delay: None,
                body: Some("{{ broken".to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: true,
                ..Response::default()
            }],
        };
        assert!(TemplateEngine::try_new(std::slice::from_ref(&bad_body_ep)).is_err());

        let mut bad_hdr_ep = bad_body_ep;
        bad_hdr_ep.responses[0].body = None;
        bad_hdr_ep.responses[0]
            .headers
            .insert("X-Test".to_string(), "{% if %}".to_string());
        assert!(TemplateEngine::try_new(std::slice::from_ref(&bad_hdr_ep)).is_err());
    }

    #[test]
    fn test_timestamp_offset_ordering_and_overflow() {
        let engine = TemplateEngine::default();
        let ctx = sample_ctx();
        let ctx_val = RequestTemplateContext::into_value(&ctx, 1, "req-ts".to_string(), None);

        let rendered = engine
            .render_str(
                "{{now()}}|{{now(60)}}|{{unix_timestamp()}}|{{unix_timestamp(60)}}",
                &ctx_val,
            )
            .unwrap();
        let parts: Vec<&str> = rendered.split('|').collect();
        assert_eq!(parts.len(), 4);

        let unix_now: i64 = parts[2].parse().unwrap();
        let unix_plus_60: i64 = parts[3].parse().unwrap();
        assert!(
            (59..=61).contains(&(unix_plus_60 - unix_now)),
            "expected ~60s delta between unix_timestamp(60) and unix_timestamp(), got {}",
            unix_plus_60 - unix_now
        );

        let rfc_now = OffsetDateTime::parse(parts[0], &Rfc3339).unwrap();
        let rfc_plus_60 = OffsetDateTime::parse(parts[1], &Rfc3339).unwrap();
        let rfc_delta = (rfc_plus_60 - rfc_now).whole_seconds();
        assert!(
            (59..=61).contains(&rfc_delta),
            "expected ~60s delta between now(60) and now(), got {rfc_delta}"
        );

        assert!(engine
            .render_str("{{now(999999999999999)}}", &ctx_val)
            .is_err());
        assert!(engine
            .render_str("{{unix_timestamp(999999999999999)}}", &ctx_val)
            .is_err());
        assert!(engine
            .render_str("{{timestamp(999999999999999)}}", &ctx_val)
            .is_err());
    }

    #[test]
    fn test_seeded_random_template_helpers_are_deterministic() {
        let engine_a = TemplateEngine::empty_with_rng(ChaosRng::seeded(777));
        let engine_b = TemplateEngine::empty_with_rng(ChaosRng::seeded(777));
        let engine_c = TemplateEngine::empty_with_rng(ChaosRng::seeded(888));
        let ctx = sample_ctx();
        let ctx_val = RequestTemplateContext::into_value(&ctx, 1, "req-seed".to_string(), None);
        let tpl = "{{random_int(1, 100000)}}|{{random_string(16)}}";

        let seq_a: Vec<String> = (0..4)
            .map(|_| engine_a.render_str(tpl, &ctx_val).unwrap())
            .collect();
        let seq_b: Vec<String> = (0..4)
            .map(|_| engine_b.render_str(tpl, &ctx_val).unwrap())
            .collect();
        let seq_c: Vec<String> = (0..4)
            .map(|_| engine_c.render_str(tpl, &ctx_val).unwrap())
            .collect();

        assert_eq!(seq_a, seq_b);
        assert_ne!(seq_a, seq_c);
    }
}
