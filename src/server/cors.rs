// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::config::CorsConfig;
use crate::server::handlers::MatchedRoute;
use actix_web::body::EitherBody;
use actix_web::dev::{Service, ServiceRequest, ServiceResponse, Transform};
use actix_web::http::header::{self, HeaderMap, HeaderValue};
use actix_web::http::Method;
use actix_web::{Error, HttpMessage as _, HttpResponse};
use futures::future::{ready, LocalBoxFuture, Ready};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll};

#[derive(Debug)]
struct CompiledCors {
    allow_any_origin: bool,
    allowed_origins: HashSet<String>,
    allow_any_method: bool,
    allowed_methods: HashSet<String>,
    allow_methods_header: String,
    allow_any_header: bool,
    allowed_headers: HashSet<String>,
    allow_headers_header: String,
    expose_headers_header: Option<String>,
    allow_credentials: bool,
    max_age_header: Option<String>,
}

impl CompiledCors {
    fn from_config(cfg: &CorsConfig) -> Self {
        let mut allow_any_origin = false;
        let mut allowed_origins = HashSet::new();
        for origin in &cfg.allow_origins {
            let trimmed = origin.trim();
            if trimmed == "*" {
                allow_any_origin = true;
            } else if !trimmed.is_empty() {
                allowed_origins.insert(trimmed.trim_end_matches('/').to_string());
            }
        }

        let mut allow_any_method = false;
        let mut allowed_methods = HashSet::new();
        let mut methods_list = Vec::new();
        for method in &cfg.allow_methods {
            let upper = method.trim().to_ascii_uppercase();
            if upper == "*" {
                allow_any_method = true;
                methods_list.push("*".to_string());
            } else if !upper.is_empty() && allowed_methods.insert(upper.clone()) {
                methods_list.push(upper);
            }
        }

        let mut allow_any_header = false;
        let mut allowed_headers = HashSet::new();
        let mut headers_list = Vec::new();
        for hdr in &cfg.allow_headers {
            let trimmed = hdr.trim();
            if trimmed == "*" {
                allow_any_header = true;
                headers_list.push("*".to_string());
            } else if !trimmed.is_empty() && allowed_headers.insert(trimmed.to_ascii_lowercase()) {
                headers_list.push(trimmed.to_string());
            }
        }

        let expose_list: Vec<String> = cfg
            .expose_headers
            .iter()
            .map(|h| h.trim())
            .filter(|h| !h.is_empty())
            .map(str::to_string)
            .collect();
        let expose_headers_header = (!expose_list.is_empty()).then(|| expose_list.join(", "));

        Self {
            allow_any_origin,
            allowed_origins,
            allow_any_method,
            allowed_methods,
            allow_methods_header: methods_list.join(", "),
            allow_any_header,
            allowed_headers,
            allow_headers_header: headers_list.join(", "),
            expose_headers_header,
            allow_credentials: cfg.allow_credentials,
            max_age_header: cfg.max_age.map(|secs| secs.to_string()),
        }
    }

    fn origin_allowed(&self, origin: &str) -> bool {
        let normalized = origin.trim().trim_end_matches('/');
        self.allow_any_origin || self.allowed_origins.contains(normalized)
    }

    fn allow_origin_value(&self, origin: &str) -> Option<HeaderValue> {
        if self.allow_any_origin && !self.allow_credentials {
            Some(HeaderValue::from_static("*"))
        } else {
            HeaderValue::from_str(origin.trim()).ok()
        }
    }

    fn method_allowed(&self, method: &str) -> bool {
        self.allow_any_method
            || self
                .allowed_methods
                .contains(&method.trim().to_ascii_uppercase())
    }

    fn requested_headers_allowed(&self, requested: &str) -> bool {
        if self.allow_any_header {
            return true;
        }
        requested
            .split(',')
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .all(|h| self.allowed_headers.contains(&h.to_ascii_lowercase()))
    }

    fn apply_actual_headers(&self, headers: &mut HeaderMap, origin: &str) {
        if !headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN) {
            if let Some(val) = self.allow_origin_value(origin) {
                headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
            }
        }
        if self.allow_credentials && !headers.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
        {
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
        }
        if let Some(ref expose) = self.expose_headers_header {
            if !headers.contains_key(header::ACCESS_CONTROL_EXPOSE_HEADERS) {
                if let Ok(val) = HeaderValue::from_str(expose) {
                    headers.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, val);
                }
            }
        }
        if !self.allow_any_origin {
            append_vary(headers, "Origin");
        }
    }

    fn build_preflight_response(
        &self,
        origin: &str,
        req_method: &str,
        req_headers: Option<&str>,
    ) -> HttpResponse {
        if !self.origin_allowed(origin)
            || !self.method_allowed(req_method)
            || req_headers.is_some_and(|hdrs| !self.requested_headers_allowed(hdrs))
        {
            let mut resp = HttpResponse::Forbidden().finish();
            append_vary(
                resp.headers_mut(),
                "Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
            );
            return resp;
        }

        let mut builder = HttpResponse::NoContent();
        if let Some(val) = self.allow_origin_value(origin) {
            builder.insert_header((header::ACCESS_CONTROL_ALLOW_ORIGIN, val));
        }
        if !self.allow_methods_header.is_empty() {
            builder.insert_header((
                header::ACCESS_CONTROL_ALLOW_METHODS,
                self.allow_methods_header.as_str(),
            ));
        }
        let allow_hdrs = if self.allow_any_header {
            req_headers
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(self.allow_headers_header.as_str())
        } else {
            self.allow_headers_header.as_str()
        };
        if !allow_hdrs.is_empty() {
            builder.insert_header((header::ACCESS_CONTROL_ALLOW_HEADERS, allow_hdrs));
        }
        if self.allow_credentials {
            builder.insert_header((header::ACCESS_CONTROL_ALLOW_CREDENTIALS, "true"));
        }
        if let Some(ref max_age) = self.max_age_header {
            builder.insert_header((header::ACCESS_CONTROL_MAX_AGE, max_age.as_str()));
        }

        let mut resp = builder.finish();
        append_vary(
            resp.headers_mut(),
            "Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
        );
        resp
    }
}

