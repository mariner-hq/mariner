# OpenTelemetry traces (optional `telemetry` feature)

Mariner can export distributed traces over OTLP/HTTP. The capability is a
**compile-time Cargo feature, off by default**: a normal build neither compiles
nor links any OpenTelemetry crate, and there is no `-telemetry` image variant
to keep in sync. Operators who want traces build the binary themselves (or
from source) with the feature enabled.

The feature is deliberately narrow in this slice: it instruments the HTTP
request path (the request span, W3C `traceparent` propagation, and log
correlation). Database queries and ffmpeg child processes are **not** spanned
yet — see [What is not covered](#what-is-not-covered).

## Build

```sh
cargo build --release -p mariner --features telemetry
```

The default release build (`cargo build --release -p mariner`) has no
OpenTelemetry dependency at all. CI enforces both sides of that with
`scripts/verify/otel-feature-matrix.sh`:

- `cargo check --workspace` (default);
- `cargo tree --workspace -e features` contains no OTel crate;
- `cargo check -p mariner --features telemetry` and the feature-gated tests.

## Configuration

Startup-only: the section is read once at boot, and changing it requires a
restart. On a build **without** the feature the whole `[telemetry]` section is
ignored (there is no runtime switch to hide).

```toml
[telemetry]
enabled = true
otlp_endpoint = "http://127.0.0.1:4318/v1/traces"
service_name = "mariner"
sample_ratio = 1.0
```

| Key | Default | Environment variable | Meaning |
|---|---|---|---|
| `enabled` | `false` | `MARINER_TELEMETRY__ENABLED` | Master switch. When false, no exporter, provider, background thread, or queue exists even in a feature build. |
| `otlp_endpoint` | `http://127.0.0.1:4318/v1/traces` | `MARINER_TELEMETRY__OTLP_ENDPOINT` | Full OTLP/HTTP traces path on the collector. Must start with `http://` or `https://` when enabled. |
| `service_name` | `mariner` | `MARINER_TELEMETRY__SERVICE_NAME` | OpenTelemetry `service.name` resource attribute. Set it per deployment so instances sharing a collector stay distinguishable. |
| `sample_ratio` | `1.0` | `MARINER_TELEMETRY__SAMPLE_RATIO` | Fraction of root traces to sample, `0.0`–`1.0`. Parent-based: an inbound `traceparent` decision always wins. |

Validation: a non-finite or out-of-range `sample_ratio`, an empty/non-URL
endpoint while `enabled = true`, and an empty `service_name` while enabled all
fail config resolution at startup. A disabled section is never validated (an
unused placeholder cannot brick boot).

### Collector endpoint

The endpoint is the standard OTLP/HTTP traces path — for the reference
collector that is port `4318` and `/v1/traces`. A minimal local collector
receiving OTLP/HTTP:

```yaml
# otel-collector.yaml
receivers:
  otlp:
    protocols:
      http:
        endpoint: 0.0.0.0:4318

exporters:
  debug:
    verbosity: detailed

service:
  pipelines:
    traces:
      receivers: [otlp]
      exporters: [debug]
```

Then point Mariner at it with
`MARINER_TELEMETRY__ENABLED=true` and the default endpoint, or set
`otlp_endpoint` to your real collector (Jaeger, Tempo, a vendor gateway, …).

## What is exported

One **server** span per HTTP request:

- span name `METHOD route-template` (e.g. `GET /api/v1/items/:id`);
- `http.method`, `http.route` (the Axum `MatchedPath` template — never the raw
  path), `http.status_code`, `otel.kind = server`;
- `trace_id` / `span_id` as span fields, so the existing structured request
  log lines carry the correlation ids;
- span status `OK` for responses below 500 and `ERROR` for 5xx.

An inbound W3C `traceparent` is extracted and becomes the request span's
remote parent, so a client trace continues into Mariner. Missing or malformed
headers start a new trace. Outbound HTTP calls are not instrumented yet; the
collector's search page can still join traces by trace id.

The request span (and the existing request log line) is created at `info`
level: `log_level = "warn"` or `"error"` filters it out, and with it the
exported trace. Keep the default `info` (or lower) when traces are enabled.

### Privacy and cardinality

Span attributes are limited to the method, the matched route template, the
status code, and trace identifiers. Cookies, Authorization headers, session
ids, share tokens, HLS session ids, query strings, and request bodies are
never recorded. Route templates keep span cardinality bounded — the same
contract the Prometheus metrics enforce.

## Cost when enabled

Only a feature build pays this; the default binary has no OTel dependency and
no exporter or export thread.

Measured on the reference Linux x86-64 build (`cargo build --release -p
mariner`, identical source/toolchain, `strip` applied to a copy for the
stripped row):

| Build | Unstripped | Stripped | Delta (stripped) |
|---|---|---|---|
| default | 46.7 MiB | 35.1 MiB | — |
| `--features telemetry` | 51.9 MiB | 39.3 MiB | **+4.2 MiB (+12%)** |

The delta is the OTLP/protobuf exporter, `tracing-opentelemetry`, the SDK,
and a second reqwest/rustls stack (opentelemetry-otlp pins reqwest 0.13 while
the rest of the server uses 0.12). It is paid only by a feature build. The
feature also costs compile time once: the protobuf/codegen crates and
`aws-lc-sys` are C/CMake builds.

At runtime, an enabled server pays one span per HTTP request plus the batch
processor's serialization on its dedicated thread. There is **no per-request
network I/O** on the request path — spans are queued and exported in batches.
A server built with the feature but `enabled = false` creates no exporter,
thread, or queue; only the in-process span enrichment runs.

Export is bounded by construction:

| Bound | Value | Where |
|---|---|---|
| Buffered spans before dropping | 1024 | `mariner_core::telemetry::BATCH_QUEUE_SIZE` |
| Spans per export request | 256 | `BATCH_EXPORT_SIZE` |
| Export interval | 5 s | `BATCH_SCHEDULED_DELAY` |
| Export timeout | 10 s | `EXPORT_TIMEOUT` |
| Shutdown flush timeout | 5 s | `SHUTDOWN_TIMEOUT` |

A collector that is down therefore costs a bounded queue and dropped spans,
never unbounded memory. Spans are queued only while the process runs; the
provider flushes on graceful shutdown.

## What is not covered

- **Database and ffmpeg span attribution.** SQLx queries and spawned
  `ffmpeg`/`ffprobe` processes are not instrumented; a request span currently
  ends at the HTTP response and does not show its internal DB/probe work as
  child spans.
- **Exemplars / OpenMetrics.** The Prometheus registry stays on the classic
  text exposition; no exemplar linking between traces and metrics.
- **Log/trace collector plumbing.** Traces go to OTLP only; Mariner does not
  export logs over OTLP, and does not replace its stderr/file logging.
- **Outbound propagation.** Inbound `traceparent` is honoured and the server
  span is exported, but outbound provider/CDN calls do not inject
  `traceparent`.
- **Metrics API.** `/api/v1/metrics` is unrelated and always on; it needs no
  feature or configuration.
