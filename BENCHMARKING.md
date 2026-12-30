# Molock Benchmarking Guide

This document presents the latest apples-to-apples Docker comparative benchmark results for Molock (`96b9810`) and provides guidance for running local benchmarks with Apache Benchmark (`ab`) or Criterion.

## Comparative Benchmark (Docker, Apples-to-Apples)

### Methodology & Environment

- **Host:** `AMD RYZEN AI MAX+ 395 w/ Radeon 8060S` (32 logical CPUs, `89 GiB` RAM), Docker `29.10.2`.
- **Container Limits:** 1 container running at a time with `--network=host --cpus=4 --memory=2g`, `log_level=error`, telemetry disabled, and journaling disabled where supported (plus Molock's default `journal=1000` profile).
- **Workload:** Custom Rust HTTP/1.1 keep-alive load generator (`rustc -O`, `TCP_NODELAY`, `Content-Length` + `chunked` support), `1s` warmup at `c=32`, and `3s` per scenario across 3 identical endpoints:
  - `GET /health` -> `200` `{"status":"healthy"}`
  - `GET /users/123` (param/regex route) -> `200` `{"id":"123","name":"John Doe","email":"john@example.com"}`
  - `POST /orders` (`{"id":"123","items":[{"id":"p1","qty":1}]}`) -> `201` `{"orderId":"abc-123","status":"created"}`
- **Reliability:** `0` errors and `0` reconnects across all 7 runs.
- **Image Notes:**
  - `Molock` (`deployment/Dockerfile`): distroless runtime (`gcr.io/distroless/cc-debian13:nonroot`, no shell/`curl`, native `molock healthcheck`, `panic = "abort"`, `strip = "symbols"`, stripped binary `23.0 MiB`, `workers=4`, no hardcoded `RUST_LOG`). Previous `debian:trixie-slim` + `curl` baseline (`96b9810`) was `171.4 MiB`.
  - `Hoverfly` (`spectolabs/hoverfly:latest`, `v1.12.18`): `-webserver -import /sim.json -log-level error`.
  - `WireMock` (`wiremock/wiremock:latest`, `3.13.3`): `--no-request-journal --disable-request-logging --disable-response-templating --disable-gzip --container-threads 100 --jetty-acceptor-threads 4`, `JAVA_OPTS="-Xms512m -Xmx1g -XX:+UseG1GC"`.
  - `MockServer` (`mockserver/mockserver:latest`): default Temurin `ZGC` + CDS (`/mockserver.jsa`), `MOCKSERVER_LOG_LEVEL=ERROR`, `MOCKSERVER_NIO_EVENT_LOOP_THREAD_COUNT=4`, `MOCKSERVER_ACTION_HANDLER_THREAD_COUNT=16`, `MOCKSERVER_MAX_LOG_ENTRIES=0`.
  - `Mockoon CLI` (`mockoon/cli:latest`, `9.12.0`): `--disable-log-to-file --max-transaction-logs 0 --disable-admin-api`.
  - `Stoplight Prism` (`stoplight/prism:latest`, `5.15.10`): `--multiprocess=false -v error --cors=false` (default multiprocess mode crashes in this image with `TypeError: Cannot read properties of undefined (reading 'isPrimary')`).

### Image Size, Cold-Start & Memory Footprint

| Server (Stack / Version) | Image Size | Cold-Start | Idle RAM | Post-Load RAM | RAM Ratio vs Molock `j=0` |
| :--- | ---: | ---: | ---: | ---: | ---: |
| **Molock** (Rust distroless, `journal=0`) | `73.3 MiB` | `137.7 ms`* | **`6.7 MiB`** | **`8.0 MiB`** | `1.0x` |
| **Molock** (Rust distroless, `journal=1000`) | `73.3 MiB` | **`129.2 ms`** | **`5.5 MiB`** | **`9.4 MiB`** | `1.2x` |
| Hoverfly (Go, `v1.12.18`) | **`41.6 MiB`** | `165 ms` | `8.2 MiB` | `22.6 MiB` | `2.8x` |
| Stoplight Prism (Node, `5.15.10`)** | `273.4 MiB` | `865 ms` | `90.6 MiB` | `145.0 MiB` | `18.2x` |
| WireMock (Java, `3.13.3`) | `442.8 MiB` | `640 ms` | `119.1 MiB` | `522.8 MiB` | `65.5x` |
| Mockoon CLI (Node, `9.12.0`) | `455.3 MiB` | `612 ms` | `82.9 MiB` | `625.9 MiB` | `78.4x` |
| MockServer (Java, `latest`, ZGC+CDS) | `478.6 MiB` | `700 ms` | `191.7 MiB` | `1016.0 MiB` | `127.3x` |

*\*Native `molock` process startup is ~`7.5 ms` median (`journal=0`: `7.7 ms`, `journal=1000`: `7.5 ms`); container cold-start reflects `docker run` overhead (a subsequent re-run on `journal=0` right after container teardown observed `360.5 ms` daemon jitter; `journal=1000` median was `129.2 ms`). Switching from `debian:trixie-slim` + `curl` to `gcr.io/distroless/cc-debian13:nonroot` reduced image size from `171.4 MiB` to `73.3 MiB` (`−57.2%`) and stripped binary size from `26 MB` to `23.0 MiB`.*
*\*\*Prism `5.15.10` crashes with its default multiprocess mode on Node; benchmarked with `--multiprocess=false`.*

### Throughput & Latency — `c=32` (`rps`, `p50` / `p99`)

| Server | `GET /health` | `GET /users/123` | `POST /orders` | Speedup Molock `j=0` |
| :--- | ---: | ---: | ---: | ---: |
| **Molock** (`journal=0`, distroless) | **`559,380`** (`0.056` / `0.077ms`) | **`524,505`** (`0.064` / `0.084ms`) | **`489,477`** (`0.066` / `0.099ms`) | `1.0x` |
| **Molock** (`journal=1000`, distroless) | **`427,700`** (`0.073` / `0.131ms`) | **`426,568`** (`0.073` / `0.120ms`) | **`415,060`** (`0.073` / `0.148ms`) | — |
| MockServer (Java, ZGC) | `198,137` (`0.081` / `0.412ms`) | `334,691` (`0.071` / `0.231ms`) | `291,572` (`0.079` / `0.277ms`) | `1.6x–2.8x` |
| Hoverfly (Go) | `176,947` (`0.105` / `1.275ms`) | `190,396` (`0.098` / `1.177ms`) | `184,613` (`0.100` / `1.201ms`) | `2.7x–3.2x` |
| Stoplight Prism (Node) | `15,930` (`1.941` / `3.796ms`) | `14,550` (`2.132` / `4.220ms`) | `11,841` (`2.572` / `5.286ms`) | `35.1x–41.3x` |
| WireMock (Java) | `8,120` (`0.467` / `88.395ms`) | `12,574` (`0.290` / `86.645ms`) | `20,130` (`0.175` / `83.361ms`) | `24.3x–68.9x` |
| Mockoon CLI (Node) | `4,922` (`6.183` / `15.383ms`) | `3,533` (`8.512` / `21.005ms`) | `2,911` (`9.981` / `24.673ms`) | `113.6x–168.1x` |

### Throughput & Latency — `c=100` (`rps`, `p50` / `p99`)

| Server | `GET /health` | `GET /users/123` | `POST /orders` | Speedup Molock `j=0` |
| :--- | ---: | ---: | ---: | ---: |
| **Molock** (`journal=0`, distroless) | **`495,202`** (`0.201` / `0.256ms`) | **`516,497`** (`0.187` / `0.279ms`) | **`495,318`** (`0.197` / `0.269ms`) | `1.0x` |
| **Molock** (`journal=1000`, distroless) | **`468,314`** (`0.209` / `0.399ms`) | **`432,620`** (`0.221` / `0.415ms`) | **`391,845`** (`0.239` / `0.471ms`) | — |
| MockServer (Java, ZGC) | `318,154` (`0.272` / `0.542ms`) | `331,383` (`0.254` / `0.551ms`) | `305,280` (`0.272` / `0.603ms`) | `1.6x` |
| Hoverfly (Go) | `199,952` (`0.277` / `2.635ms`) | `202,674` (`0.271` / `2.603ms`) | `179,446` (`0.302` / `2.878ms`) | `2.5x–2.8x` |
| WireMock (Java) | `37,663` (`0.101` / `85.347ms`) | `53,270` (`0.084` / `78.000ms`) | `55,746` (`0.354` / `73.747ms`) | `8.9x–13.1x` |
| Stoplight Prism (Node) | `15,515` (`6.253` / `7.279ms`) | `14,427` (`6.785` / `7.893ms`) | `12,145` (`8.037` / `9.335ms`) | `31.9x–40.8x` |
| Mockoon CLI (Node) | `3,054` (`30.740` / `66.654ms`) | `2,743` (`34.326` / `73.702ms`) | `2,437` (`38.775` / `80.032ms`) | `162.1x–203.2x` |

### Visual Comparison Charts

```mermaid
xychart-beta
    title "Throughput at c=100 (GET /users/123, req/s)"
    x-axis ["Molock j=0", "Molock j=1000", "MockServer", "Hoverfly", "WireMock", "Prism", "Mockoon"]
    y-axis "req/s" 0 --> 560000
    bar [516497, 432620, 331383, 202674, 53270, 14427, 2743]
```

```mermaid
xychart-beta
    title "Throughput at c=32 (GET /health, req/s)"
    x-axis ["Molock j=0", "Molock j=1000", "MockServer", "Hoverfly", "Prism", "WireMock", "Mockoon"]
    y-axis "req/s" 0 --> 600000
    bar [559380, 427700, 198137, 176947, 15930, 8120, 4922]
```

```mermaid
xychart-beta
    title "Post-Load Memory Footprint (MiB, lower is better)"
    x-axis ["Molock j=0", "Molock j=1000", "Hoverfly", "Prism", "WireMock", "Mockoon", "MockServer"]
    y-axis "MiB" 0 --> 1100
    bar [8.0, 9.4, 22.6, 145.0, 522.8, 625.9, 1016.0]
```

```mermaid
xychart-beta
    title "Tail Latency p99 at c=100 (GET /users/123, ms, lower is better)"
    x-axis ["Molock j=0", "Molock j=1000", "MockServer", "Hoverfly", "Prism", "Mockoon", "WireMock"]
    y-axis "ms" 0 --> 85
    bar [0.279, 0.415, 0.551, 2.603, 7.893, 73.702, 78.000]
```

```mermaid
xychart-beta
    title "Throughput Efficiency (k req/s per MiB RAM at c=100, GET /users/123)"
    x-axis ["Molock j=0", "Molock j=1000", "Hoverfly", "MockServer", "WireMock", "Prism", "Mockoon"]
    y-axis "k req/s per MiB" 0 --> 70
    bar [64.7, 46.1, 9.0, 0.33, 0.10, 0.10, 0.004]
```

```mermaid
xychart-beta
    title "Docker Image Size (MiB, lower is better)"
    x-axis ["Hoverfly", "Molock", "Prism", "WireMock", "Mockoon", "MockServer"]
    y-axis "MiB" 0 --> 520
    bar [41.6, 73.3, 273.4, 442.8, 455.3, 478.6]
```

### Molock Internal 4-Profile Breakdown & Criterion Microbenchmarks (`96b9810`)

Native binary (`workers=4`, `32` concurrent keep-alive connections, `3s`/endpoint, `>/dev/null 2>&1`, `0` errors across `25.3M` requests):

| Profile | `GET /static` | `GET /health` | `GET /users/42` | `POST /echo` | `GET /counter` (64 sess) | RSS (`start -> end`) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **A. Hot Path** (`journal=0`, `log=error`) | `536,989` (`0.086ms`) | `509,360` (`0.080ms`) | `529,927` (`0.086ms`) | `499,631` (`0.090ms`) | `470,364` (`0.096ms`) | `19.4 -> 19.5 MiB` |
| **B. Journal `1000`** (`log=error`) | `475,455` (`0.139ms`) | `414,709` (`0.159ms`) | `427,623` (`0.153ms`) | `337,435` (`0.211ms`) | `350,643` (`0.201ms`) | `19.9 -> 20.5 MiB` |
| **C. Journal `1000` + CORS** (`log=error`) | `430,643` (`0.150ms`) | `401,173` (`0.161ms`) | `413,320` (`0.160ms`) | `348,712` (`0.203ms`) | `372,586` (`0.189ms`) | `19.8 -> 20.4 MiB` |
| **D. Journal `1000` + `info` JSON** (post-#160) | `245,402` (`0.272ms`) | `252,390` (`0.233ms`) | `242,208` (`0.256ms`) | `221,538` (`0.306ms`) | `226,485` (`0.307ms`) | `20.1 -> 20.6 MiB` |

*(Profile C `OPTIONS` CORS preflight reached `723,255 req/s`, `p99 0.063ms`. Reducing per-request `INFO` JSON logs from 4 events / `2,151 B` to 1 event / `601–612 B` in #160 lifted Profile D throughput by `+37%` to `+42%`.)*

Criterion (`benches/matcher_bench.rs` median lookup times):

| Matcher Benchmark | 10 routes | 100 routes | 1,000 routes |
| :--- | ---: | ---: | ---: |
| `static_hit` | `43.5 ns` | `46.1 ns` | `48.4 ns` |
| `param_hit` | `49.7 ns` | `51.8 ns` | `53.4 ns` |
| `wildcard_fallback` | `35.7 ns` | `35.8 ns` | `35.9 ns` |

## Local Benchmarking Scripts

This section documents running local Molock benchmarks using Apache Benchmark (`ab`).

## Prerequisites

1. **Apache Benchmark (ab)**: Install using your package manager:
   ```bash
   # Ubuntu/Debian
   sudo apt-get install apache2-utils

   # macOS
   brew install apachebench

   # RHEL/CentOS
   sudo yum install httpd-tools
   ```

2. **Molock Server**: Ensure the server is built and ready:
   ```bash
   make build
   ```

## Available Benchmark Targets

The Makefile provides several benchmark targets:

| Target | Description | Command |
|--------|-------------|---------|
| `make benchmark` | Run comprehensive benchmark suite | `make benchmark` |
| `make benchmark-all` | Run all benchmark scenarios | `make benchmark-all` |
| `make benchmark-health` | Benchmark health endpoints | `make benchmark-health` |
| `make benchmark-users` | Benchmark user endpoints | `make benchmark-users` |
| `make benchmark-delay` | Benchmark delayed responses | `make benchmark-delay` |
| `make benchmark-post` | Benchmark POST endpoints | `make benchmark-post` |

## Benchmark Scripts

### 1. Main Benchmark Runner (`benchmarks/benchmark.sh`)
The primary script that runs all benchmark scenarios with comprehensive reporting.

**Features:**
- Tests multiple endpoint types (health, users, POST, delayed)
- Colored output for better readability
- Error handling and cleanup
- Performance report generation
- Configurable concurrency and request counts

**Usage:**
```bash
./benchmarks/benchmark.sh [concurrency] [requests] [port]
# Default: concurrency=100, requests=10000, port=18080
```

### 2. Individual Benchmark Scripts

#### Health Endpoint Benchmark (`benchmarks/health_benchmark.sh`)
Tests the `/health` endpoint which returns a simple JSON response.

**Command:**
```bash
./benchmarks/health_benchmark.sh [concurrency] [requests] [port]
```

**Expected Performance:**
- Very high throughput (10k+ requests/second)
- Low latency (< 1ms average)
- Minimal resource usage

#### User Endpoints Benchmark (`benchmarks/users_benchmark.sh`)
Tests user-related endpoints with path parameters:
- `/users` - List all users
- `/users/1` - Get specific user
- `/users/123` - Get user with ID 123

**Command:**
```bash
./benchmarks/users_benchmark.sh [concurrency] [requests] [port]
```

**Expected Performance:**
- High throughput (5k+ requests/second)
- Slightly higher latency due to route matching
- Consistent performance across different IDs

#### Delayed Response Benchmark (`benchmarks/delay_benchmark.sh`)
Tests endpoints with artificial delays:
- `/delay/100` - 100ms delay
- `/delay/500` - 500ms delay
- `/delay/1000` - 1 second delay

**Command:**
```bash
./benchmarks/delay_benchmark.sh [concurrency] [requests] [port]
```

**Expected Performance:**
- Throughput limited by delay duration
- Tests server's ability to handle concurrent delayed requests
- Useful for testing timeout handling and connection pooling

#### POST Endpoints Benchmark (`benchmarks/post_benchmark.sh`)
Tests POST endpoints with JSON payloads of varying sizes:
- `/echo` - Echo back POST data
- Small (100B), Medium (1KB), and Large (10KB) payloads

**Command:**
```bash
./benchmarks/post_benchmark.sh [concurrency] [requests] [port]
```

**Expected Performance:**
- Throughput decreases with larger payloads
- Tests JSON parsing and serialization performance
- Memory usage monitoring important

## Configuration

### Port Configuration
Benchmark scripts use port **18080** by default to avoid conflicts with the default Molock port (8080). You can change this by:
1. Modifying the scripts directly
2. Passing port as a command-line argument
3. Using a different configuration file

### Test Configuration
The benchmarks use the existing `config/molock-config.yaml` file which includes:
- Health check endpoint
- User endpoints with path parameters
- POST echo endpoint
- Delayed response endpoints

## Performance Expectations

Based on Molock's architecture (Rust + Actix-web), here are expected performance metrics:

### Observed Reference Baseline (4 workers, `journal=1000`, `log_level=error`, HTTP/1.1 keep-alive)
| Endpoint Type | Requests/sec | p50 Latency | p99 Latency | Memory Usage |
|---------------|--------------|-------------|-------------|--------------|
| Static / Health | 414k–475k | < 0.08ms | < 0.16ms | ~20.5 MiB |
| User Endpoints (param+template) | ~428k | < 0.08ms | < 0.16ms | ~20.5 MiB |
| POST Echo (JSON) | ~337k | < 0.09ms | < 0.22ms | ~20.5 MiB |
| Delayed (100ms) | delay-bound | ~100ms | < 110ms | < 30 MiB |

### Factors Affecting Performance
1. **Concurrency Level**: Higher concurrency increases throughput but may increase latency
2. **Payload Size**: Larger payloads reduce throughput and increase memory usage
3. **Network Latency**: Local testing vs remote testing
4. **System Resources**: CPU cores, memory, and disk I/O

## Running Benchmarks

### Quick Start
```bash
# Build the server
make build

# Run comprehensive benchmarks
make benchmark

# Or run individual benchmarks
make benchmark-health
make benchmark-users
make benchmark-delay
make benchmark-post
```

### Custom Benchmark Run
```bash
# Run with custom parameters
./benchmarks/benchmark.sh 50 5000 18080
# 50 concurrent users, 5000 total requests, port 18080
```

## Interpreting Results

### Key Metrics to Monitor
1. **Requests per second**: Throughput measurement
2. **Time per request**: Average latency
3. **Transfer rate**: Network throughput
4. **Failed requests**: Error rate should be 0%
5. **Connection times**: Connect, processing, waiting, total

### Example Output Analysis
```
Concurrency Level:      100
Time taken for tests:   1.234 seconds
Complete requests:      10000
Failed requests:        0
Requests per second:    8100.37 [#/sec] (mean)
Time per request:       12.340 [ms] (mean)
Time per request:       0.123 [ms] (mean, across all concurrent requests)
Transfer rate:          645.45 [Kbytes/sec] received
```

### Performance Bottlenecks
1. **CPU Bound**: High CPU usage indicates computation limits
2. **Memory Bound**: Increasing memory usage with load
3. **I/O Bound**: Disk or network limitations
4. **Connection Limits**: File descriptor or connection pool limits

## Advanced Benchmarking

### Stress Testing
```bash
# Extreme load test
./benchmarks/benchmark.sh 1000 100000 18080
```

### Long-running Tests
```bash
# 30-second test with 50 concurrent users
ab -n 1000000 -c 50 -t 30 http://localhost:18080/health
```

### Comparing Configurations
1. Run benchmarks with different server configurations
2. Compare performance before/after optimizations
3. Test with different payload sizes and endpoint combinations

## Troubleshooting

### Common Issues
1. **Port already in use**: Change port in script or kill existing process
2. **Apache Benchmark not found**: Install apache2-utils package
3. **Server not starting**: Check logs and ensure binary is built
4. **High error rate**: Reduce concurrency or check server resources

### Debug Mode
```bash
# Run with verbose output
DEBUG=1 ./benchmarks/benchmark.sh
```

## Best Practices

1. **Warm-up**: Run a small test before full benchmark
2. **Multiple Runs**: Average results from 3+ runs
3. **System Monitoring**: Monitor CPU, memory, and network during tests
4. **Baseline**: Establish performance baseline for comparison
5. **Documentation**: Record test conditions and results

## Integration with CI/CD

Add benchmark tests to your CI pipeline:
```yaml
# Example GitHub Actions workflow
jobs:
  benchmark:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: sudo apt-get install -y apache2-utils
      - run: make build
      - run: make benchmark-health
      - run: make benchmark-users
```

## Next Steps

1. **Automated Performance Regression Testing**
2. **Load Testing with Distributed Tools** (wrk, vegeta, k6)
3. **Real-world Scenario Simulation**
4. **Comparative Analysis** with other mock servers
5. **Resource Usage Profiling** under sustained load
