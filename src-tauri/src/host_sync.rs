use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

use crate::agy_cli::configure_hidden_command;
use crate::credentials::now_ms;
use crate::models::{RemoteHostSnapshot, TelemetrySummary};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTelemetryEnvelope {
    pub host_name: String,
    pub host_os: String,
    pub fetched_at_ms: i64,
    pub telemetry: TelemetrySummary,
}

#[derive(Clone)]
pub struct HostServerState {
    pub enabled: Arc<AtomicBool>,
    pub port: Arc<Mutex<u16>>,
    pub token: Arc<Mutex<String>>,
    pub latest_telemetry: Arc<Mutex<TelemetrySummary>>,
    pub bound_port: Arc<Mutex<Option<u16>>>,
}

impl HostServerState {
    pub fn new(enabled: bool, port: u16, token: String, telemetry: TelemetrySummary) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(enabled)),
            port: Arc::new(Mutex::new(port)),
            token: Arc::new(Mutex::new(token)),
            latest_telemetry: Arc::new(Mutex::new(telemetry)),
            bound_port: Arc::new(Mutex::new(None)),
        }
    }

    pub fn update_telemetry(&self, telemetry: TelemetrySummary) {
        if let Ok(mut g) = self.latest_telemetry.lock() {
            *g = telemetry;
        }
    }

    pub fn update_config(&self, enabled: bool, port: u16, token: String) {
        self.enabled.store(enabled, Ordering::SeqCst);
        if let Ok(mut p) = self.port.lock() {
            *p = port;
        }
        if let Ok(mut t) = self.token.lock() {
            *t = token;
        }
    }
}

pub fn generate_pairing_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn is_tailscale_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let oct = ip.octets();
    oct[0] == 100 && (64..=127).contains(&oct[1])
}

fn is_rfc1918_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let oct = ip.octets();
    oct[0] == 10
        || (oct[0] == 172 && (16..=31).contains(&oct[1]))
        || (oct[0] == 192 && oct[1] == 168)
}

pub fn sort_ipv4_hints(ips: Vec<String>) -> Vec<String> {
    let mut parsed: Vec<(u8, std::net::Ipv4Addr, String)> = Vec::new();
    for raw in ips {
        let trimmed = raw.trim();
        let Ok(ip) = trimmed.parse::<std::net::Ipv4Addr>() else {
            continue;
        };
        if ip.is_loopback() || ip.is_unspecified() || ip.is_link_local() || ip.is_multicast() {
            continue;
        }
        if parsed.iter().any(|(_, existing, _)| *existing == ip) {
            continue;
        }
        let rank = if is_tailscale_ipv4(ip) {
            0
        } else if is_rfc1918_ipv4(ip) {
            1
        } else {
            2
        };
        parsed.push((rank, ip, ip.to_string()));
    }
    parsed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
    parsed.into_iter().map(|(_, _, s)| s).collect()
}

#[allow(dead_code)]
pub fn extract_ipv4s_from_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in text.split(|c: char| !c.is_ascii_digit() && c != '.') {
        let trimmed = token.trim_matches('.');
        if trimmed.chars().filter(|&c| c == '.').count() != 3 {
            continue;
        }
        if let Ok(ip) = trimmed.parse::<std::net::Ipv4Addr>() {
            if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                let s = ip.to_string();
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
    }
    out
}