fn append_vary(headers: &mut HeaderMap, token: &str) {
    if let Some(existing) = headers.get(header::VARY).and_then(|v| v.to_str().ok()) {
        let mut combined: Vec<String> = existing
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        for part in token.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !combined.iter().any(|e| e.eq_ignore_ascii_case(part)) {
                combined.push(part.to_string());
            }
        }
        if let Ok(val) = HeaderValue::from_str(&combined.join(", ")) {
            headers.insert(header::VARY, val);
        }
    } else if let Ok(val) = HeaderValue::from_str(token) {
        headers.insert(header::VARY, val);
    }
}

/// Optional CORS middleware that handles browser `OPTIONS` preflight requests before
/// `request_handler` / `RequestJournal` and attaches `Access-Control-Allow-*` headers
/// to allowed cross-origin responses.
///
/// When initialized with `None`, every request passes through unchanged.
#[derive(Clone, Debug, Default)]
pub struct CorsMiddleware {
    policy: Option<Arc<CompiledCors>>,
}

impl CorsMiddleware {
    /// Creates a new [`CorsMiddleware`] from an optional [`CorsConfig`].
    #[must_use]
    pub fn new(config: Option<CorsConfig>) -> Self {
        Self {
            policy: config
                .as_ref()
                .map(|c| Arc::new(CompiledCors::from_config(c))),
        }
    }
}

impl<S, B> Transform<S, ServiceRequest> for CorsMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    B: 'static,
{
    type Response = ServiceResponse<EitherBody<B>>;
    type Error = Error;
    type Transform = CorsMiddlewareService<S>;
    type InitError = ();
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(CorsMiddlewareService {
            service: Rc::new(service),
            policy: self.policy.clone(),
        }))
    }
}

/// Per-worker service created by [`CorsMiddleware`].
pub struct CorsMiddlewareService<S> {
    service: Rc<S>,
    policy: Option<Arc<CompiledCors>>,
}

