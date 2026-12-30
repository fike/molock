// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::{Endpoint, Response};
use crate::rules::condition::CompiledCondition;
use crate::rules::rng::ChaosRng;
use crate::rules::state::StateManager;
use crate::rules::template::{RequestTemplateContext, TemplateEngine};
use crate::rules::{ExecutionContext, PreparedCallback, PreparedSseEvent, RuleResponse};
use actix_web::web::Bytes;
use anyhow::Context;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tracing::debug;

#[derive(Clone)]
pub struct ResponseExecutor {
    state_manager: Arc<StateManager>,
    compiled_conditions: Arc<HashMap<(usize, usize), CompiledCondition>>,
    template_engine: Arc<TemplateEngine>,
    preloaded_files: Arc<HashMap<(usize, usize), Bytes>>,
    preloaded_callback_files: Arc<HashMap<(usize, usize, usize), Bytes>>,
    rng: ChaosRng,
}

impl ResponseExecutor {
    /// Creates a new `ResponseExecutor` without pre-compiled conditions or templates.
    #[must_use]
    pub fn new(state_manager: Arc<StateManager>) -> Self {
        Self {
            state_manager,
            compiled_conditions: Arc::new(HashMap::new()),
            template_engine: Arc::new(TemplateEngine::empty()),
            preloaded_files: Arc::new(HashMap::new()),
            preloaded_callback_files: Arc::new(HashMap::new()),
            rng: ChaosRng::unseeded(),
        }
    }

    /// Creates a new `ResponseExecutor`, pre-compiling all response `condition` expressions, templates,
    /// and external `body_file` payloads.
    ///
    /// # Errors
    ///
    /// Returns an error if any response `condition`, template, or `body_file` fails validation or loading.
    pub fn try_new(
        endpoints: &[Endpoint],
        state_manager: Arc<StateManager>,
    ) -> anyhow::Result<Self> {
        Self::try_new_with_rng(endpoints, state_manager, ChaosRng::unseeded())
    }

    /// Creates a new `ResponseExecutor` backed by the provided [`ChaosRng`].
    ///
    /// # Errors
    ///
    /// Returns an error if any response `condition`, template, or `body_file` fails validation or loading.
    pub fn try_new_with_rng(
        endpoints: &[Endpoint],
        state_manager: Arc<StateManager>,
        rng: ChaosRng,
    ) -> anyhow::Result<Self> {
        let mut compiled_conditions = HashMap::new();
        let mut preloaded_files = HashMap::new();
        let mut preloaded_callback_files = HashMap::new();
        for (endpoint_idx, endpoint) in endpoints.iter().enumerate() {
            for (idx, response) in endpoint.responses.iter().enumerate() {
                if let Some(ref cond) = response.condition {
                    let compiled = CompiledCondition::compile(cond).with_context(|| {
                        format!(
                            "Failed to compile condition '{}' for endpoint '{}'",
                            cond, endpoint.name
                        )
                    })?;
                    compiled_conditions.insert((endpoint_idx, idx), compiled);
                }
                if let Some(ref body_file) = response.body_file {
                    let bytes = std::fs::read(body_file).with_context(|| {
                        format!(
                            "Failed to preload body_file '{}' for endpoint '{}'",
                            body_file, endpoint.name
                        )
                    })?;
                    preloaded_files.insert((endpoint_idx, idx), Bytes::from(bytes));
                }
                for (cb_idx, cb) in response.callbacks.iter().enumerate() {
                    if let Some(ref cb_file) = cb.body_file {
                        let bytes = std::fs::read(cb_file).with_context(|| {
                            format!(
                                "Failed to preload callback #{cb_idx} body_file '{cb_file}' for endpoint '{}'",
                                endpoint.name
                            )
                        })?;
                        preloaded_callback_files
                            .insert((endpoint_idx, idx, cb_idx), Bytes::from(bytes));
                    }
                }
            }
        }
        let template_engine = TemplateEngine::try_new_with_rng(endpoints, rng.clone())?;

        Ok(Self {
            state_manager,
            compiled_conditions: Arc::new(compiled_conditions),
            template_engine: Arc::new(template_engine),
            preloaded_files: Arc::new(preloaded_files),
            preloaded_callback_files: Arc::new(preloaded_callback_files),
            rng,
        })
    }

    /// Returns the shared `StateManager` instance.
    #[must_use]
    pub fn state_manager(&self) -> Arc<StateManager> {
        self.state_manager.clone()
    }

    /// Returns the shared [`ChaosRng`] handle.
    #[must_use]
    pub fn chaos_rng(&self) -> ChaosRng {
        self.rng.clone()
    }

    /// Builds a deterministic per-endpoint scope identifier for [`StateManager`] isolation.
    #[must_use]
    pub fn endpoint_state_scope(endpoint: &Endpoint) -> String {
        format!("{}:{}:{}", endpoint.method, endpoint.path, endpoint.name)
    }

    /// Executes the response for a matched endpoint.
    ///
    /// # Errors
    ///
    /// Returns an error if no response can be selected or if delay parsing fails.
    pub async fn execute(
        &self,
        endpoint: &Endpoint,
        context: &ExecutionContext,
    ) -> anyhow::Result<RuleResponse> {
        self.execute_with_parsed_body(endpoint, context, None).await
    }

    /// Executes the response for a matched endpoint, reusing an already-parsed JSON `body` when available.
    ///
    /// # Errors
    ///
    /// Returns an error if no response can be selected or if delay parsing fails.
    pub async fn execute_with_parsed_body(
        &self,
        endpoint: &Endpoint,
        context: &ExecutionContext,
        pre_parsed_body: Option<&serde_json::Value>,
    ) -> anyhow::Result<RuleResponse> {
        self.execute_with_parsed_body_inner(None, endpoint, context, pre_parsed_body, None)
            .await
    }

    /// Executes the response for a matched endpoint using an explicit correlation `request_id`
    /// resolved by the caller, ignoring any `X-Request-ID` header inside `context.headers`.
    ///
    /// # Errors
    ///
    /// Returns an error if no response can be selected or if delay parsing fails.
    pub async fn execute_with_parsed_body_with_request_id(
        &self,
        endpoint: &Endpoint,
        context: &ExecutionContext,
        pre_parsed_body: Option<&serde_json::Value>,
        request_id: &str,
    ) -> anyhow::Result<RuleResponse> {
        self.execute_with_parsed_body_inner(
            None,
            endpoint,
            context,
            pre_parsed_body,
            Some(request_id),
        )
        .await
    }