fn find_tailscale_binaries() -> Vec<std::path::PathBuf> {
    let mut bins = Vec::new();
    let name = if cfg!(target_os = "windows") {
        "tailscale.exe"
    } else {
        "tailscale"
    };
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(name);
            if p.is_file() && !bins.contains(&p) {
                bins.push(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for p in [
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ] {
            let pb = std::path::PathBuf::from(p);
            if pb.is_file() && !bins.contains(&pb) {
                bins.push(pb);
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        for p in [
            r"C:\Program Files\Tailscale\tailscale.exe",
            r"C:\Program Files (x86)\Tailscale\tailscale.exe",
        ] {
            let pb = std::path::PathBuf::from(p);
            if pb.is_file() && !bins.contains(&pb) {
                bins.push(pb);
            }
        }
    }
    bins
}

pub fn detect_local_ipv4_hints() -> Vec<String> {
    let mut ips: Vec<String> = Vec::new();

    // 1. Tailscale CLI IPv4 across GUI-safe absolute paths (e.g. 100.x.y.z)
    for bin in find_tailscale_binaries() {
        let mut cmd = std::process::Command::new(bin);
        cmd.args(["ip", "-4"]);
        configure_hidden_command(&mut cmd);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    if let Ok(ip) = line.trim().parse::<std::net::Ipv4Addr>() {
                        ips.push(ip.to_string());
                    }
                }
            }
        }
    }

    // 2. OS network interfaces (captures Tailscale utun 100.x + LAN 192.168.x reliably even when GUI PATH omits Homebrew)
    #[cfg(unix)]
    {
        for ifcfg in ["/sbin/ifconfig", "ifconfig"] {
            let mut cmd = std::process::Command::new(ifcfg);
            configure_hidden_command(&mut cmd);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    for line in stdout.lines() {
                        let t = line.trim();
                        if t.starts_with("inet ") {
                            if let Some(tok) = t.split_whitespace().nth(1) {
                                if let Ok(ip) = tok.parse::<std::net::Ipv4Addr>() {
                                    ips.push(ip.to_string());
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new("ipconfig");
        configure_hidden_command(&mut cmd);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    if line.contains("IPv4") || line.contains("Address") {
                        if let Some((_, rhs)) = line.split_once(':') {
                            ips.extend(extract_ipv4s_from_text(rhs));
                        }
                    }
                }
            }
        }
    }

    // 3. Fallback primary route local IPv4 hint
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.is_empty() && ip != "0.0.0.0" {
                    ips.push(ip);
                }
            }
        }
    }

    sort_ipv4_hints(ips)
}

