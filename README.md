# homelab-fleet-probe

[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

Zero-dependency **Rust 2021** concurrent Homelab, RF-Node & Gitea fleet health probe + Prometheus `/metrics` exporter.

## Quickstart

```bash
# Run unit tests
cargo test

# Build tiny LTO binary
cargo build --release

# One-shot live probe across your Homelab fleet
./target/release/homelab-fleet-probe

# Probe custom RF / Pico / NAS endpoints as JSON
./target/release/homelab-fleet-probe --json \
  --target gitea=192.168.0.100:3001/api/v1/version \
  --target rf-sweeper=127.0.0.1:8088/healthz

# Serve unified Prometheus /metrics on :9115
./target/release/homelab-fleet-probe --serve 0.0.0.0:9115
```