    /// Executes the response for a matched endpoint identified by its original index `endpoint_idx`.
    ///
    /// # Errors
    ///
    /// Returns an error if no response can be selected or if delay parsing fails.
    pub(crate) async fn execute_with_parsed_body_at(
        &self,
        endpoint_idx: usize,
        endpoint: &Endpoint,
        context: &ExecutionContext,
        pre_parsed_body: Option<&serde_json::Value>,
    ) -> anyhow::Result<RuleResponse> {
        self.execute_with_parsed_body_inner(
            Some(endpoint_idx),
            endpoint,
            context,
            pre_parsed_body,
            None,
        )
        .await
    }

    /// Executes the response for a matched endpoint identified by `endpoint_idx` using an explicit
    /// correlation `request_id` resolved by the caller.
    ///
    /// # Errors
    ///
    /// Returns an error if no response can be selected or if delay parsing fails.
    pub(crate) async fn execute_with_parsed_body_at_with_request_id(
        &self,
        endpoint_idx: usize,
        endpoint: &Endpoint,
        context: &ExecutionContext,
        pre_parsed_body: Option<&serde_json::Value>,
        request_id: &str,
    ) -> anyhow::Result<RuleResponse> {
        self.execute_with_parsed_body_inner(
            Some(endpoint_idx),
            endpoint,
            context,
            pre_parsed_body,
            Some(request_id),
        )
        .await
    }

    async fn execute_with_parsed_body_inner(
        &self,
        endpoint_idx: Option<usize>,
        endpoint: &Endpoint,
        context: &ExecutionContext,
        pre_parsed_body: Option<&serde_json::Value>,
        explicit_request_id: Option<&str>,
    ) -> anyhow::Result<RuleResponse> {
        debug!(
            endpoint = %endpoint.name,
            method = %context.method,
            path = %context.path,
            "Executing endpoint"
        );

        let request_count = if endpoint.stateful {
            let key_spec = endpoint.state_key.as_deref().unwrap_or("client_ip");
            let raw_key = if key_spec == "client_ip" {
                context.client_ip.clone()
            } else if key_spec.starts_with("recorded:") {
                key_spec.to_string()
            } else {
                let key_lower = key_spec.to_lowercase();
                context
                    .headers
                    .get(&key_lower)
                    .map_or_else(|| context.client_ip.clone(), Clone::clone)
            };

            if raw_key.is_empty() {
                0
            } else {
                let scope = Self::endpoint_state_scope(endpoint);
                let session = crate::rules::extract_session_id(&context.headers);
                self.state_manager.increment_session_scoped_count(
                    session.as_deref(),
                    &scope,
                    &raw_key,
                )
            }
        } else {
            0
        };

        // Lazily parse raw JSON body once only if any conditional response reads `body.*`
        let owned_parsed_body = if pre_parsed_body.is_none() && context.body.is_some() {
            let needs_body = endpoint.responses.iter().enumerate().any(|(idx, r)| {
                r.condition.as_ref().is_some_and(|cond_str| {
                    endpoint_idx
                        .and_then(|ep_idx| self.compiled_conditions.get(&(ep_idx, idx)))
                        .map_or_else(|| cond_str.contains("body"), CompiledCondition::uses_body)
                })
            });
            if needs_body {
                context
                    .body
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            } else {
                None
            }
        } else {
            None
        };
        let body_json = pre_parsed_body.or(owned_parsed_body.as_ref());

        // Tier 1: matching conditional responses
        let conditional_matches: Vec<(usize, &Response)> = endpoint
            .responses
            .iter()
            .enumerate()
            .filter(|(_, r)| r.condition.is_some())
            .filter(|(idx, r)| {
                self.evaluate_endpoint_condition(
                    endpoint_idx,
                    *idx,
                    r,
                    context,
                    request_count,
                    body_json,
                )
            })
            .collect();

        let (selected_idx, selected_response) = if !conditional_matches.is_empty() {
            self.select_weighted_or_first_indexed(&conditional_matches)?
        } else {
            // Tier 2: unconditional non-default responses (handles probabilistic fault injection)
            let unconditional: Vec<(usize, &Response)> = endpoint
                .responses
                .iter()
                .enumerate()
                .filter(|(_, r)| r.condition.is_none() && !r.default)
                .collect();

            if !unconditional.is_empty() {
                let all_probabilistic = unconditional.iter().all(|(_, r)| r.probability.is_some());
                let explicit_sum: f64 = unconditional
                    .iter()
                    .filter_map(|(_, r)| r.probability)
                    .sum();
                let default_fallback = endpoint
                    .responses
                    .iter()
                    .enumerate()
                    .find(|(_, r)| r.default && r.condition.is_none());

                if all_probabilistic && explicit_sum < 1.0 {
                    if let Some(fallback) = default_fallback {
                        let roll = self.rng.random_f64_range(0.0, 1.0);
                        if roll < explicit_sum {
                            self.select_weighted_or_first_indexed(&unconditional)?
                        } else {
                            fallback
                        }
                    } else {
                        self.select_weighted_or_first_indexed(&unconditional)?
                    }
                } else {
                    self.select_weighted_or_first_indexed(&unconditional)?
                }
            } else {
                // Tier 3: explicit default fallback response
                endpoint
                    .responses
                    .iter()
                    .enumerate()
                    .find(|(_, r)| r.default)
                    .context("No matching response and no default response found")?
            }
        };

        let delay = if let Some(delay_config) = &selected_response.delay {
            let (min, max) = delay_config.parse_range()?;
            if min == max {
                u64::try_from(min.as_millis()).unwrap_or(u64::MAX)
            } else {
                u64::try_from(
                    self.rng
                        .random_u128_inclusive(min.as_millis(), max.as_millis()),
                )
                .unwrap_or(u64::MAX)
            }
        } else {
            0
        };

        if delay > 0 {
            debug!(delay_ms = delay, "Adding delay to response");
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }

        let request_id = if let Some(explicit) = explicit_request_id {
            explicit.to_string()
        } else {
            resolve_context_request_id(&context.headers)
        };

        let has_dynamic_body = selected_response
            .body
            .as_deref()
            .is_some_and(crate::rules::template::is_dynamic_template);
        let has_dynamic_header = selected_response
            .headers
            .values()
            .any(|v| crate::rules::template::is_dynamic_template(v));
        let uses_templated_file =
            selected_response.body_file.is_some() && selected_response.template;
        let has_dynamic_sse = selected_response.sse.as_ref().is_some_and(|evs| {
            evs.iter().any(|ev| {
                crate::rules::template::is_dynamic_template(&ev.data)
                    || ev
                        .event
                        .as_deref()
                        .is_some_and(crate::rules::template::is_dynamic_template)
                    || ev
                        .id
                        .as_deref()
                        .is_some_and(crate::rules::template::is_dynamic_template)
            })
        });

        let has_dynamic_callback = selected_response.callbacks.iter().any(|cb| {
            crate::rules::template::is_dynamic_template(&cb.url)
                || cb
                    .body
                    .as_deref()
                    .is_some_and(crate::rules::template::is_dynamic_template)
                || (cb.body_file.is_some() && cb.template)
                || cb
                    .headers
                    .values()
                    .any(|v| crate::rules::template::is_dynamic_template(v))
        });

        let tmpl_ctx = if has_dynamic_body
            || has_dynamic_header
            || uses_templated_file
            || has_dynamic_sse
            || has_dynamic_callback
        {
            Some(RequestTemplateContext::into_value(
                context,
                request_count,
                request_id.clone(),
                body_json,
            ))
        } else {
            None
        };

        let (body, raw_body) = if let Some(ref body_file) = selected_response.body_file {
            let file_bytes = match endpoint_idx
                .and_then(|ep_idx| self.preloaded_files.get(&(ep_idx, selected_idx)))
            {
                Some(b) => b.clone(),
                None => Bytes::from(
                    std::fs::read(body_file)
                        .with_context(|| format!("Failed to read body_file '{body_file}'"))?,
                ),
            };
            if selected_response.template {
                let text = std::str::from_utf8(&file_bytes).with_context(|| {
                    format!(
                        "Response body_file '{body_file}' with template: true must be valid UTF-8"
                    )
                })?;
                let ctx_val = tmpl_ctx
                    .as_ref()
                    .context("Template context missing for templated body_file")?;
                let rendered = if let Some(ep_idx) = endpoint_idx {
                    self.template_engine
                        .render_body_at(ep_idx, selected_idx, text, ctx_val)?
                } else {
                    self.template_engine
                        .render_body(&endpoint.name, selected_idx, text, ctx_val)?
                };
                (Some(rendered), None)
            } else {
                (None, Some(file_bytes))
            }
        } else if let Some(ref raw_tpl) = selected_response.body {
            if let Some(ref ctx_val) = tmpl_ctx {
                let rendered = if let Some(ep_idx) = endpoint_idx {
                    self.template_engine
                        .render_body_at(ep_idx, selected_idx, raw_tpl, ctx_val)?
                } else {
                    self.template_engine.render_body(
                        &endpoint.name,
                        selected_idx,
                        raw_tpl,
                        ctx_val,
                    )?
                };
                (Some(rendered), None)
            } else {
                (Some(raw_tpl.clone()), None)
            }
        } else {
            (None, None)
        };

        let mut headers = if let Some(ref ctx_val) = tmpl_ctx {
            let mut rendered_headers = HashMap::with_capacity(selected_response.headers.len() + 2);
            for (k, v) in &selected_response.headers {
                let rendered = if let Some(ep_idx) = endpoint_idx {
                    self.template_engine
                        .render_header_at(ep_idx, selected_idx, k, v, ctx_val)?
                } else {
                    self.template_engine.render_header(
                        &endpoint.name,
                        selected_idx,
                        k,
                        v,
                        ctx_val,
                    )?
                };
                rendered_headers.insert(k.clone(), rendered);
            }
            rendered_headers
        } else {
            selected_response.headers.clone()
        };

        if !headers
            .keys()
            .any(|k| k.eq_ignore_ascii_case("x-request-id"))
        {
            headers.insert("X-Request-ID".to_string(), request_id);
        }

        if endpoint.stateful {
            headers.insert("X-Request-Count".to_string(), request_count.to_string());
        }

        let sse_events = if let Some(ref raw_events) = selected_response.sse {
            Some(self.prepare_sse_events(
                endpoint_idx,
                &endpoint.name,
                selected_idx,
                raw_events,
                tmpl_ctx.as_ref(),
            )?)
        } else {
            None
        };

        let callbacks = self.prepare_callbacks(
            endpoint_idx,
            &endpoint.name,
            selected_idx,
            &selected_response.callbacks,
            tmpl_ctx.as_ref(),
        )?;

        Ok(RuleResponse {
            status: selected_response.status,
            body,
            raw_body,
            headers,
            matched_route: endpoint.path.clone(),
            matched_endpoint: Some(endpoint.name.clone()),
            fault: selected_response.fault.clone(),
            sse_events,
            callbacks,
        })
    }