fn host_machine_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("zSD-{}", std::env::consts::OS))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_http_json(stream: &mut TcpStream, status: &str, body: &[u8]) {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle_client(mut stream: TcpStream, state: &HostServerState) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut reader = BufReader::new(&stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let mut auth_header = String::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("authorization") {
                        auth_header = v.trim().to_string();
                    }
                }
            }
        }
    }

    if method != "GET" {
        write_http_json(&mut stream, "405 Method Not Allowed", br#"{"ok":false}"#);
        return;
    }

    let expected_token = state
        .token
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let provided = auth_header
        .strip_prefix("Bearer ")
        .or_else(|| auth_header.strip_prefix("bearer "))
        .unwrap_or("")
        .trim();

    if expected_token.is_empty()
        || !constant_time_eq(expected_token.as_bytes(), provided.as_bytes())
    {
        write_http_json(
            &mut stream,
            "401 Unauthorized",
            br#"{"ok":false,"error":"Invalid pairing token"}"#,
        );
        return;
    }

    match path {
        "/v1/health" => {
            let payload = serde_json::json!({
                "ok": true,
                "hostName": host_machine_name(),
                "hostOs": std::env::consts::OS,
                "ts": now_ms()
            });
            if let Ok(bytes) = serde_json::to_vec(&payload) {
                write_http_json(&mut stream, "200 OK", &bytes);
            }
        }
        "/v1/telemetry" => {
            let telemetry = state
                .latest_telemetry
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let env = RemoteTelemetryEnvelope {
                host_name: host_machine_name(),
                host_os: std::env::consts::OS.to_string(),
                fetched_at_ms: now_ms(),
                telemetry,
            };
            if let Ok(bytes) = serde_json::to_vec(&env) {
                write_http_json(&mut stream, "200 OK", &bytes);
            }
        }
        _ => {
            write_http_json(&mut stream, "404 Not Found", br#"{"ok":false}"#);
        }
    }
}

pub fn spawn_host_server_supervisor(state: HostServerState) {
    std::thread::spawn(move || {
        let mut active_listener: Option<(u16, TcpListener)> = None;

        loop {
            let enabled = state.enabled.load(Ordering::SeqCst);
            let target_port = state.port.lock().map(|g| *g).unwrap_or(39471);

            if !enabled {
                if active_listener.is_some() {
                    active_listener = None;
                    if let Ok(mut b) = state.bound_port.lock() {
                        *b = None;
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }

            let needs_rebind = active_listener
                .as_ref()
                .map(|(p, _)| *p != target_port)
                .unwrap_or(true);

            if needs_rebind {
                active_listener = None;
                let addr = format!("0.0.0.0:{target_port}");
                if let Ok(listener) = TcpListener::bind(&addr) {
                    let _ = listener.set_nonblocking(true);
                    if let Ok(mut b) = state.bound_port.lock() {
                        *b = Some(target_port);
                    }
                    active_listener = Some((target_port, listener));
                } else {
                    std::thread::sleep(Duration::from_millis(1200));
                    continue;
                }
            }

            if let Some((_, ref listener)) = active_listener {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let st = state.clone();
                        std::thread::spawn(move || handle_client(stream, &st));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(120));
                    }
                    Err(_) => {
                        active_listener = None;
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        }
    });
}

pub fn parse_http_url(url: &str) -> Result<(String, u16, String), String> {
    let trimmed = url.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| "URL chỉ hỗ trợ http://<ip>:<port> (Tailscale/LAN) hoặc https://...".to_string())?;
    let (host_port, base_path) = match rest.split_once('/') {
        Some((hp, p)) => (hp, format!("/{}", p.trim_start_matches('/'))),
        None => (rest, String::new()),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => {
            let port_num = p
                .parse::<u16>()
                .map_err(|_| "Port không hợp lệ trong URL Host".to_string())?;
            (h.to_string(), port_num)
        }
        None => (host_port.to_string(), 39471),
    };
    if host.trim().is_empty() {
        return Err("Thiếu địa chỉ IP/Hostname của Host".to_string());
    }
    Ok((host, port, base_path))
}

pub fn fetch_remote_host_snapshot(url: &str, token: &str) -> RemoteHostSnapshot {
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        return RemoteHostSnapshot::default();
    }

    if trimmed_url.starts_with("https://") {
        let endpoint = format!("{}/v1/telemetry", trimmed_url.trim_end_matches('/'));
        let mut cmd = std::process::Command::new("curl");
        cmd.args([
            "-fsSL",
            "-m",
            "4",
            "-H",
            &format!("Authorization: Bearer {}", token.trim()),
            &endpoint,
        ]);
        configure_hidden_command(&mut cmd);
        return match cmd.output() {
            Ok(out) if out.status.success() => parse_remote_envelope_bytes(&out.stdout),
            Ok(out) => RemoteHostSnapshot {
                configured: true,
                connected: false,
                fetched_at_ms: now_ms(),
                error: Some(format!(
                    "HTTPS kết nối lỗi ({})",
                    String::from_utf8_lossy(&out.stderr).trim()
                )),
                ..Default::default()
            },
            Err(e) => RemoteHostSnapshot {
                configured: true,
                connected: false,
                fetched_at_ms: now_ms(),
                error: Some(format!("Lỗi gọi HTTPS: {e}")),
                ..Default::default()
            },
        };
    }

    let (host, port, base_path) = match parse_http_url(trimmed_url) {
        Ok(v) => v,
        Err(e) => {
            return RemoteHostSnapshot {
                configured: true,
                connected: false,
                fetched_at_ms: now_ms(),
                error: Some(e),
                ..Default::default()
            };
        }
    };

    let addr = format!("{host}:{port}");
    let sock_addr: std::net::SocketAddr = match addr.parse() {
        Ok(a) => a,
        Err(_) => match std::net::ToSocketAddrs::to_socket_addrs(&addr.as_str())
            .ok()
            .and_then(|mut it| it.next())
        {
            Some(resolved) => resolved,
            None => {
                return RemoteHostSnapshot {
                    configured: true,
                    connected: false,
                    fetched_at_ms: now_ms(),
                    error: Some(format!("Không phân giải được địa chỉ {addr}")),
                    ..Default::default()
                };
            }
        },
    };

    let mut stream = match TcpStream::connect_timeout(&sock_addr, Duration::from_millis(4000)) {
        Ok(s) => s,
        Err(e) => {
            let lan_hint = match sock_addr.ip() {
                std::net::IpAddr::V4(v4) if is_rfc1918_ipv4(v4) => {
                    " (đây là IP LAN nội bộ — nếu 2 máy khác mạng hãy dùng IP Tailscale 100.x.x.x của máy Host)"
                }
                _ => "",
            };
            return RemoteHostSnapshot {
                configured: true,
                connected: false,
                fetched_at_ms: now_ms(),
                error: Some(format!("Không kết nối được {addr}: {e}{lan_hint}")),
                ..Default::default()
            };
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(5000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(3000)));

    let req_path = if base_path.is_empty() || base_path == "/" {
        "/v1/telemetry".to_string()
    } else {
        format!("{}/v1/telemetry", base_path.trim_end_matches('/'))
    };
    let req = format!(
        "GET {req_path} HTTP/1.1\r\nHost: {host}:{port}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
        token.trim()
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return RemoteHostSnapshot {
            configured: true,
            connected: false,
            fetched_at_ms: now_ms(),
            error: Some("Gửi yêu cầu tới Host thất bại".to_string()),
            ..Default::default()
        };
    }

    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    parse_raw_http_telemetry_response(&raw)
}

fn parse_raw_http_telemetry_response(raw: &[u8]) -> RemoteHostSnapshot {
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n");
    let Some(pos) = sep else {
        return RemoteHostSnapshot {
            configured: true,
            connected: false,
            fetched_at_ms: now_ms(),
            error: Some("Phản hồi HTTP từ Host không hợp lệ".to_string()),
            ..Default::default()
        };
    };
    let head = String::from_utf8_lossy(&raw[..pos]);
    let status_line = head.lines().next().unwrap_or("");
    if status_line.contains("401") {
        return RemoteHostSnapshot {
            configured: true,
            connected: false,
            fetched_at_ms: now_ms(),
            error: Some("Sai Pairing Token (401 Unauthorized)".to_string()),
            ..Default::default()
        };
    }
    if !status_line.contains("200") {
        return RemoteHostSnapshot {
            configured: true,
            connected: false,
            fetched_at_ms: now_ms(),
            error: Some(format!("Host trả về lỗi: {status_line}")),
            ..Default::default()
        };
    }
    parse_remote_envelope_bytes(&raw[pos + 4..])
}

fn parse_remote_envelope_bytes(body: &[u8]) -> RemoteHostSnapshot {
    match serde_json::from_slice::<RemoteTelemetryEnvelope>(body) {
        Ok(env) => RemoteHostSnapshot {
            configured: true,
            connected: true,
            host_name: Some(env.host_name),
            host_os: Some(env.host_os),
            fetched_at_ms: now_ms(),
            error: None,
            telemetry: Some(env.telemetry),
        },
        Err(e) => RemoteHostSnapshot {
            configured: true,
            connected: false,
            fetched_at_ms: now_ms(),
            error: Some(format!("JSON Host không hợp lệ: {e}")),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tailscale_http_url() {
        let (h, p, base) = parse_http_url("http://100.99.204.17:39471/").unwrap();
        assert_eq!(h, "100.99.204.17");
        assert_eq!(p, 39471);
        assert_eq!(base, "");

        let (h2, p2, base2) = parse_http_url("http://100.99.204.17:39471/api/").unwrap();
        assert_eq!(h2, "100.99.204.17");
        assert_eq!(p2, 39471);
        assert_eq!(base2, "/api");
    }

    #[test]
    fn parses_http_telemetry_response_and_rejects_401() {
        let unauth = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\n\r\n{}";
        let s1 = parse_raw_http_telemetry_response(unauth);
        assert!(!s1.connected);
        assert!(s1.error.unwrap().contains("401"));

        let ok = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"hostName\":\"MacM4\",\"hostOs\":\"macos\",\"fetchedAtMs\":123,\"telemetry\":{\"scannedAtMs\":123,\"fiveHourTurns\":1,\"fiveHourInputTokens\":10,\"fiveHourCacheReadTokens\":20,\"fiveHourOutputTokens\":5,\"todayTurns\":1,\"todayInputTokens\":10,\"todayCacheReadTokens\":20,\"todayOutputTokens\":5,\"weekTurns\":1,\"weekInputTokens\":10,\"weekCacheReadTokens\":20,\"weekOutputTokens\":5,\"cacheHitPct\":66.7,\"activeSessions\":0,\"claudeActiveModel\":\"claude-opus-5-5\",\"agyActiveModel\":null,\"models\":[],\"recentSessions\":[]}}";
        let s2 = parse_raw_http_telemetry_response(ok);
        assert!(s2.connected);
        assert_eq!(s2.host_name.as_deref(), Some("MacM4"));
        assert_eq!(
            s2.telemetry.unwrap().claude_active_model.as_deref(),
            Some("claude-opus-5-5")
        );
    }

    #[test]
    fn sorts_tailscale_ips_before_lan_ips() {
        let sorted = sort_ipv4_hints(vec![
            "127.0.0.1".to_string(),
            "192.168.1.2".to_string(),
            "100.99.204.17".to_string(),
            "192.168.1.2".to_string(),
            "169.254.1.5".to_string(),
        ]);
        assert_eq!(sorted, vec!["100.99.204.17", "192.168.1.2"]);
        let extracted = extract_ipv4s_from_text("IPv4 Address. . . : 100.99.204.17 (Preferred)");
        assert_eq!(extracted, vec!["100.99.204.17"]);
    }
}
