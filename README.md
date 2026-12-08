English | [简体中文](README.zh-CN.md)

# homelab-fleet-probe

[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](Cargo.toml)

Zero-dependency **Rust 2021** concurrent Homelab, RF-node, and Gitea fleet health probe + Prometheus `/metrics` exporter.

## Overview

`homelab-fleet-probe` uses only the Rust standard library (`std`) to concurrently probe TCP and HTTP endpoints across a homelab fleet. It compiles with LTO (`opt-level = "z"`, `strip = true`) into a single tiny static-friendly binary that can run as a one-shot CLI check (table or JSON) or as a lightweight Prometheus exporter.

- **Zero external crates**: offline-friendly builds with no dependency tree to audit.
- **Concurrent probing**: spawns a worker thread per target with configurable per-target connect/read/write timeouts.
- **TCP + HTTP checks**: probes raw TCP reachability (`name=host:port`) or HTTP `200`/`204` status lines (`name=host:port/path`).
- **Dual HTTP endpoints**: `--serve` exposes Prometheus exposition format on `/metrics` and JSON probe status on `/healthz`.

## Quickstart

```bash
# Run unit tests
cargo test

# Build tiny LTO binary
cargo build --release

# One-shot live probe across default Homelab targets (table output)
./target/release/homelab-fleet-probe

# Probe custom RF / Pico / NAS endpoints as JSON with a 1500 ms timeout
./target/release/homelab-fleet-probe --json --timeout-ms 1500 \
  --target gitea=192.168.0.100:3001/api/v1/version \
  --target rf-sweeper=127.0.0.1:8088/healthz

# Serve unified Prometheus /metrics and JSON /healthz on :9115
./target/release/homelab-fleet-probe --serve 0.0.0.0:9115
```

## CLI Options

| Flag | Description | Default |
| --- | --- | --- |
| `--target <name=host:port[/path]>` | Target endpoint to probe (repeatable). Omit `/path` for a raw TCP check; include `/path` for an HTTP `GET` check expecting `200` or `204`. | Built-in default targets |
| `--json` | Emit one-shot probe results as JSON instead of an ASCII table. | `false` |
| `--serve <host:port>` | Start the HTTP server serving `/metrics` (Prometheus) and `/healthz` (JSON). | One-shot mode |
| `--timeout-ms <ms>` | Positive integer timeout (ms) applied to TCP connect and HTTP read/write per target. | `1200` |
| `-h`, `--help` | Print CLI usage and exit `0`. | — |

Invalid flags, missing option values, or malformed `--target` specs exit with status `2` and an error message on `stderr`.

### Default Targets

When no `--target` flags are provided, the probe checks:

| Target | Address | Check |
| --- | --- | --- |
| `nas-gitea` | `192.168.0.100:3001` | HTTP `GET /api/v1/version` |
| `local-hermes` | `127.0.0.1:8642` | HTTP `GET /health` |
| `local-helm` | `127.0.0.1:8787` | Raw TCP |
| `local-qdrant` | `127.0.0.1:6333` | HTTP `GET /healthz` |

## Prometheus Metrics & K3s / Grafana Deployment

In `--serve` mode, `GET /metrics` exposes:

- `fleet_probe_up{target="...",addr="..."}` (`gauge`): `1` if reachable/healthy, `0` otherwise.
- `fleet_probe_latency_ms{target="...",addr="..."}` (`gauge`): round-trip probe latency in milliseconds.

Other paths (including `GET /healthz`) return the JSON probe payload.

Ready-to-use observability manifests live under `deploy/`:

- **K3s / kube-prometheus-stack**: [deploy/k3s/servicemonitor.yaml](deploy/k3s/servicemonitor.yaml) scrapes port `metrics` at `/metrics` every `15s` (`scrapeTimeout: 5s`).
- **Grafana**: import [deploy/grafana/fleet-dashboard.json](deploy/grafana/fleet-dashboard.json) for an *Endpoints Up* stat panel and *Probe Latency (ms)* time series.
