use std::env;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub addr: String,
    pub http_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub name: String,
    pub addr: String,
    pub up: bool,
    pub latency_ms: f64,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliConfig {
    targets: Vec<Target>,
    json_mode: bool,
    serve_addr: Option<String>,
    timeout: Duration,
    show_help: bool,
}

fn is_http_ok_status(status_line: &str) -> bool {
    let mut parts = status_line.split_whitespace();
    let proto = parts.next().unwrap_or("");
    let code = parts.next().unwrap_or("");
    proto.starts_with("HTTP/") && matches!(code, "200" | "204")
}

pub fn probe_target(target: &Target, timeout: Duration) -> ProbeResult {
    let start = Instant::now();
    let sock: SocketAddr = match target
        .addr
        .to_socket_addrs()
        .ok()
        .and_then(|mut it| it.next())
    {
        Some(s) => s,
        None => {
            return ProbeResult {
                name: target.name.clone(),
                addr: target.addr.clone(),
                up: false,
                latency_ms: 0.0,
                detail: "dns_error".to_string(),
            };
        }
    };

    let mut stream = match TcpStream::connect_timeout(&sock, timeout) {
        Ok(s) => s,
        Err(e) => {
            return ProbeResult {
                name: target.name.clone(),
                addr: target.addr.clone(),
                up: false,
                latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                detail: format!("tcp_err:{}", e.kind()),
            };
        }
    };

    if let Some(path) = &target.http_path {
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            target.addr
        );
        if stream.write_all(req.as_bytes()).is_err() {
            return ProbeResult {
                name: target.name.clone(),
                addr: target.addr.clone(),
                up: false,
                latency_ms: start.elapsed().as_secs_f64() * 1000.0,
                detail: "http_write_err".to_string(),
            };
        }
        let mut buf = [0u8; 256];
        let n = stream.read(&mut buf).unwrap_or(0);
        let status_line = String::from_utf8_lossy(&buf[..n])
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let ok = is_http_ok_status(&status_line);
        return ProbeResult {
            name: target.name.clone(),
            addr: target.addr.clone(),
            up: ok,
            latency_ms: start.elapsed().as_secs_f64() * 1000.0,
            detail: if status_line.is_empty() {
                "empty_http".to_string()
            } else {
                status_line
            },
        };
    }

    ProbeResult {
        name: target.name.clone(),
        addr: target.addr.clone(),
        up: true,
        latency_ms: start.elapsed().as_secs_f64() * 1000.0,
        detail: "tcp_ok".to_string(),
    }
}

pub fn probe_all(targets: &[Target], timeout: Duration) -> Vec<ProbeResult> {
    let mut handles = Vec::with_capacity(targets.len());
    for t in targets {
        let tc = t.clone();
        handles.push((
            t.name.clone(),
            t.addr.clone(),
            thread::spawn(move || probe_target(&tc, timeout)),
        ));
    }
    handles
        .into_iter()
        .map(|(name, addr, h)| match h.join() {
            Ok(res) => res,
            Err(_) => ProbeResult {
                name,
                addr,
                up: false,
                latency_ms: 0.0,
                detail: "probe_thread_panic".to_string(),
            },
        })
        .collect()
}

fn escape_prom_label(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

pub fn render_prometheus(results: &[ProbeResult]) -> String {
    let mut out = String::from(
        "# HELP fleet_probe_up Whether target endpoint is reachable (1=up, 0=down)\n\
         # TYPE fleet_probe_up gauge\n\
         # HELP fleet_probe_latency_ms Probe round-trip latency in milliseconds\n\
         # TYPE fleet_probe_latency_ms gauge\n",
    );
    for r in results {
        let up = u8::from(r.up);
        let name = escape_prom_label(&r.name);
        let addr = escape_prom_label(&r.addr);
        out.push_str(&format!(
            "fleet_probe_up{{target=\"{name}\",addr=\"{addr}\"}} {up}\n\
             fleet_probe_latency_ms{{target=\"{name}\",addr=\"{addr}\"}} {:.2}\n",
            r.latency_ms
        ));
    }
    out
}

pub fn render_json(results: &[ProbeResult]) -> String {
    let mut out = String::from("{\"results\":[");
    for (i, r) in results.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"name\":\"{}\",\"addr\":\"{}\",\"up\":{},\"latency_ms\":{:.2},\"detail\":\"{}\"}}",
            escape_json_str(&r.name),
            escape_json_str(&r.addr),
            r.up,
            r.latency_ms,
            escape_json_str(&r.detail)
        ));
    }
    out.push_str("]}\n");
    out
}

