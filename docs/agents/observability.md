# Observability: Running and Verifying the Stack

Referenced from `AGENTS.md`. Use this guide when a change touches telemetry
(`src/telemetry/`), metrics, tracing, or OpenAPI endpoints.

## Start and Stop the Stack

```bash
docker-compose -f deployment/docker-compose.yml up -d    # whole stack, including molock
docker-compose -f deployment/docker-compose.yml down
make observability-up     # only otel-collector, jaeger, prometheus, grafana
make observability-down
make dev                  # run molock locally with otel against that stack
```

## Endpoints

| Service | URL | Description |
|---------|-----|-------------|
| Molock | http://localhost:8080 | Application server |
| Internal Health | http://localhost:8080/__molock/health | Internal health check (unshadowed) |
| Internal Metrics | http://localhost:8080/__molock/metrics | Placeholder stub (`# Metrics endpoint - use OpenTelemetry metrics instead`; Prometheus format tracked in [#88](https://github.com/fike/molock/issues/88)) |
| OpenAPI | http://localhost:8080/__molock/api-docs/openapi.json | OpenAPI spec |
| Swagger UI | http://localhost:8080/__molock/swagger-ui/ | Interactive API docs |
| Jaeger | http://localhost:16686 | Distributed tracing UI |
| Prometheus | http://localhost:9090 | Metrics storage and query |
| OTel Collector | http://localhost:8889/metrics | Collector Prometheus exporter endpoint (scraped by Prometheus) |
| Grafana | http://localhost:3000 | Dashboards (admin/admin, local only) |

## Verify

```bash
curl http://localhost:8080/health                                   # generate traffic
curl http://localhost:8080/users/123
curl -s "http://localhost:16686/api/services" | jq .                # services reporting traces
curl -s http://localhost:9090/api/v1/targets | jq '.data.activeTargets'
./tests/validate_observability.sh                                   # scripted validation (used by make test-full)
```

## Integration Tests Against the Stack

```bash
docker-compose -f deployment/docker-compose.yml up -d
cargo test --features otel --test integration_test --test corner_cases_integration_test
docker-compose -f deployment/docker-compose.yml down
```

`make test-full` runs the unit and integration tests, starts the collector,
Jaeger and Prometheus, runs `tests/validate_observability.sh`, and stops the
stack. `make pre-push` runs `fmt`, `lint`, and `test-full`.