    fn prepare_callbacks(
        &self,
        endpoint_idx: Option<usize>,
        endpoint_name: &str,
        response_idx: usize,
        raw_callbacks: &[crate::config::types::CallbackConfig],
        tmpl_ctx: Option<&minijinja::Value>,
    ) -> anyhow::Result<Vec<PreparedCallback>> {
        let mut prepared = Vec::with_capacity(raw_callbacks.len());
        for (cb_idx, cb) in raw_callbacks.iter().enumerate() {
            let url = if let Some(ctx) = tmpl_ctx {
                if let Some(ep_idx) = endpoint_idx {
                    self.template_engine.render_callback_field_at(
                        ep_idx,
                        response_idx,
                        cb_idx,
                        "url",
                        &cb.url,
                        ctx,
                    )?
                } else {
                    self.template_engine.render_callback_field(
                        endpoint_name,
                        response_idx,
                        cb_idx,
                        "url",
                        &cb.url,
                        ctx,
                    )?
                }
            } else {
                cb.url.clone()
            };

            let mut headers = HashMap::with_capacity(cb.headers.len());
            for (k, v) in &cb.headers {
                let rendered = if let Some(ctx) = tmpl_ctx {
                    let field = format!("hdr:{k}");
                    if let Some(ep_idx) = endpoint_idx {
                        self.template_engine.render_callback_field_at(
                            ep_idx,
                            response_idx,
                            cb_idx,
                            &field,
                            v,
                            ctx,
                        )?
                    } else {
                        self.template_engine.render_callback_field(
                            endpoint_name,
                            response_idx,
                            cb_idx,
                            &field,
                            v,
                            ctx,
                        )?
                    }
                } else {
                    v.clone()
                };
                headers.insert(k.clone(), rendered);
            }

            let body = if let Some(ref cb_file) = cb.body_file {
                let raw_bytes = match endpoint_idx.and_then(|ep_idx| {
                    self.preloaded_callback_files
                        .get(&(ep_idx, response_idx, cb_idx))
                }) {
                    Some(b) => b.clone(),
                    None => Bytes::from(std::fs::read(cb_file).with_context(|| {
                        format!("Failed to read callback body_file '{cb_file}'")
                    })?),
                };
                if cb.template {
                    let text = std::str::from_utf8(&raw_bytes).with_context(|| {
                        format!(
                            "Callback body_file '{cb_file}' with template: true must be valid UTF-8"
                        )
                    })?;
                    if let Some(ctx) = tmpl_ctx {
                        let rendered = if let Some(ep_idx) = endpoint_idx {
                            self.template_engine.render_callback_field_at(
                                ep_idx,
                                response_idx,
                                cb_idx,
                                "body_file",
                                text,
                                ctx,
                            )?
                        } else {
                            self.template_engine.render_callback_field(
                                endpoint_name,
                                response_idx,
                                cb_idx,
                                "body_file",
                                text,
                                ctx,
                            )?
                        };
                        Bytes::from(rendered)
                    } else {
                        raw_bytes
                    }
                } else {
                    raw_bytes
                }
            } else if let Some(ref raw_body) = cb.body {
                if let Some(ctx) = tmpl_ctx {
                    let rendered = if let Some(ep_idx) = endpoint_idx {
                        self.template_engine.render_callback_field_at(
                            ep_idx,
                            response_idx,
                            cb_idx,
                            "body",
                            raw_body,
                            ctx,
                        )?
                    } else {
                        self.template_engine.render_callback_field(
                            endpoint_name,
                            response_idx,
                            cb_idx,
                            "body",
                            raw_body,
                            ctx,
                        )?
                    };
                    Bytes::from(rendered)
                } else {
                    Bytes::from(raw_body.clone())
                }
            } else {
                Bytes::new()
            };

            let delay = if let Some(ref d) = cb.delay {
                let (min, max) = d.parse_range()?;
                if min == max {
                    Some(min)
                } else {
                    let sampled = u64::try_from(
                        self.rng
                            .random_u128_inclusive(min.as_millis(), max.as_millis()),
                    )
                    .unwrap_or(u64::MAX);
                    Some(Duration::from_millis(sampled))
                }
            } else {
                None
            };

            let timeout = cb.parse_timeout()?;
            prepared.push(PreparedCallback {
                url,
                method: cb.method.trim().to_ascii_uppercase(),
                headers,
                body,
                delay,
                timeout,
            });
        }
        Ok(prepared)
    }

