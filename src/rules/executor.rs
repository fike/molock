// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::{Endpoint, Response};
use crate::rules::condition::CompiledCondition;
use crate::rules::state::StateManager;
use crate::rules::{ExecutionContext, RuleResponse};
use anyhow::Context;
use rand::RngExt;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tracing::info;

#[derive(Clone)]
pub struct ResponseExecutor {
    state_manager: Arc<StateManager>,
    compiled_conditions: Arc<HashMap<(String, usize), CompiledCondition>>,
}

impl ResponseExecutor {
    /// Creates a new `ResponseExecutor` without pre-compiled conditions.
    #[must_use]
    pub fn new(state_manager: Arc<StateManager>) -> Self {
        Self {
            state_manager,
            compiled_conditions: Arc::new(HashMap::new()),
        }
    }

    /// Creates a new `ResponseExecutor`, pre-compiling all response `condition` expressions.
    ///
    /// # Errors
    ///
    /// Returns an error if any response `condition` expression fails syntax or regex compilation.
    pub fn try_new(
        endpoints: &[Endpoint],
        state_manager: Arc<StateManager>,
    ) -> anyhow::Result<Self> {
        let mut compiled_conditions = HashMap::new();
        for endpoint in endpoints {
            for (idx, response) in endpoint.responses.iter().enumerate() {
                if let Some(ref cond) = response.condition {
                    let compiled = CompiledCondition::compile(cond).with_context(|| {
                        format!(
                            "Failed to compile condition '{}' for endpoint '{}'",
                            cond, endpoint.name
                        )
                    })?;
                    compiled_conditions.insert((endpoint.name.clone(), idx), compiled);
                }
            }
        }

        Ok(Self {
            state_manager,
            compiled_conditions: Arc::new(compiled_conditions),
        })
    }