fn default_targets() -> Vec<Target> {
    vec![
        Target {
            name: "nas-gitea".into(),
            addr: "192.168.0.100:3001".into(),
            http_path: Some("/api/v1/version".into()),
        },
        Target {
            name: "local-hermes".into(),
            addr: "127.0.0.1:8642".into(),
            http_path: Some("/health".into()),
        },
        Target {
            name: "local-helm".into(),
            addr: "127.0.0.1:8787".into(),
            http_path: None,
        },
        Target {
            name: "local-qdrant".into(),
            addr: "127.0.0.1:6333".into(),
            http_path: Some("/healthz".into()),
        },
    ]
}

fn parse_target_spec(spec: &str) -> Option<Target> {
    let (name, rest) = spec.split_once('=')?;
    let name = name.trim();
    let rest = rest.trim();
    if name.is_empty() || rest.is_empty() {
        return None;
    }
    if let Some((addr, path)) = rest.split_once('/') {
        let addr = addr.trim();
        if addr.is_empty() {
            return None;
        }
        Some(Target {
            name: name.to_string(),
            addr: addr.to_string(),
            http_path: Some(format!("/{path}")),
        })
    } else {
        Some(Target {
            name: name.to_string(),
            addr: rest.to_string(),
            http_path: None,
        })
    }
}

fn parse_args(args: &[String]) -> Result<CliConfig, String> {
    let mut targets = Vec::new();
    let mut json_mode = false;
    let mut serve_addr: Option<String> = None;
    let mut timeout = Duration::from_millis(1200);
    let mut show_help = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => show_help = true,
            "--json" => json_mode = true,
            "--target" => {
                let val = args.get(i + 1).ok_or_else(|| {
                    "missing value for --target (expected name=host:port[/path])".to_string()
                })?;
                let parsed = parse_target_spec(val).ok_or_else(|| {
                    format!("invalid --target spec '{val}' (expected name=host:port[/path])")
                })?;
                targets.push(parsed);
                i += 1;
            }
            "--serve" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value for --serve (expected host:port)".to_string())?;
                if val.trim().is_empty() {
                    return Err("empty value for --serve (expected host:port)".to_string());
                }
                serve_addr = Some(val.clone());
                i += 1;
            }
            "--timeout-ms" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value for --timeout-ms".to_string())?;
                let ms: u64 = val.parse().ok().filter(|&v| v > 0).ok_or_else(|| {
                    format!("invalid --timeout-ms '{val}' (expected positive integer)")
                })?;
                timeout = Duration::from_millis(ms);
                i += 1;
            }
            other => {
                return Err(format!("unknown argument '{other}' (use --help for usage)"));
            }
        }
        i += 1;
    }

    if targets.is_empty() {
        targets = default_targets();
    }

    Ok(CliConfig {
        targets,
        json_mode,
        serve_addr,
        timeout,
        show_help,
    })
}

fn usage_text() -> &'static str {
    "Usage: homelab-fleet-probe [OPTIONS]\n\n\
     Options:\n\
       --target <name=host:port[/path]>  Target endpoint to probe (repeatable; omits path for TCP probe)\n\
       --json                            Output one-shot probe results as JSON\n\
       --serve <host:port>               Serve HTTP /metrics (Prometheus) and /healthz (JSON)\n\
       --timeout-ms <ms>                 Per-target connect/read/write timeout in ms (default: 1200)\n\
       -h, --help                        Print this help message\n"
}

