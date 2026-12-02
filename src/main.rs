use std::env;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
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

pub fn probe_target(target: &Target, timeout: Duration) -> ProbeResult {
    let start = Instant::now();
    let sock: SocketAddr = match target.addr.to_socket_addrs().ok().and_then(|mut it| it.next()) {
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
        let ok = status_line.contains(" 200 ") || status_line.contains(" 204 ");
        return ProbeResult {
            name: target.name.clone(),
            addr: target.addr.clone(),
            up: ok,
            latency_ms: start.elapsed().as_secs_f64() * 1000.0,
            detail: if status_line.is_empty() { "empty_http".to_string() } else { status_line },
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
        handles.push(thread::spawn(move || probe_target(&tc, timeout)));
    }
    handles
        .into_iter()
        .map(|h| h.join().expect("probe thread panicked"))
        .collect()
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
        out.push_str(&format!(
            "fleet_probe_up{{target=\"{}\",addr=\"{}\"}} {}\n\
             fleet_probe_latency_ms{{target=\"{}\",addr=\"{}\"}} {:.2}\n",
            r.name, r.addr, up, r.name, r.addr, r.latency_ms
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
            r.name,
            r.addr,
            r.up,
            r.latency_ms,
            r.detail.replace('"', "'")
        ));
    }
    out.push_str("]}\n");
    out
}

fn default_targets() -> Vec<Target> {
    vec![
        Target { name: "nas-gitea".into(), addr: "192.168.0.100:3001".into(), http_path: Some("/api/v1/version".into()) },
        Target { name: "local-hermes".into(), addr: "127.0.0.1:8642".into(), http_path: Some("/health".into()) },
        Target { name: "local-helm".into(), addr: "127.0.0.1:8787".into(), http_path: None },
        Target { name: "local-qdrant".into(), addr: "127.0.0.1:6333".into(), http_path: Some("/healthz".into()) },
    ]
}

fn parse_target_spec(spec: &str) -> Option<Target> {
    let (name, rest) = spec.split_once('=')?;
    if let Some((addr, path)) = rest.split_once('/') {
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

fn serve_metrics(addr: &str, targets: Arc<Vec<Target>>, timeout: Duration) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr)?;
    eprintln!("[homelab-fleet-probe] serving /metrics and /healthz on http://{addr}");
    for mut stream in listener.incoming().flatten() {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = [0u8; 512];
        let n = stream.read(&mut buf).unwrap_or(0);
        let first = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
        let res = probe_all(&targets, timeout);
        let (ct, body) = if first.starts_with("GET /metrics") {
            ("text/plain; version=0.0.4; charset=utf-8", render_prometheus(&res))
        } else {
            ("application/json", render_json(&res))
        };
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut targets = Vec::new();
    let mut json_mode = false;
    let mut serve_addr: Option<String> = None;
    let timeout = Duration::from_millis(1200);

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "--target" if i + 1 < args.len() => {
                if let Some(t) = parse_target_spec(&args[i + 1]) {
                    targets.push(t);
                }
                i += 1;
            }
            "--serve" if i + 1 < args.len() => {
                serve_addr = Some(args[i + 1].clone());
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    if targets.is_empty() {
        targets = default_targets();
    }

    if let Some(addr) = serve_addr {
        if let Err(e) = serve_metrics(&addr, Arc::new(targets), timeout) {
            eprintln!("serve error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let results = probe_all(&targets, timeout);
    if json_mode {
        print!("{}", render_json(&results));
        return;
    }

    println!("{:<18} {:<22} {:<6} {:>9}  {}", "TARGET", "ADDRESS", "STATE", "LATENCY", "DETAIL");
    println!("{}", "-".repeat(74));
    for r in &results {
        let state = if r.up { "UP" } else { "DOWN" };
        println!("{:<18} {:<22} {:<6} {:>6.2} ms  {}", r.name, r.addr, state, r.latency_ms, r.detail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_loopback_http_and_renders_prometheus() {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let h = thread::spawn(move || {
            if let Ok((mut s, _)) = ln.accept() {
                let mut b = [0u8; 256];
                let _ = s.read(&mut b);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        });

        let targets = vec![Target {
            name: "unit-node".into(),
            addr: addr.clone(),
            http_path: Some("/healthz".into()),
        }];
        let res = probe_all(&targets, Duration::from_secs(2));
        h.join().unwrap();
        assert_eq!(res.len(), 1);
        assert!(res[0].up);
        let prom = render_prometheus(&res);
        assert!(prom.contains("fleet_probe_up{target=\"unit-node\""));
    }
}
