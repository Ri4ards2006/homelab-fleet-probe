[English](README.md) | 简体中文

# homelab-fleet-probe

[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](Cargo.toml)

零第三方依赖的 **Rust 2021** 并发探针与 Prometheus `/metrics` 指标暴露器，面向 Homelab、RF 节点与自建 Gitea 服务集群的轻量健康检查。

## 架构设计

`homelab-fleet-probe` 完全基于 Rust 标准库（`std`）实现，不引入任何外部 crate。Release 构建开启 LTO 与体积优化（`opt-level = "z"`、`codegen-units = 1`、`strip = true`），产出的单文件二进制体积极小，适合部署在低配节点、NAS 或 K3s 集群中。

- **零外部依赖**：无需拉取 `crates.io` 依赖树，内网或离线环境下可直接编译。
- **并发探测**：按目标数量派生工作线程并发执行探测，每个目标独立应用连接与读写超时。
- **TCP 与 HTTP 双模式**：`name=host:port` 执行纯 TCP 连通性检查，`name=host:port/path` 发送 HTTP `GET` 请求并校验状态码为 `200` 或 `204`。
- **双端点 HTTP 服务**：通过 `--serve` 启动常驻服务，`/metrics` 输出标准 Prometheus 文本格式，`/healthz` 返回 JSON 诊断结果。

## 依赖环境

- Rust 2021 工具链（`rustc` 与 `cargo`）。
- **国内环境提示**：由于项目本身零第三方 crate 依赖，安装好 Rust 工具链后可直接离线执行 `cargo build --release`，无需配置 `crates.io` 镜像源；若首次安装工具链，可按需通过 `RUSTUP_DIST_SERVER` 与 `RUSTUP_UPDATE_ROOT` 使用国内镜像加速 `rustup`。

## 快速开始

```bash
# 运行单元测试
cargo test

# 编译开启 LTO 的轻量 Release 二进制
cargo build --release

# 使用内置默认目标执行一次性探测（终端表格输出）
./target/release/homelab-fleet-probe

# 自定义探测 RF / Pico / NAS 节点，输出 JSON 并指定 1500 ms 超时
./target/release/homelab-fleet-probe --json --timeout-ms 1500 \
  --target gitea=192.168.0.100:3001/api/v1/version \
  --target rf-sweeper=127.0.0.1:8088/healthz

# 在 :9115 启动 Prometheus /metrics 与 /healthz HTTP 服务
./target/release/homelab-fleet-probe --serve 0.0.0.0:9115
```

## CLI 参数说明

| 参数 | 说明 | 默认值 |
| --- | --- | --- |
| `--target <name=host:port[/path]>` | 指定探测目标（可重复传入）。省略 `/path` 时执行 TCP 探测；包含 `/path` 时执行 HTTP `GET` 探测并检查 `200`/`204`。 | 内置默认目标列表 |
| `--json` | 一次性探测模式下输出 JSON，替代默认终端表格。 | `false` |
| `--serve <host:port>` | 启动 HTTP 服务，在 `/metrics` 暴露 Prometheus 指标，在 `/healthz` 返回 JSON。 | 一次性探测模式 |
| `--timeout-ms <ms>` | 单个目标的 TCP 连接及 HTTP 读写超时时间（正整数，单位毫秒）。 | `1200` |
| `-h`, `--help` | 打印命令行帮助信息并退出（退出码 `0`）。 | — |

传入未知参数、缺失参数值或非法的 `--target` 格式时，程序会向 `stderr` 输出具体错误并以退出码 `2` 终止，避免静默回退到默认目标。

### 内置默认目标

未传入任何 `--target` 参数时，程序默认探测以下端点：

| 目标名称 | 地址 | 探测方式 |
| --- | --- | --- |
| `nas-gitea` | `192.168.0.100:3001` | HTTP `GET /api/v1/version` |
| `local-hermes` | `127.0.0.1:8642` | HTTP `GET /health` |
| `local-helm` | `127.0.0.1:8787` | 纯 TCP |
| `local-qdrant` | `127.0.0.1:6333` | HTTP `GET /healthz` |

## Prometheus 指标与 K3s / Grafana 接入

在 `--serve` 模式下，请求 `GET /metrics` 会返回以下指标（标签值自动按 Prometheus 规范转义）：

- `fleet_probe_up{target="...",addr="..."}`（`gauge`）：目标可达且健康时为 `1`，否则为 `0`。
- `fleet_probe_latency_ms{target="...",addr="..."}`（`gauge`）：单次探测往返耗时（毫秒）。

其他路径（包括 `GET /healthz`）返回 JSON 格式的探测明细。

项目在 `deploy/` 目录下提供了开箱即用的观测清单：

- **K3s / kube-prometheus-stack**：[deploy/k3s/servicemonitor.yaml](deploy/k3s/servicemonitor.yaml) 定义了 `ServiceMonitor`，每 `15s` 抓取一次 `metrics` 端口的 `/metrics`（`scrapeTimeout: 5s`）。
- **Grafana 仪表盘**：直接导入 [deploy/grafana/fleet-dashboard.json](deploy/grafana/fleet-dashboard.json)，内置 *Endpoints Up* 状态面板与 *Probe Latency (ms)* 时序折线图。

## 常见问题排查

- **HTTP 节点返回 `DOWN`**：确认服务端返回的是 `200` 或 `204` 状态行（支持省略 reason phrase 的 `HTTP/1.1 200`）；若目标仅支持 HTTPS/TLS，请改用不带 `/path` 的 TCP 探测或在前端反向代理提供 HTTP 健康检查端点。
- **高延迟链路频繁超时**：默认单目标超时为 `1200` ms，跨子网或低功耗 RF 节点可通过 `--timeout-ms 3000` 适当放宽；若配合 K3s `ServiceMonitor` 使用，请确保 `--timeout-ms` 小于 `scrapeTimeout`（默认 `5s`）。
