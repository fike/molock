// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use molock::config::{Endpoint, Response};
use molock::rules::matcher::RuleMatcher;
use std::collections::HashMap;
use std::hint::black_box;

fn make_endpoint(name: &str, path: &str) -> Endpoint {
    Endpoint {
        name: name.to_string(),
        method: "GET".to_string(),
        path: path.to_string(),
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
            body: Some("OK".to_string()),
            headers: HashMap::new(),
            condition: None,
            probability: None,
            default: true,
            ..Response::default()
        }],
    }
}

fn build_endpoints(count: usize) -> Vec<Endpoint> {
    let mut endpoints = Vec::with_capacity(count + 2);
    for i in 0..count {
        if i % 3 == 0 {
            endpoints.push(make_endpoint(
                &format!("param_{i}"),
                &format!("/api/v1/resource-{i}/:id"),
            ));
        } else {
            endpoints.push(make_endpoint(
                &format!("static_{i}"),
                &format!("/api/v1/resource-{i}/items"),
            ));
        }
    }
    endpoints.push(make_endpoint("v1_wild", "/api/v1/*"));
    endpoints.push(make_endpoint("catch_all", "/*"));
    endpoints
}

fn bench_rule_matcher(c: &mut Criterion) {
    let mut group = c.benchmark_group("rule_matcher_find_match");

    for size in [10_usize, 100, 1_000] {
        let matcher = RuleMatcher::new(build_endpoints(size));
        let static_target = format!("/api/v1/resource-{}/items", size.saturating_sub(2));
        let param_target = format!("/api/v1/resource-{}/abc-123", (size / 2) * 3 / 3);

        group.bench_with_input(BenchmarkId::new("static_hit", size), &size, |b, _| {
            b.iter(|| matcher.find_match(black_box("GET"), black_box(&static_target)));
        });

        group.bench_with_input(BenchmarkId::new("param_hit", size), &size, |b, _| {
            b.iter(|| matcher.find_match(black_box("GET"), black_box(&param_target)));
        });

        group.bench_with_input(
            BenchmarkId::new("wildcard_fallback", size),
            &size,
            |b, _| {
                b.iter(|| {
                    matcher.find_match(black_box("GET"), black_box("/unmatched/nested/path"))
                });
            },
        );
    }

    group.finish();
}

criterion_group!(benches, bench_rule_matcher);
criterion_main!(benches);