    fn prepare_sse_events(
        &self,
        endpoint_idx: Option<usize>,
        endpoint_name: &str,
        response_idx: usize,
        raw_events: &[crate::config::types::SseEvent],
        tmpl_ctx: Option<&minijinja::Value>,
    ) -> anyhow::Result<Vec<PreparedSseEvent>> {
        let mut prepared = Vec::with_capacity(raw_events.len());
        for (ev_idx, ev) in raw_events.iter().enumerate() {
            let render_opt = |field: &str,
                              opt: Option<&String>|
             -> anyhow::Result<Option<String>> {
                match (opt, tmpl_ctx) {
                    (Some(src), Some(ctx)) => {
                        if let Some(ep_idx) = endpoint_idx {
                            self.template_engine
                                .render_sse_field_at(ep_idx, response_idx, ev_idx, field, src, ctx)
                                .map(Some)
                        } else {
                            self.template_engine
                                .render_sse_field(
                                    endpoint_name,
                                    response_idx,
                                    ev_idx,
                                    field,
                                    src,
                                    ctx,
                                )
                                .map(Some)
                        }
                    }
                    (Some(src), None) => Ok(Some(src.clone())),
                    (None, _) => Ok(None),
                }
            };

            let ev_name = render_opt("event", ev.event.as_ref())?;
            let ev_id = render_opt("id", ev.id.as_ref())?;
            let ev_data = if let Some(ctx) = tmpl_ctx {
                if let Some(ep_idx) = endpoint_idx {
                    self.template_engine.render_sse_field_at(
                        ep_idx,
                        response_idx,
                        ev_idx,
                        "data",
                        &ev.data,
                        ctx,
                    )?
                } else {
                    self.template_engine.render_sse_field(
                        endpoint_name,
                        response_idx,
                        ev_idx,
                        "data",
                        &ev.data,
                        ctx,
                    )?
                }
            } else {
                ev.data.clone()
            };

            let delay = if let Some(ref d) = ev.delay {
                let (min, max) = d.parse_range()?;
                if min == max {
                    Some(min)
                } else {
                    let sampled = u64::try_from(
                        self.rng
                            .random_u128_inclusive(min.as_millis(), max.as_millis()),
                    )
                    .unwrap_or(u64::MAX);
                    Some(Duration::from_millis(sampled))
                }
            } else {
                None
            };

            let frame = crate::rules::format_sse_frame(
                ev_name.as_deref(),
                ev_id.as_deref(),
                ev.retry,
                &ev_data,
            );
            prepared.push(PreparedSseEvent {
                frame: Bytes::from(frame),
                delay,
            });
        }
        Ok(prepared)
    }

    fn evaluate_endpoint_condition(
        &self,
        endpoint_idx: Option<usize>,
        response_idx: usize,
        response: &Response,
        context: &ExecutionContext,
        request_count: u64,
        parsed_body: Option<&serde_json::Value>,
    ) -> bool {
        if let Some(compiled) =
            endpoint_idx.and_then(|ep_idx| self.compiled_conditions.get(&(ep_idx, response_idx)))
        {
            return compiled.evaluate(context, request_count, parsed_body);
        }
        response.condition.as_ref().is_none_or(|condition| {
            Self::evaluate_expression_with_body(condition, context, request_count, parsed_body)
        })
    }

    #[cfg(test)]
    fn evaluate_condition(
        response: &Response,
        context: &ExecutionContext,
        request_count: u64,
    ) -> bool {
        response
            .condition
            .as_ref()
            .is_none_or(|condition| Self::evaluate_expression(condition, context, request_count))
    }

    fn evaluate_expression_with_body(
        expression: &str,
        context: &ExecutionContext,
        request_count: u64,
        parsed_body: Option<&serde_json::Value>,
    ) -> bool {
        CompiledCondition::compile(expression)
            .is_ok_and(|compiled| compiled.evaluate(context, request_count, parsed_body))
    }

    #[cfg(test)]
    fn evaluate_expression(
        expression: &str,
        context: &ExecutionContext,
        request_count: u64,
    ) -> bool {
        let parsed_body = context
            .body
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
        Self::evaluate_expression_with_body(
            expression,
            context,
            request_count,
            parsed_body.as_ref(),
        )
    }