    /// Returns the shared `StateManager` instance.
    #[must_use]
    pub fn state_manager(&self) -> Arc<StateManager> {
        self.state_manager.clone()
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
        info!(
            endpoint = %endpoint.name,
            method = %context.method,
            path = %context.path,
            "Executing endpoint"
        );

        let state_key = if endpoint.stateful {
            let key = endpoint.state_key.as_deref().unwrap_or("client_ip");

            if key == "client_ip" {
                context.client_ip.clone()
            } else {
                let key_lower = key.to_lowercase();
                context
                    .headers
                    .get(&key_lower)
                    .map_or_else(|| context.client_ip.clone(), Clone::clone)
            }
        } else {
            String::new()
        };

        if endpoint.stateful && !state_key.is_empty() {
            let _ = self.state_manager.increment_count(&state_key);
        }

        let request_count = if endpoint.stateful && !state_key.is_empty() {
            self.state_manager.get_count(&state_key)
        } else {
            0
        };

        // Lazily parse raw JSON body once only if any conditional response reads `body.*`
        let owned_parsed_body = if pre_parsed_body.is_none() && context.body.is_some() {
            let needs_body = endpoint.responses.iter().enumerate().any(|(idx, r)| {
                r.condition.as_ref().is_some_and(|cond_str| {
                    self.compiled_conditions
                        .get(&(endpoint.name.clone(), idx))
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
        let conditional_matches: Vec<&Response> = endpoint
            .responses
            .iter()
            .enumerate()
            .filter(|(_, r)| r.condition.is_some())
            .filter(|(idx, r)| {
                self.evaluate_endpoint_condition(
                    &endpoint.name,
                    *idx,
                    r,
                    context,
                    request_count,
                    body_json,
                )
            })
            .map(|(_, r)| r)
            .collect();

        let selected_response = if !conditional_matches.is_empty() {
            Self::select_weighted_or_first(&conditional_matches)?
        } else {
            // Tier 2: unconditional non-default responses (handles probabilistic fault injection)
            let unconditional: Vec<&Response> = endpoint
                .responses
                .iter()
                .filter(|r| r.condition.is_none() && !r.default)
                .collect();

            if !unconditional.is_empty() {
                Self::select_weighted_or_first(&unconditional)?
            } else {
                // Tier 3: explicit default fallback response
                endpoint
                    .responses
                    .iter()
                    .find(|r| r.default)
                    .context("No matching response and no default response found")?
            }
        };

        let delay = if let Some(delay_config) = &selected_response.delay {
            let (min, max) = delay_config.parse_range()?;
            if min == max {
                u64::try_from(min.as_millis()).unwrap_or(u64::MAX)
            } else {
                let mut rng = rand::rng();
                u64::try_from(rng.random_range(min.as_millis()..=max.as_millis()))
                    .unwrap_or(u64::MAX)
            }
        } else {
            0
        };

        if delay > 0 {
            info!(delay_ms = delay, "Adding delay to response");
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }

        let body = selected_response
            .body
            .as_ref()
            .map(|body_template| Self::render_template(body_template, context, request_count));

        let mut headers = selected_response.headers.clone();
        headers.insert(
            "X-Request-ID".to_string(),
            context
                .headers
                .get("x-request-id")
                .cloned()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        );

        if endpoint.stateful {
            headers.insert("X-Request-Count".to_string(), request_count.to_string());
        }

        Ok(RuleResponse {
            status: selected_response.status,
            body,
            headers,
            matched_route: endpoint.path.clone(),
        })
    }

    fn evaluate_endpoint_condition(
        &self,
        endpoint_name: &str,
        response_idx: usize,
        response: &Response,
        context: &ExecutionContext,
        request_count: u64,
        parsed_body: Option<&serde_json::Value>,
    ) -> bool {
        if let Some(compiled) = self
            .compiled_conditions
            .get(&(endpoint_name.to_string(), response_idx))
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

    fn select_weighted_or_first<'a>(responses: &[&'a Response]) -> anyhow::Result<&'a Response> {
        if responses.len() == 1 {
            return Ok(responses[0]);
        }

        let prob_count = responses.iter().filter(|r| r.probability.is_some()).count();
        if prob_count == 0 {
            return Ok(responses[0]);
        }

        if prob_count == responses.len() {
            return Self::select_by_probability(responses);
        }

        // Mixed probabilistic + base responses (e.g. primary 200 with no probability + 500 with probability 0.05)
        let explicit_sum: f64 = responses.iter().filter_map(|r| r.probability).sum();
        let none_count = responses.len() - prob_count;
        #[allow(clippy::cast_precision_loss)]
        let remaining_each = (1.0 - explicit_sum).max(0.0) / (none_count as f64);
        let total_weight = explicit_sum + remaining_each * (none_count as f64);

        if total_weight <= 0.0 {
            return Ok(responses[0]);
        }

        let mut rng = rand::rng();
        let random_value: f64 = rng.random_range(0.0..total_weight);
        let mut cumulative = 0.0;
        for response in responses {
            let weight = response.probability.unwrap_or(remaining_each);
            cumulative += weight;
            if random_value < cumulative {
                return Ok(response);
            }
        }

        Ok(responses.last().unwrap())
    }

    fn select_by_probability<'a>(responses: &[&'a Response]) -> anyhow::Result<&'a Response> {
        let total_probability: f64 = responses.iter().map(|r| r.probability.unwrap_or(0.0)).sum();

        if total_probability == 0.0 {
            anyhow::bail!("No responses with probability specified");
        }

        let mut rng = rand::rng();
        let random_value: f64 = rng.random_range(0.0..total_probability);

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

    #[allow(clippy::uninlined_format_args)]
    fn render_template(template: &str, context: &ExecutionContext, request_count: u64) -> String {
        let mut result = template.to_string();

        result = result.replace("{{request_count}}", &request_count.to_string());
        result = result.replace("{{method}}", &context.method);
        result = result.replace("{{path}}", &context.path);
        result = result.replace("{{client_ip}}", &context.client_ip);
        result = result.replace("{{timestamp}}", &chrono::Utc::now().to_rfc3339());
        result = result.replace("{{uuid}}", &uuid::Uuid::new_v4().to_string());
        result = result.replace("{{request_id}}", &uuid::Uuid::new_v4().to_string());

        for (key, value) in &context.path_params {
            result = result.replace(&format!("{{{{{}}}}}", key), value);
        }

        for param in context.query.split('&') {
            if let Some((key, value)) = param.split_once('=') {
                result = result.replace(&format!("{{{{query.{}}}}}", key), value);
            }
        }

        result
    }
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
            }],
            schema: None,
            schema_file: None,
            path_regex: None,
            headers_regex: None,
            query_regex: None,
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
        assert_eq!(state_manager.get_count("127.0.0.1"), 2);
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
        context.query = "".to_string();

        let template = "User {{query.name}}";
        let result = ResponseExecutor::render_template(template, &context, 1);

        assert_eq!(result, "User {{query.name}}");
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
        assert_eq!(state_manager.get_count("user1"), 1);

        // Test missing custom key falls back to client_ip
        context.headers.remove("x-user-id");
        let _result = executor.execute(&endpoint, &context).await.unwrap();
        assert_eq!(state_manager.get_count("127.0.0.1"), 1);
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
}