impl<S, B> Service<ServiceRequest> for CorsMiddlewareService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    B: 'static,
{
    type Response = ServiceResponse<EitherBody<B>>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(cx)
    }

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let Some(policy) = self.policy.clone() else {
            let fut = self.service.call(req);
            return Box::pin(async move { fut.await.map(ServiceResponse::map_into_left_body) });
        };

        let origin = req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        let Some(origin) = origin else {
            let fut = self.service.call(req);
            return Box::pin(async move { fut.await.map(ServiceResponse::map_into_left_body) });
        };

        let is_preflight = req.method() == Method::OPTIONS
            && req
                .headers()
                .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);

        if is_preflight {
            let req_method = req
                .headers()
                .get(header::ACCESS_CONTROL_REQUEST_METHOD)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let req_headers = req
                .headers()
                .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);

            req.extensions_mut()
                .insert(MatchedRoute("cors_preflight".to_string()));
            let resp =
                policy.build_preflight_response(&origin, &req_method, req_headers.as_deref());
            return Box::pin(ready(Ok(req.into_response(resp).map_into_right_body())));
        }

        let origin_ok = policy.origin_allowed(&origin);
        let fut = self.service.call(req);
        Box::pin(async move {
            let mut res = fut.await?.map_into_left_body();
            if origin_ok {
                policy.apply_actual_headers(res.headers_mut(), &origin);
            }
            Ok(res)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::{test, web, App};

    #[actix_web::test]
    async fn test_cors_disabled_passes_through_without_headers() {
        let app = test::init_service(App::new().wrap(CorsMiddleware::new(None)).route(
            "/ok",
            web::get().to(|| async { HttpResponse::Ok().body("ok") }),
        ))
        .await;

        let resp = test::call_service(
            &app,
            test::TestRequest::get()
                .uri("/ok")
                .insert_header(("Origin", "https://app.example.com"))
                .to_request(),
        )
        .await;
        assert_eq!(resp.status(), 200);
        assert!(resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none());

        let preflight = test::call_service(
            &app,
            test::TestRequest::default()
                .method(Method::OPTIONS)
                .uri("/ok")
                .insert_header(("Origin", "https://app.example.com"))
                .insert_header(("Access-Control-Request-Method", "GET"))
                .to_request(),
        )
        .await;
        assert_eq!(preflight.status(), 405);
    }

    #[actix_web::test]
    async fn test_cors_wildcard_preflight_and_actual_request() {
        let app = test::init_service(
            App::new()
                .wrap(CorsMiddleware::new(Some(CorsConfig {
                    max_age: Some(300),
                    ..CorsConfig::default()
                })))
                .route(
                    "/data",
                    web::get().to(|| async { HttpResponse::Ok().body("ok") }),
                ),
        )
        .await;

        let preflight = test::call_service(
            &app,
            test::TestRequest::default()
                .method(Method::OPTIONS)
                .uri("/data")
                .insert_header(("Origin", "https://frontend.local"))
                .insert_header(("Access-Control-Request-Method", "POST"))
                .insert_header(("Access-Control-Request-Headers", "content-type, x-custom"))
                .to_request(),
        )
        .await;
        assert_eq!(preflight.status(), 204);
        assert_eq!(
            preflight
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "*"
        );
        assert_eq!(
            preflight
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
                .unwrap(),
            "content-type, x-custom"
        );
        assert_eq!(
            preflight
                .headers()
                .get(header::ACCESS_CONTROL_MAX_AGE)
                .unwrap(),
            "300"
        );

        let actual = test::call_service(
            &app,
            test::TestRequest::get()
                .uri("/data")
                .insert_header(("Origin", "https://frontend.local"))
                .to_request(),
        )
        .await;
        assert_eq!(actual.status(), 200);
        assert_eq!(
            actual
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "*"
        );
    }

    #[actix_web::test]
    async fn test_cors_explicit_origin_credentials_and_rejections() {
        let cfg = CorsConfig {
            allow_origins: vec!["https://app.example.com".to_string()],
            allow_methods: vec!["GET".to_string(), "POST".to_string()],
            allow_headers: vec!["Content-Type".to_string(), "Authorization".to_string()],
            expose_headers: vec!["X-Request-ID".to_string()],
            allow_credentials: true,
            max_age: Some(600),
        };
        let app = test::init_service(
            App::new()
                .wrap(CorsMiddleware::new(Some(cfg)))
                .route(
                    "/ok",
                    web::get().to(|| async { HttpResponse::Ok().body("ok") }),
                )
                .route(
                    "/opt",
                    web::route()
                        .method(Method::OPTIONS)
                        .to(|| async { HttpResponse::Ok().body("mock-options") }),
                ),
        )
        .await;

        // Allowed origin preflight
        let ok_pre = test::call_service(
            &app,
            test::TestRequest::default()
                .method(Method::OPTIONS)
                .uri("/ok")
                .insert_header(("Origin", "https://app.example.com"))
                .insert_header(("Access-Control-Request-Method", "POST"))
                .insert_header(("Access-Control-Request-Headers", "content-type"))
                .to_request(),
        )
        .await;
        assert_eq!(ok_pre.status(), 204);
        assert_eq!(
            ok_pre
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .unwrap(),
            "https://app.example.com"
        );
        assert_eq!(
            ok_pre
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .unwrap(),
            "true"
        );

        // Disallowed origin preflight -> 403
        let bad_origin = test::call_service(
            &app,
            test::TestRequest::default()
                .method(Method::OPTIONS)
                .uri("/ok")
                .insert_header(("Origin", "https://evil.example.com"))
                .insert_header(("Access-Control-Request-Method", "GET"))
                .to_request(),
        )
        .await;
        assert_eq!(bad_origin.status(), 403);
        assert!(bad_origin
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none());

        // Disallowed method preflight -> 403
        let bad_method = test::call_service(
            &app,
            test::TestRequest::default()
                .method(Method::OPTIONS)
                .uri("/ok")
                .insert_header(("Origin", "https://app.example.com"))
                .insert_header(("Access-Control-Request-Method", "DELETE"))
                .to_request(),
        )
        .await;
        assert_eq!(bad_method.status(), 403);

        // Disallowed header preflight -> 403
        let bad_hdr = test::call_service(
            &app,
            test::TestRequest::default()
                .method(Method::OPTIONS)
                .uri("/ok")
                .insert_header(("Origin", "https://app.example.com"))
                .insert_header(("Access-Control-Request-Method", "GET"))
                .insert_header(("Access-Control-Request-Headers", "x-forbidden"))
                .to_request(),
        )
        .await;
        assert_eq!(bad_hdr.status(), 403);

        // Non-preflight OPTIONS (no Access-Control-Request-Method) falls through to route
        let plain_opt = test::call_service(
            &app,
            test::TestRequest::default()
                .method(Method::OPTIONS)
                .uri("/opt")
                .insert_header(("Origin", "https://app.example.com"))
                .to_request(),
        )
        .await;
        assert_eq!(plain_opt.status(), 200);
        assert_eq!(
            plain_opt
                .headers()
                .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
                .unwrap(),
            "X-Request-ID"
        );
        assert_eq!(plain_opt.headers().get(header::VARY).unwrap(), "Origin");
    }
}