    fn select_weighted_or_first_indexed<'a>(
        &self,
        responses: &[(usize, &'a Response)],
    ) -> anyhow::Result<(usize, &'a Response)> {
        if responses.len() == 1 {
            return Ok(responses[0]);
        }

        let prob_count = responses
            .iter()
            .filter(|(_, r)| r.probability.is_some())
            .count();
        if prob_count == 0 {
            return Ok(responses[0]);
        }

        if prob_count == responses.len() {
            let total_probability: f64 = responses
                .iter()
                .map(|(_, r)| r.probability.unwrap_or(0.0))
                .sum();
            if total_probability == 0.0 {
                anyhow::bail!("No responses with probability specified");
            }
            let random_value = self.rng.random_f64_range(0.0, total_probability);
            let mut cumulative = 0.0;
            for &(idx, response) in responses {
                cumulative += response.probability.unwrap_or(0.0);
                if random_value < cumulative {
                    return Ok((idx, response));
                }
            }
            return Ok(*responses.last().unwrap());
        }

        // Mixed probabilistic + base responses (e.g. primary 200 with no probability + 500 with probability 0.05)
        let explicit_sum: f64 = responses.iter().filter_map(|(_, r)| r.probability).sum();
        let none_count = responses.len() - prob_count;
        #[allow(clippy::cast_precision_loss)]
        let remaining_each = (1.0 - explicit_sum).max(0.0) / (none_count as f64);
        let total_weight = explicit_sum + remaining_each * (none_count as f64);

        if total_weight <= 0.0 {
            return Ok(responses[0]);
        }

        let random_value = self.rng.random_f64_range(0.0, total_weight);
        let mut cumulative = 0.0;
        for &(idx, response) in responses {
            let weight = response.probability.unwrap_or(remaining_each);
            cumulative += weight;
            if random_value < cumulative {
                return Ok((idx, response));
            }
        }

        Ok(*responses.last().unwrap())
    }

    #[cfg(test)]
    fn select_by_probability<'a>(responses: &[&'a Response]) -> anyhow::Result<&'a Response> {
        let total_probability: f64 = responses.iter().map(|r| r.probability.unwrap_or(0.0)).sum();

        if total_probability == 0.0 {
            anyhow::bail!("No responses with probability specified");
        }

        let random_value = ChaosRng::unseeded().random_f64_range(0.0, total_probability);

        let mut cumulative = 0.0;
        for response in responses {
            let probability = response.probability.unwrap_or(0.0);
            cumulative += probability;
            if random_value < cumulative {
                return Ok(response);
            }
        }

        Ok(responses.last().unwrap())
    }

    #[cfg(test)]
    fn render_template(template: &str, context: &ExecutionContext, request_count: u64) -> String {
        let engine = TemplateEngine::empty();
        let request_id = resolve_context_request_id(&context.headers);
        let ctx_val = RequestTemplateContext::into_value(context, request_count, request_id, None);
        engine
            .render_str(template, &ctx_val)
            .unwrap_or_else(|_| template.to_string())
    }
}