fn handle_http_stream(mut stream: TcpStream, targets: &[Target], timeout: Duration) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut buf = [0u8; 512];
    let n = stream.read(&mut buf).unwrap_or(0);
    let first = String::from_utf8_lossy(&buf[..n])
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    let res = probe_all(targets, timeout);
    let (ct, body) = if first.starts_with("GET /metrics") {
        (
            "text/plain; version=0.0.4; charset=utf-8",
            render_prometheus(&res),
        )
    } else {
        ("application/json", render_json(&res))
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn serve_metrics(addr: &str, targets: Arc<Vec<Target>>, timeout: Duration) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr)?;
    eprintln!("[homelab-fleet-probe] serving /metrics and /healthz on http://{addr}");
    for stream in listener.incoming().flatten() {
        handle_http_stream(stream, &targets, timeout);
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let cfg = match parse_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };

    if cfg.show_help {
        print!("{}", usage_text());
        return;
    }

    if let Some(addr) = cfg.serve_addr {
        if let Err(e) = serve_metrics(&addr, Arc::new(cfg.targets), cfg.timeout) {
            eprintln!("serve error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let results = probe_all(&cfg.targets, cfg.timeout);
    if cfg.json_mode {
        print!("{}", render_json(&results));
        return;
    }

    println!(
        "{:<18} {:<22} {:<6} {:>9}  DETAIL",
        "TARGET", "ADDRESS", "STATE", "LATENCY"
    );
    println!("{}", "-".repeat(74));
    for r in &results {
        let state = if r.up { "UP" } else { "DOWN" };
        println!(
            "{:<18} {:<22} {:<6} {:>6.2} ms  {}",
            r.name, r.addr, state, r.latency_ms, r.detail
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_single_http_response(response: &'static [u8]) -> (String, thread::JoinHandle<()>) {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let handle = thread::spawn(move || {
            if let Ok((mut s, _)) = ln.accept() {
                let mut b = [0u8; 256];
                let _ = s.read(&mut b);
                let _ = s.write_all(response);
            }
        });
        (addr, handle)
    }

    #[test]
    fn probes_loopback_http_and_renders_prometheus() {
        let (addr, h) =
            spawn_single_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");

        let targets = vec![Target {
            name: "unit-node".into(),
            addr,
            http_path: Some("/healthz".into()),
        }];
        let res = probe_all(&targets, Duration::from_secs(2));
        h.join().unwrap();
        assert_eq!(res.len(), 1);
        assert!(res[0].up);
        let prom = render_prometheus(&res);
        assert!(prom.contains("fleet_probe_up{target=\"unit-node\""));
    }

    #[test]
    fn probes_http_200_and_204_without_reason_phrase() {
        let (addr200, h1) =
            spawn_single_http_response(b"HTTP/1.1 200\r\nContent-Length: 0\r\n\r\n");
        let (addr204, h2) = spawn_single_http_response(b"HTTP/1.1 204\r\n\r\n");
        let (addr503, h3) = spawn_single_http_response(b"HTTP/1.1 503 Service Unavailable\r\n\r\n");

        let targets = vec![
            Target {
                name: "ok-200".into(),
                addr: addr200,
                http_path: Some("/".into()),
            },
            Target {
                name: "ok-204".into(),
                addr: addr204,
                http_path: Some("/".into()),
            },
            Target {
                name: "err-503".into(),
                addr: addr503,
                http_path: Some("/".into()),
            },
        ];
        let res = probe_all(&targets, Duration::from_secs(2));
        h1.join().unwrap();
        h2.join().unwrap();
        h3.join().unwrap();

        assert!(res[0].up, "HTTP/1.1 200 without reason phrase should be UP");
        assert!(res[1].up, "HTTP/1.1 204 without reason phrase should be UP");
        assert!(!res[2].up, "HTTP/1.1 503 should be DOWN");
    }

    #[test]
    fn probes_raw_tcp_target() {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let h = thread::spawn(move || {
            let _ = ln.accept();
        });

        let res = probe_target(
            &Target {
                name: "tcp-only".into(),
                addr,
                http_path: None,
            },
            Duration::from_secs(2),
        );
        h.join().unwrap();
        assert!(res.up);
        assert_eq!(res.detail, "tcp_ok");
    }

    #[test]
    fn parse_target_spec_validates_inputs() {
        let http = parse_target_spec("gitea=192.168.0.100:3001/api/v1/version").unwrap();
        assert_eq!(http.name, "gitea");
        assert_eq!(http.addr, "192.168.0.100:3001");
        assert_eq!(http.http_path.as_deref(), Some("/api/v1/version"));

        let tcp = parse_target_spec("helm=127.0.0.1:8787").unwrap();
        assert_eq!(tcp.name, "helm");
        assert_eq!(tcp.addr, "127.0.0.1:8787");
        assert_eq!(tcp.http_path, None);

        assert!(parse_target_spec("missing-equals").is_none());
        assert!(parse_target_spec("=127.0.0.1:80").is_none());
        assert!(parse_target_spec("empty-addr=").is_none());
        assert!(parse_target_spec("empty-host=/health").is_none());
    }

    #[test]
    fn escapes_prometheus_labels_and_json_fields() {
        let results = vec![ProbeResult {
            name: "node\"a\\b\nc".into(),
            addr: "127.0.0.1:8080".into(),
            up: false,
            latency_ms: 1.5,
            detail: "bad \"quote\" \\ slash\nline".into(),
        }];

        let prom = render_prometheus(&results);
        assert!(prom.contains("target=\"node\\\"a\\\\b\\nc\""));
        assert!(!prom.contains("target=\"node\"a"));

        let json = render_json(&results);
        assert!(json.contains("\"name\":\"node\\\"a\\\\b\\nc\""));
        assert!(json.contains("\"detail\":\"bad \\\"quote\\\" \\\\ slash\\nline\""));
    }

    #[test]
    fn parse_args_handles_valid_and_invalid_flags() {
        let args: Vec<String> = vec![
            "--json".into(),
            "--timeout-ms".into(),
            "500".into(),
            "--target".into(),
            "api=127.0.0.1:8080/health".into(),
        ];
        let cfg = parse_args(&args).unwrap();
        assert!(cfg.json_mode);
        assert_eq!(cfg.timeout, Duration::from_millis(500));
        assert_eq!(cfg.targets.len(), 1);
        assert_eq!(cfg.targets[0].name, "api");

        assert!(parse_args(&["--unknown".into()]).is_err());
        assert!(parse_args(&["--target".into()]).is_err());
        assert!(parse_args(&["--target".into(), "badspec".into()]).is_err());
        assert!(parse_args(&["--timeout-ms".into(), "0".into()]).is_err());
        assert!(parse_args(&["--serve".into()]).is_err());
    }

    #[test]
    fn http_server_serves_metrics_and_healthz() {
        let (target_addr, th) =
            spawn_single_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        let server_ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let server_addr = server_ln.local_addr().unwrap();

        let targets = vec![Target {
            name: "svc".into(),
            addr: target_addr,
            http_path: Some("/health".into()),
        }];

        let sh = thread::spawn(move || {
            let (stream, _) = server_ln.accept().unwrap();
            handle_http_stream(stream, &targets, Duration::from_secs(2));
        });

        let mut client = TcpStream::connect(server_addr).unwrap();
        client
            .write_all(b"GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();

        sh.join().unwrap();
        th.join().unwrap();

        assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(resp.contains("text/plain; version=0.0.4"));
        assert!(resp.contains("fleet_probe_up{target=\"svc\""));
    }
}