fn resolve_context_request_id(headers: &HashMap<String, String>) -> String {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-request-id"))
        .map(|(_, v)| v.trim())
        .filter(|s| crate::rules::is_valid_request_id(s))
        .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::types::{Delay, Endpoint, Response};
    use std::collections::HashMap;

    fn create_test_context() -> ExecutionContext {
        ExecutionContext {
            method: "GET".to_string(),
            path: "/test".to_string(),
            query: "".to_string(),
            headers: HashMap::new(),
            body: None,
            client_ip: "127.0.0.1".to_string(),
            path_params: HashMap::new(),
        }
    }

    fn create_test_endpoint() -> Endpoint {
        Endpoint {
            name: "Test".to_string(),
            method: "GET".to_string(),
            path: "/test".to_string(),
            stateful: false,
            state_key: None,
            responses: vec![Response {
                status: 200,
                delay: None,
                body: Some("OK".to_string()),
                headers: HashMap::new(),
                condition: None,
                probability: None,
                default: false,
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

    #[tokio::test]
    async fn test_execute_basic_response() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager);
        let endpoint = create_test_endpoint();
        let context = create_test_context();

        let result = executor.execute(&endpoint, &context).await.unwrap();
        assert_eq!(result.status, 200);
        assert_eq!(result.body, Some("OK".to_string()));
    }

    #[tokio::test]
    async fn test_execute_with_delay() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager);

        let mut endpoint = create_test_endpoint();
        endpoint.responses[0].delay = Some(Delay::Fixed("100ms".to_string()));

        let context = create_test_context();

        let start = std::time::Instant::now();
        let result = executor.execute(&endpoint, &context).await.unwrap();
        let elapsed = start.elapsed();

        assert_eq!(result.status, 200);
        assert!(elapsed >= Duration::from_millis(100));
    }

    #[tokio::test]
    async fn test_execute_stateful() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager.clone());

        let mut endpoint = create_test_endpoint();
        endpoint.stateful = true;

        let context = create_test_context();

        let result1 = executor.execute(&endpoint, &context).await.unwrap();
        let result2 = executor.execute(&endpoint, &context).await.unwrap();

        assert_eq!(
            result1.headers.get("X-Request-Count"),
            Some(&"1".to_string())
        );
        assert_eq!(
            result2.headers.get("X-Request-Count"),
            Some(&"2".to_string())
        );
        assert_eq!(
            state_manager.get_scoped_count(
                &ResponseExecutor::endpoint_state_scope(&endpoint),
                "127.0.0.1"
            ),
            2
        );
        assert_eq!(state_manager.get_count("127.0.0.1"), 0);
    }

    #[test]
    fn test_evaluate_condition() {
        let response = Response {
            status: 200,
            delay: None,
            body: None,
            headers: HashMap::new(),
            condition: Some("request_count > 2".to_string()),
            probability: None,
            default: false,
            ..Response::default()
        };

        let context = create_test_context();

        assert!(!ResponseExecutor::evaluate_condition(
            &response, &context, 1
        ));
        assert!(ResponseExecutor::evaluate_condition(&response, &context, 3));
    }

    #[test]
    fn test_render_template() {
        let mut context = create_test_context();
        context
            .path_params
            .insert("id".to_string(), "123".to_string());
        context.query = "name=John&age=30".to_string();

        let template = "User {{id}} ({{query.name}}) from {{client_ip}}";
        let result = ResponseExecutor::render_template(template, &context, 1);

        assert!(result.contains("123"));
        assert!(result.contains("John"));
        assert!(result.contains("127.0.0.1"));
    }

    #[test]
    fn test_render_template_empty_query() {
        let mut context = create_test_context();
        context.query = String::new();

        let template = "User {{query.name}}";
        let result = ResponseExecutor::render_template(template, &context, 1);

        assert_eq!(result, "User ");
    }

    #[tokio::test]
    async fn test_execute_stateful_custom_key() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager.clone());

        let mut endpoint = create_test_endpoint();
        endpoint.stateful = true;
        endpoint.state_key = Some("X-User-ID".to_string());

        let mut context = create_test_context();
        context
            .headers
            .insert("x-user-id".to_string(), "user1".to_string());

        let result = executor.execute(&endpoint, &context).await.unwrap();
        assert_eq!(
            result.headers.get("X-Request-Count"),
            Some(&"1".to_string())
        );
        let scope = ResponseExecutor::endpoint_state_scope(&endpoint);
        assert_eq!(state_manager.get_scoped_count(&scope, "user1"), 1);

        // Test missing custom key falls back to client_ip
        context.headers.remove("x-user-id");
        let _result = executor.execute(&endpoint, &context).await.unwrap();
        assert_eq!(state_manager.get_scoped_count(&scope, "127.0.0.1"), 1);
    }

    #[tokio::test]
    async fn test_execute_stateful_isolated_across_endpoints_and_recorded_keys() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager);

        let ep_retry = Endpoint {
            name: "Retry".to_string(),
            method: "GET".to_string(),
            path: "/retry".to_string(),
            stateful: true,
            state_key: Some("client_ip".to_string()),
            responses: vec![Response {
                status: 200,
                body: Some("retry={{request_count}}".to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        };
        let ep_ratelimit = Endpoint {
            name: "RateLimit".to_string(),
            method: "GET".to_string(),
            path: "/rate-limited".to_string(),
            stateful: true,
            state_key: Some("client_ip".to_string()),
            responses: vec![Response {
                status: 200,
                body: Some("limit={{request_count}}".to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        };

        let ctx = create_test_context();
        let r1 = executor.execute(&ep_retry, &ctx).await.unwrap();
        let r2 = executor.execute(&ep_retry, &ctx).await.unwrap();
        let r3 = executor.execute(&ep_ratelimit, &ctx).await.unwrap();
        assert_eq!(r1.headers.get("X-Request-Count"), Some(&"1".to_string()));
        assert_eq!(r2.headers.get("X-Request-Count"), Some(&"2".to_string()));
        assert_eq!(
            r3.headers.get("X-Request-Count"),
            Some(&"1".to_string()),
            "Different stateful endpoints sharing client_ip must not collide"
        );

        // Literal recorded:* keys must not look up HTTP headers or fall back to client_ip
        let ep_rec_0 = Endpoint {
            name: "Rec0".to_string(),
            method: "GET".to_string(),
            path: "/rec-0".to_string(),
            stateful: true,
            state_key: Some("recorded:0".to_string()),
            responses: vec![Response {
                status: 200,
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        };
        let ep_rec_1 = Endpoint {
            name: "Rec1".to_string(),
            method: "GET".to_string(),
            path: "/rec-1".to_string(),
            stateful: true,
            state_key: Some("recorded:1".to_string()),
            responses: vec![Response {
                status: 200,
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        };

        let mut ctx_ip_a = create_test_context();
        ctx_ip_a.client_ip = "10.0.0.1".to_string();
        let mut ctx_ip_b = create_test_context();
        ctx_ip_b.client_ip = "10.0.0.2".to_string();

        let rec0_hit1 = executor.execute(&ep_rec_0, &ctx_ip_a).await.unwrap();
        let rec1_hit1 = executor.execute(&ep_rec_1, &ctx_ip_a).await.unwrap();
        let rec0_hit2 = executor.execute(&ep_rec_0, &ctx_ip_b).await.unwrap();
        assert_eq!(
            rec0_hit1.headers.get("X-Request-Count"),
            Some(&"1".to_string())
        );
        assert_eq!(
            rec1_hit1.headers.get("X-Request-Count"),
            Some(&"1".to_string()),
            "recorded:0 and recorded:1 must not collide"
        );
        assert_eq!(
            rec0_hit2.headers.get("X-Request-Count"),
            Some(&"2".to_string()),
            "Literal recorded:* key must count sequentially regardless of client_ip"
        );
    }

    #[test]
    fn test_evaluate_expression_operators() {
        let context = create_test_context();

        assert!(ResponseExecutor::evaluate_expression(
            "request_count < 5",
            &context,
            3
        ));
        assert!(ResponseExecutor::evaluate_expression(
            "request_count >= 3",
            &context,
            3
        ));
        assert!(ResponseExecutor::evaluate_expression(
            "request_count <= 3",
            &context,
            3
        ));
        assert!(ResponseExecutor::evaluate_expression(
            "request_count == 3",
            &context,
            3
        ));
        assert!(ResponseExecutor::evaluate_expression(
            "request_count = 3",
            &context,
            3
        ));
        assert!(ResponseExecutor::evaluate_expression(
            "request_count != 4",
            &context,
            3
        ));

        // Invalid syntax or undeclared variable evaluates to false
        assert!(!ResponseExecutor::evaluate_expression(
            "request_count ?? 3",
            &context,
            3
        ));
        assert!(!ResponseExecutor::evaluate_expression(
            "invalid", &context, 3
        ));
    }

    #[test]
    fn test_select_by_probability_no_probability() {
        let response = Response {
            status: 200,
            delay: None,
            body: None,
            headers: HashMap::new(),
            condition: None,
            probability: None,
            default: false,
            ..Response::default()
        };

        let result = ResponseExecutor::select_by_probability(&[&response]);
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_execute_range_delay() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager);

        let mut endpoint = create_test_endpoint();
        endpoint.responses[0].delay = Some(Delay::Range("10ms-50ms".to_string()));

        let context = create_test_context();
        let result = executor.execute(&endpoint, &context).await.unwrap();
        assert_eq!(result.status, 200);
    }

    #[tokio::test]
    async fn test_execute_body_file_static_templated_and_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let bin_path = dir.path().join("bin.dat");
        let tpl_path = dir.path().join("tpl.txt");
        let raw_bytes = vec![0x00_u8, 0xFF, 0x10, 0x20];
        std::fs::write(&bin_path, &raw_bytes).unwrap();
        std::fs::write(&tpl_path, "hello {{id}}").unwrap();

        let endpoints = vec![
            Endpoint {
                name: "Bin".to_string(),
                method: "GET".to_string(),
                path: "/bin".to_string(),
                responses: vec![Response {
                    status: 200,
                    body_file: Some(bin_path.to_string_lossy().into_owned()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
            Endpoint {
                name: "Tpl".to_string(),
                method: "GET".to_string(),
                path: "/tpl/:id".to_string(),
                responses: vec![Response {
                    status: 200,
                    template: true,
                    body_file: Some(tpl_path.to_string_lossy().into_owned()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
        ];

        // Preloaded via ResponseExecutor::try_new
        let executor =
            ResponseExecutor::try_new(&endpoints, Arc::new(StateManager::new())).unwrap();
        let mut ctx = create_test_context();
        ctx.path_params
            .insert("id".to_string(), "world".to_string());

        let bin_resp = executor.execute(&endpoints[0], &ctx).await.unwrap();
        assert!(bin_resp.body.is_none());
        assert_eq!(bin_resp.raw_body, Some(Bytes::from(raw_bytes.clone())));

        let tpl_resp = executor.execute(&endpoints[1], &ctx).await.unwrap();
        assert_eq!(tpl_resp.body.as_deref(), Some("hello world"));
        assert!(tpl_resp.raw_body.is_none());

        // Fallback when ResponseExecutor::new was used directly without preloading
        let fallback_exec = ResponseExecutor::new(Arc::new(StateManager::new()));
        let fb_bin = fallback_exec.execute(&endpoints[0], &ctx).await.unwrap();
        assert_eq!(fb_bin.raw_body, Some(Bytes::from(raw_bytes)));
        let fb_tpl = fallback_exec.execute(&endpoints[1], &ctx).await.unwrap();
        assert_eq!(fb_tpl.body.as_deref(), Some("hello world"));
    }

    #[test]
    fn test_format_sse_frame_cases() {
        assert_eq!(
            crate::rules::format_sse_frame(
                Some("open\r\ninject"),
                Some("id-1\n"),
                Some(1500),
                "line1\r\nline2"
            ),
            "event: openinject\nid: id-1\nretry: 1500\ndata: line1\ndata: line2\n\n"
        );
        assert_eq!(
            crate::rules::format_sse_frame(None, None, None, ""),
            "data: \n\n"
        );
    }

    #[tokio::test]
    async fn test_execute_templated_sse_and_fault_passthrough() {
        use crate::config::types::{FaultConfig, SseEvent};

        let endpoints = vec![
            Endpoint {
                name: "SseTemplated".to_string(),
                method: "POST".to_string(),
                path: "/events/:topic".to_string(),
                responses: vec![Response {
                    status: 200,
                    sse: Some(vec![
                        SseEvent {
                            event: Some("msg-{{topic}}".to_string()),
                            id: Some("{{request_count}}".to_string()),
                            retry: Some(1000),
                            data: "user={{body.user}}".to_string(),
                            delay: Some(crate::config::types::Delay::Fixed("15ms".to_string())),
                        },
                        SseEvent {
                            data: "static-end".to_string(),
                            ..SseEvent::default()
                        },
                    ]),
                    default: true,
                    ..Response::default()
                }],
                stateful: true,
                ..Endpoint::default()
            },
            Endpoint {
                name: "FaultPass".to_string(),
                method: "GET".to_string(),
                path: "/fault".to_string(),
                responses: vec![Response {
                    status: 200,
                    fault: Some(FaultConfig::TruncatedBody),
                    body: Some("abcdef".to_string()),
                    default: true,
                    ..Response::default()
                }],
                ..Endpoint::default()
            },
        ];

        let executor =
            ResponseExecutor::try_new(&endpoints, Arc::new(StateManager::new())).unwrap();
        let mut ctx = create_test_context();
        ctx.method = "POST".to_string();
        ctx.path = "/events/orders".to_string();
        ctx.path_params
            .insert("topic".to_string(), "orders".to_string());
        ctx.body = Some(r#"{"user":"alice"}"#.to_string());

        let sse_resp = executor.execute(&endpoints[0], &ctx).await.unwrap();
        let evs = sse_resp.sse_events.unwrap();
        assert_eq!(evs.len(), 2);
        assert_eq!(
            evs[0].frame.as_ref(),
            b"event: msg-orders\nid: 1\nretry: 1000\ndata: user=alice\n\n"
        );
        assert_eq!(evs[0].delay, Some(Duration::from_millis(15)));
        assert_eq!(evs[1].frame.as_ref(), b"data: static-end\n\n");
        assert!(evs[1].delay.is_none());

        let fault_resp = executor
            .execute(&endpoints[1], &create_test_context())
            .await
            .unwrap();
        assert_eq!(fault_resp.fault, Some(FaultConfig::TruncatedBody));
    }

    #[tokio::test]
    async fn test_execute_templated_callbacks_and_body_file() {
        use crate::config::types::{CallbackConfig, Delay};

        let dir = tempfile::tempdir().unwrap();
        let cb_tpl = dir.path().join("cb_tpl.json");
        std::fs::write(&cb_tpl, r#"{"event":"file.cb","id":"{{body.id}}"}"#).unwrap();

        let endpoints = vec![Endpoint {
            name: "AsyncOrder".to_string(),
            method: "POST".to_string(),
            path: "/orders".to_string(),
            responses: vec![Response {
                status: 202,
                body: Some(r#"{"accepted":true}"#.to_string()),
                default: true,
                callbacks: vec![
                    CallbackConfig {
                        url: "{{body.webhook_url}}".to_string(),
                        method: "post".to_string(),
                        headers: HashMap::from([(
                            "X-Idempotency".to_string(),
                            "{{uuid}}".to_string(),
                        )]),
                        body: Some(r#"{"order":"{{body.id}}"}"#.to_string()),
                        delay: Some(Delay::Fixed("25ms".to_string())),
                        timeout: "3s".to_string(),
                        ..CallbackConfig::default()
                    },
                    CallbackConfig {
                        url: "https://hooks.example.com/file".to_string(),
                        body_file: Some(cb_tpl.to_string_lossy().into_owned()),
                        template: true,
                        ..CallbackConfig::default()
                    },
                ],
                ..Response::default()
            }],
            ..Endpoint::default()
        }];

        let executor =
            ResponseExecutor::try_new(&endpoints, Arc::new(StateManager::new())).unwrap();
        let mut ctx = create_test_context();
        ctx.body = Some(r#"{"id":"ord-77","webhook_url":"http://127.0.0.1:9999/cb"}"#.to_string());

        let res = executor.execute(&endpoints[0], &ctx).await.unwrap();
        assert_eq!(res.callbacks.len(), 2);
        assert_eq!(res.callbacks[0].url, "http://127.0.0.1:9999/cb");
        assert_eq!(res.callbacks[0].method, "POST");
        assert_eq!(res.callbacks[0].body.as_ref(), br#"{"order":"ord-77"}"#);
        assert_eq!(res.callbacks[0].delay, Some(Duration::from_millis(25)));
        assert_eq!(res.callbacks[0].timeout, Duration::from_secs(3));
        assert!(uuid::Uuid::parse_str(&res.callbacks[0].headers["X-Idempotency"]).is_ok());

        assert_eq!(
            res.callbacks[1].body.as_ref(),
            br#"{"event":"file.cb","id":"ord-77"}"#
        );
    }

    #[tokio::test]
    async fn test_probability_with_default_fallback_statistical() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager);
        let endpoint = Endpoint {
            name: "ProbWithDefault".to_string(),
            method: "GET".to_string(),
            path: "/prob".to_string(),
            responses: vec![
                Response {
                    status: 500,
                    probability: Some(0.1),
                    body: Some("err".to_string()),
                    ..Response::default()
                },
                Response {
                    status: 200,
                    default: true,
                    body: Some("ok".to_string()),
                    ..Response::default()
                },
            ],
            ..Endpoint::default()
        };

        let ctx = create_test_context();
        let mut count_500 = 0_usize;
        let mut count_200 = 0_usize;
        for _ in 0..200 {
            let resp = executor.execute(&endpoint, &ctx).await.unwrap();
            match resp.status {
                500 => count_500 += 1,
                200 => count_200 += 1,
                other => panic!("Unexpected status {other}"),
            }
        }
        assert!(count_500 > 0, "Expected some 500 responses, got 0");
        assert!(
            count_200 > 120,
            "Expected mostly 200 default responses (~90%), got {count_200}/200 (500s: {count_500})"
        );
    }

    #[tokio::test]
    async fn test_probability_zero_with_default_always_falls_back() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager);
        let endpoint = Endpoint {
            name: "ProbZeroWithDefault".to_string(),
            method: "GET".to_string(),
            path: "/prob-zero".to_string(),
            responses: vec![
                Response {
                    status: 500,
                    probability: Some(0.0),
                    ..Response::default()
                },
                Response {
                    status: 200,
                    default: true,
                    ..Response::default()
                },
            ],
            ..Endpoint::default()
        };

        let ctx = create_test_context();
        for _ in 0..30 {
            let resp = executor.execute(&endpoint, &ctx).await.unwrap();
            assert_eq!(resp.status, 200);
        }
    }

    #[tokio::test]
    async fn test_multi_probability_with_default_fallback() {
        let state_manager = Arc::new(StateManager::new());
        let executor = ResponseExecutor::new(state_manager);
        let endpoint = Endpoint {
            name: "MultiProbWithDefault".to_string(),
            method: "GET".to_string(),
            path: "/multi-prob".to_string(),
            responses: vec![
                Response {
                    status: 500,
                    probability: Some(0.15),
                    ..Response::default()
                },
                Response {
                    status: 503,
                    probability: Some(0.15),
                    ..Response::default()
                },
                Response {
                    status: 200,
                    default: true,
                    ..Response::default()
                },
            ],
            ..Endpoint::default()
        };

        let ctx = create_test_context();
        let mut count_500 = 0_usize;
        let mut count_503 = 0_usize;
        let mut count_200 = 0_usize;
        for _ in 0..300 {
            let resp = executor.execute(&endpoint, &ctx).await.unwrap();
            match resp.status {
                500 => count_500 += 1,
                503 => count_503 += 1,
                200 => count_200 += 1,
                other => panic!("Unexpected status {other}"),
            }
        }
        assert!(count_500 > 0, "Expected some 500 responses");
        assert!(count_503 > 0, "Expected some 503 responses");
        assert!(
            count_200 > 150,
            "Expected ~70% default 200 responses, got {count_200}/300"
        );
    }

    #[tokio::test]
    async fn test_seeded_executor_reproduces_probabilistic_and_delay_sequences() {
        use crate::config::types::{CallbackConfig, Delay, SseEvent};

        let ep = Endpoint {
            name: "SeededChaos".to_string(),
            method: "GET".to_string(),
            path: "/chaos".to_string(),
            responses: vec![
                Response {
                    status: 503,
                    probability: Some(0.4),
                    sse: Some(vec![SseEvent {
                        data: "tick".to_string(),
                        delay: Some(Delay::Range("10ms-200ms".to_string())),
                        ..SseEvent::default()
                    }]),
                    callbacks: vec![CallbackConfig {
                        url: "http://127.0.0.1:9999/cb".to_string(),
                        delay: Some(Delay::Range("5ms-150ms".to_string())),
                        ..CallbackConfig::default()
                    }],
                    ..Response::default()
                },
                Response {
                    status: 200,
                    default: true,
                    sse: Some(vec![SseEvent {
                        data: "ok".to_string(),
                        delay: Some(Delay::Range("10ms-200ms".to_string())),
                        ..SseEvent::default()
                    }]),
                    callbacks: vec![CallbackConfig {
                        url: "http://127.0.0.1:9999/cb".to_string(),
                        delay: Some(Delay::Range("5ms-150ms".to_string())),
                        ..CallbackConfig::default()
                    }],
                    ..Response::default()
                },
            ],
            ..Endpoint::default()
        };

        let exec_a = ResponseExecutor::try_new_with_rng(
            std::slice::from_ref(&ep),
            Arc::new(StateManager::new()),
            ChaosRng::seeded(2026),
        )
        .unwrap();
        let exec_b = ResponseExecutor::try_new_with_rng(
            std::slice::from_ref(&ep),
            Arc::new(StateManager::new()),
            ChaosRng::seeded(2026),
        )
        .unwrap();

        let ctx = create_test_context();
        let mut seq_a = Vec::new();
        let mut seq_b = Vec::new();
        for _ in 0..12 {
            let ra = exec_a.execute(&ep, &ctx).await.unwrap();
            let rb = exec_b.execute(&ep, &ctx).await.unwrap();
            seq_a.push((
                ra.status,
                ra.sse_events.unwrap()[0].delay,
                ra.callbacks[0].delay,
            ));
            seq_b.push((
                rb.status,
                rb.sse_events.unwrap()[0].delay,
                rb.callbacks[0].delay,
            ));
        }
        assert_eq!(seq_a, seq_b);
    }

    #[tokio::test]
    async fn test_executor_isolates_stateful_counts_by_session_header() {
        let ep = Endpoint {
            name: "SessionRetry".to_string(),
            method: "GET".to_string(),
            path: "/retry".to_string(),
            stateful: true,
            responses: vec![Response {
                status: 200,
                body: Some("{{request_count}}".to_string()),
                default: true,
                ..Response::default()
            }],
            ..Endpoint::default()
        };

        let state = Arc::new(StateManager::new());
        let executor = ResponseExecutor::try_new(std::slice::from_ref(&ep), state).unwrap();

        let mut ctx_a = create_test_context();
        ctx_a
            .headers
            .insert("x-molock-session".to_string(), "alpha".to_string());
        let mut ctx_b = create_test_context();
        ctx_b
            .headers
            .insert("X-Molock-Session".to_string(), "beta".to_string());

        assert_eq!(
            executor.execute(&ep, &ctx_a).await.unwrap().body.as_deref(),
            Some("1")
        );
        assert_eq!(
            executor.execute(&ep, &ctx_a).await.unwrap().body.as_deref(),
            Some("2")
        );
        assert_eq!(
            executor.execute(&ep, &ctx_b).await.unwrap().body.as_deref(),
            Some("1")
        );
    }
}
