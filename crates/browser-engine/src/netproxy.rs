// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore, watch};
use url::Url;

const DIAL_TIMEOUT: Duration = Duration::from_secs(20);
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONNS: usize = 256;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Upstream {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

impl Upstream {
    pub fn is_http_family(&self) -> bool {
        self.scheme == "http" || self.scheme == "https"
    }

    pub fn addr(&self) -> String {
        if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn redacted(&self) -> String {
        let user = if self.username.is_empty() {
            String::new()
        } else {
            format!("{}@", self.username)
        };
        format!("{}://{}{}", self.scheme, user, self.addr())
    }

    pub fn to_url_string(&self) -> String {
        let mut u = Url::parse(&format!("{}://{}", self.scheme, self.addr()))
            .unwrap_or_else(|_| Url::parse("http://127.0.0.1:1").unwrap());
        if !self.username.is_empty() || !self.password.is_empty() {
            let _ = u.set_username(&self.username);
            let _ = u.set_password(Some(&self.password));
        }
        u.to_string()
    }

    pub fn basic_auth(&self) -> Option<String> {
        if self.username.is_empty() && self.password.is_empty() {
            return None;
        }
        let raw = format!("{}:{}", self.username, self.password);
        Some(format!("Basic {}", BASE64.encode(raw.as_bytes())))
    }

    pub async fn dial_tunnel(&self, target: &str) -> Result<TcpStream, String> {
        tokio::time::timeout(DIAL_TIMEOUT, self.dial_tunnel_inner(target))
            .await
            .map_err(|_| format!("dial upstream {}: timeout", self.addr()))?
    }

    async fn dial_tunnel_inner(&self, target: &str) -> Result<TcpStream, String> {
        match self.scheme.as_str() {
            "socks5" => dial_socks5(self, target).await,
            "http" => dial_http_connect(self, target).await,
            "direct" | "" => TcpStream::connect(target)
                .await
                .map_err(|e| format!("dial {target}: {e}")),
            other => Err(format!("unsupported proxy scheme {other:?}")),
        }
    }
}

async fn dial_http_connect(up: &Upstream, target: &str) -> Result<TcpStream, String> {
    let mut stream = TcpStream::connect(up.addr())
        .await
        .map_err(|e| format!("connect upstream {}: {e}", up.addr()))?;
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(auth) = up.basic_auth() {
        req.push_str(&format!("Proxy-Authorization: {auth}\r\n"));
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("write CONNECT: {e}"))?;

    let mut resp = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while resp.len() < 8192 {
        let n = stream
            .read(&mut byte)
            .await
            .map_err(|e| format!("read CONNECT response: {e}"))?;
        if n == 0 {
            return Err("upstream closed during CONNECT".into());
        }
        resp.push(byte[0]);
        if resp.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let header = String::from_utf8_lossy(&resp);
    let status_line = header.lines().next().unwrap_or_default();
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if code == 407 || code == 401 {
        return Err("upstream proxy rejected the credentials (407)".into());
    }
    if code != 200 {
        return Err(format!("upstream CONNECT {target}: {status_line}"));
    }
    Ok(stream)
}

async fn dial_socks5(up: &Upstream, target: &str) -> Result<TcpStream, String> {
    let mut stream = TcpStream::connect(up.addr())
        .await
        .map_err(|e| format!("connect socks5 {}: {e}", up.addr()))?;
    let has_auth = !up.username.is_empty() || !up.password.is_empty();
    let greet: &[u8] = if has_auth { &[5, 2, 0, 2] } else { &[5, 1, 0] };
    stream
        .write_all(greet)
        .await
        .map_err(|e| format!("socks5 greet: {e}"))?;
    let mut sel = [0u8; 2];
    stream
        .read_exact(&mut sel)
        .await
        .map_err(|e| format!("socks5 method: {e}"))?;
    if sel[0] != 5 {
        return Err("socks5: invalid version".into());
    }
    match sel[1] {
        0 => {}
        2 => {
            let u = up.username.as_bytes();
            let p = up.password.as_bytes();
            if u.len() > 255 || p.len() > 255 {
                return Err("socks5: credentials too long".into());
            }
            let mut auth_msg = Vec::with_capacity(3 + u.len() + p.len());
            auth_msg.push(1);
            auth_msg.push(u.len() as u8);
            auth_msg.extend_from_slice(u);
            auth_msg.push(p.len() as u8);
            auth_msg.extend_from_slice(p);
            stream
                .write_all(&auth_msg)
                .await
                .map_err(|e| format!("socks5 auth write: {e}"))?;
            let mut ar = [0u8; 2];
            stream
                .read_exact(&mut ar)
                .await
                .map_err(|e| format!("socks5 auth read: {e}"))?;
            if ar[1] != 0 {
                return Err("upstream proxy rejected the credentials (407)".into());
            }
        }
        _ => return Err("socks5: no acceptable auth method".into()),
    }

    let (host, port) = split_host_port(target)?;
    let mut req = Vec::with_capacity(32);
    req.extend_from_slice(&[5, 1, 0]);
    if let Ok(ip) = host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                req.push(1);
                req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                req.push(4);
                req.extend_from_slice(&v6.octets());
            }
        }
    } else {
        let hb = host.as_bytes();
        if hb.len() > 255 {
            return Err("socks5: hostname too long".into());
        }
        req.push(3);
        req.push(hb.len() as u8);
        req.extend_from_slice(hb);
    }
    req.extend_from_slice(&port.to_be_bytes());
    stream
        .write_all(&req)
        .await
        .map_err(|e| format!("socks5 connect write: {e}"))?;

    let mut hdr = [0u8; 4];
    stream
        .read_exact(&mut hdr)
        .await
        .map_err(|e| format!("socks5 reply hdr: {e}"))?;
    if hdr[0] != 5 || hdr[1] != 0 {
        return Err(format!("socks5 connect failed: rep={}", hdr[1]));
    }
    let skip = match hdr[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut n = [0u8; 1];
            stream
                .read_exact(&mut n)
                .await
                .map_err(|e| format!("socks5 reply domain len: {e}"))?;
            (n[0] as usize) + 2
        }
        _ => return Err("socks5: invalid reply atyp".into()),
    };
    let mut discard = vec![0u8; skip];
    stream
        .read_exact(&mut discard)
        .await
        .map_err(|e| format!("socks5 reply tail: {e}"))?;
    Ok(stream)
}

fn split_host_port(target: &str) -> Result<(String, u16), String> {
    if let Some(rest) = target.strip_prefix('[')
        && let Some((host, p)) = rest.split_once("]:")
    {
        let port = p.parse::<u16>().map_err(|_| format!("bad port in {target}"))?;
        return Ok((host.to_string(), port));
    }
    let (host, p) = target
        .rsplit_once(':')
        .ok_or_else(|| format!("missing port in {target}"))?;
    let port = p.parse::<u16>().map_err(|_| format!("bad port in {target}"))?;
    Ok((host.to_string(), port))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedLine {
    pub line: usize,
    #[serde(skip)]
    pub upstream: Upstream,
    #[serde(skip)]
    pub note: String,
    pub display: String,
    pub err: String,
    pub code: String,
}

pub fn normalize_scheme(s: &str) -> Option<&'static str> {
    match s.trim().to_ascii_lowercase().as_str() {
        "http" => Some("http"),
        "https" => Some("https"),
        "socks5" | "socks5h" => Some("socks5"),
        _ => None,
    }
}

pub fn parse_list(text: &str) -> Vec<ParsedLine> {
    let mut out = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match parse_one(line) {
            Ok(up) => {
                let (up, note) = normalize_oxylabs(up);
                let display = up.redacted();
                out.push(ParsedLine {
                    line: i + 1,
                    upstream: up,
                    note,
                    display,
                    err: String::new(),
                    code: String::new(),
                });
            }
            Err((code, msg)) => {
                out.push(ParsedLine {
                    line: i + 1,
                    upstream: Upstream::default(),
                    note: String::new(),
                    display: String::new(),
                    err: msg,
                    code: code.to_string(),
                });
            }
        }
    }
    out
}

fn parse_one(raw: &str) -> Result<Upstream, (&'static str, String)> {
    let mut line = raw.trim();
    let mut scheme = "http";

    if let Some(idx) = line.find("://") {
        let raw_scheme = &line[..idx];
        scheme = normalize_scheme(raw_scheme)
            .ok_or(("scheme", format!("unsupported scheme {raw_scheme:?}")))?;
        let rest = &line[idx + 3..];
        if rest.contains('@') {
            let u = Url::parse(&format!("{scheme}://{rest}"))
                .map_err(|_| ("not_url", "not a proxy URL".into()))?;
            let host = u
                .host_str()
                .ok_or(("host_port", "needs host:port".into()))?;
            let port = u.port().ok_or(("host_port", "needs host:port".into()))?;
            let pass = u.password().unwrap_or_default().to_string();
            return check_up(Upstream {
                scheme: scheme.to_string(),
                host: host.to_string(),
                port,
                username: u.username().to_string(),
                password: pass,
            });
        }
        line = rest;
    } else if let Some(idx) = line.find(':')
        && let Some(norm) = normalize_scheme(&line[..idx])
    {
        scheme = norm;
        line = line[idx + 1..].trim_start_matches("//");
    }

    let mut parts: Vec<&str> = line.split(':').collect();
    if parts.len() == 3 {
        if let Some(norm) = normalize_scheme(parts[2]) {
            scheme = norm;
            parts.truncate(2);
        }
    } else if parts.len() >= 5
        && let Some(norm) = normalize_scheme(parts[parts.len() - 1])
    {
        scheme = norm;
        parts.pop();
    }

    if parts.len() != 2 && parts.len() < 4 {
        return Err(("format", "expected host:port or host:port:user:pass".into()));
    }
    if parts[0].is_empty() {
        return Err(("host_port", "needs host:port".into()));
    }
    let port = parts[1]
        .parse::<u16>()
        .map_err(|_| ("port", format!("bad port {:?}", parts[1])))?;
    let mut up = Upstream {
        scheme: scheme.to_string(),
        host: parts[0].to_string(),
        port,
        username: String::new(),
        password: String::new(),
    };
    if parts.len() >= 4 {
        up.username = parts[2].to_string();
        up.password = parts[3..].join(":");
    }
    check_up(up)
}

fn check_up(up: Upstream) -> Result<Upstream, (&'static str, String)> {
    if up.host.is_empty() || up.port == 0 {
        return Err(("host_port", "bad host or port".into()));
    }
    Ok(up)
}

fn normalize_oxylabs(mut up: Upstream) -> (Upstream, String) {
    if up.username.is_empty() {
        return (up, String::new());
    }
    let raw = up
        .username
        .strip_prefix("user-")
        .unwrap_or(&up.username)
        .to_string();
    let gw = if raw.starts_with("disp_") {
        "disp.oxylabs.io"
    } else if raw.starts_with("isp_") {
        "isp.oxylabs.io"
    } else if raw.starts_with("ddc_") {
        "ddc.oxylabs.io"
    } else {
        ""
    };
    if !gw.is_empty() && (8000..=8999).contains(&up.port) && up.host.parse::<IpAddr>().is_ok() {
        let assigned_ip = up.host.clone();
        up.host = gw.to_string();
        up.username = format!("user-{raw}");
        return (up, assigned_ip);
    }
    let host = up.host.to_ascii_lowercase();
    if host.ends_with(".oxylabs.io")
        && !up.username.starts_with("user-")
        && !up.username.starts_with("customer-")
    {
        if host == "pr.oxylabs.io" {
            up.username = format!("customer-{}", up.username);
        } else {
            up.username = format!("user-{}", up.username);
        }
    }
    (up, String::new())
}

pub fn canonical_zone(tz: &str) -> &str {
    match tz {
        "Asia/Saigon" => "Asia/Ho_Chi_Minh",
        "Asia/Calcutta" => "Asia/Kolkata",
        "Asia/Katmandu" => "Asia/Kathmandu",
        "Asia/Rangoon" => "Asia/Yangon",
        "Asia/Ujung_Pandang" => "Asia/Makassar",
        "Europe/Kiev" => "Europe/Kyiv",
        "America/Buenos_Aires" => "America/Argentina/Buenos_Aires",
        "US/Eastern" => "America/New_York",
        "US/Central" => "America/Chicago",
        "US/Mountain" => "America/Denver",
        "US/Pacific" => "America/Los_Angeles",
        other => other,
    }
}

pub fn normalize_timezone(country: &str, tz: &str) -> String {
    let single = match country.to_ascii_uppercase().as_str() {
        "VN" => Some("Asia/Ho_Chi_Minh"),
        "TH" => Some("Asia/Bangkok"),
        "PH" => Some("Asia/Manila"),
        "SG" => Some("Asia/Singapore"),
        "MY" => Some("Asia/Kuala_Lumpur"),
        "JP" => Some("Asia/Tokyo"),
        "KR" => Some("Asia/Seoul"),
        "TW" => Some("Asia/Taipei"),
        "HK" => Some("Asia/Hong_Kong"),
        "IN" => Some("Asia/Kolkata"),
        "KH" => Some("Asia/Phnom_Penh"),
        "LA" => Some("Asia/Vientiane"),
        "GB" => Some("Europe/London"),
        "IE" => Some("Europe/Dublin"),
        "FR" => Some("Europe/Paris"),
        "DE" => Some("Europe/Berlin"),
        "IT" => Some("Europe/Rome"),
        "NL" => Some("Europe/Amsterdam"),
        "BE" => Some("Europe/Brussels"),
        "PL" => Some("Europe/Warsaw"),
        "SE" => Some("Europe/Stockholm"),
        "NO" => Some("Europe/Oslo"),
        "DK" => Some("Europe/Copenhagen"),
        "FI" => Some("Europe/Helsinki"),
        "CH" => Some("Europe/Zurich"),
        "AT" => Some("Europe/Vienna"),
        "CZ" => Some("Europe/Prague"),
        "UA" => Some("Europe/Kyiv"),
        "TR" => Some("Europe/Istanbul"),
        "AE" => Some("Asia/Dubai"),
        "IL" => Some("Asia/Jerusalem"),
        "SA" => Some("Asia/Riyadh"),
        "NZ" => Some("Pacific/Auckland"),
        "ZA" => Some("Africa/Johannesburg"),
        "NG" => Some("Africa/Lagos"),
        "EG" => Some("Africa/Cairo"),
        _ => None,
    };
    if let Some(z) = single {
        return z.to_string();
    }
    if tz.is_empty() {
        return String::new();
    }
    canonical_zone(tz).to_string()
}

pub struct Relay {
    port: u16,
    stop_tx: watch::Sender<bool>,
}

impl Relay {
    pub async fn start(up: Upstream, port: u16) -> Result<Self, String> {
        let ln = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| format!("bind relay: {e}"))?;
        let bound = ln.local_addr().map_err(|e| e.to_string())?.port();
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let sem = Arc::new(Semaphore::new(MAX_CONNS));

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    res = ln.accept() => {
                        let Ok((stream, addr)) = res else { break };
                        if !addr.ip().is_loopback() {
                            continue;
                        }
                        let Ok(permit) = Arc::clone(&sem).try_acquire_owned() else {
                            continue;
                        };
                        let up_c = up.clone();
                        tokio::spawn(async move {
                            let _p = permit;
                            let _ = handle_http_relay(stream, up_c).await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            port: bound,
            stop_tx,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn close(&self) {
        let _ = self.stop_tx.send(true);
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.close();
    }
}

async fn handle_http_relay(stream: TcpStream, up: Upstream) -> Result<(), String> {
    let mut br = BufReader::new(stream);
    let mut first_line = String::new();
    let n = tokio::time::timeout(HEADER_TIMEOUT, br.read_line(&mut first_line))
        .await
        .map_err(|_| "header timeout".to_string())?
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        let n = br.read_line(&mut line).await.map_err(|e| e.to_string())?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        headers.push(line);
    }

    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let version = parts.next().unwrap_or("HTTP/1.1");

    let mut client = br.into_inner();
    if method.eq_ignore_ascii_case("CONNECT") {
        match up.dial_tunnel(target).await {
            Ok(mut remote) => {
                client
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
            }
            Err(_) => {
                let _ = client
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                    .await;
            }
        }
        return Ok(());
    }

    let (mut remote, forward_line) = if up.is_http_family() {
        let s = TcpStream::connect(up.addr())
            .await
            .map_err(|e| e.to_string())?;
        (s, format!("{method} {target} {version}\r\n"))
    } else {
        let parsed = Url::parse(target).map_err(|e| e.to_string())?;
        let host = parsed.host_str().ok_or("no host")?;
        let port = parsed.port().unwrap_or(80);
        let s = up.dial_tunnel(&format!("{host}:{port}")).await?;
        let pq = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };
        (s, format!("{method} {pq} {version}\r\n"))
    };

    let mut out = forward_line;
    for h in headers {
        let low = h.to_ascii_lowercase();
        if low.starts_with("proxy-authorization:") || low.starts_with("proxy-connection:") {
            continue;
        }
        out.push_str(&h);
    }
    if up.is_http_family()
        && let Some(auth) = up.basic_auth()
    {
        out.push_str(&format!("Proxy-Authorization: {auth}\r\n"));
    }
    out.push_str("\r\n");
    remote
        .write_all(out.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
    Ok(())
}

pub struct SocksRelay {
    port: u16,
    stop_tx: watch::Sender<bool>,
    used: Arc<Notify>,
    used_flag: Arc<AtomicBool>,
}

impl SocksRelay {
    pub async fn start(up: Upstream, port: u16) -> Result<Self, String> {
        let ln = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| format!("bind socks relay: {e}"))?;
        let bound = ln.local_addr().map_err(|e| e.to_string())?.port();
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let used = Arc::new(Notify::new());
        let used_flag = Arc::new(AtomicBool::new(false));
        let u_notify = Arc::clone(&used);
        let u_flag = Arc::clone(&used_flag);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    res = ln.accept() => {
                        let Ok((stream, _)) = res else { break };
                        let up_c = up.clone();
                        let n = Arc::clone(&u_notify);
                        let f = Arc::clone(&u_flag);
                        tokio::spawn(async move {
                            let _ = handle_socks5_relay(stream, up_c, n, f).await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            port: bound,
            stop_tx,
            used,
            used_flag,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub async fn wait_used(&self) {
        if self.used_flag.load(Ordering::SeqCst) {
            return;
        }
        self.used.notified().await;
    }

    pub fn close(&self) {
        let _ = self.stop_tx.send(true);
    }
}

impl Drop for SocksRelay {
    fn drop(&mut self) {
        self.close();
    }
}

async fn handle_socks5_relay(
    mut client: TcpStream,
    up: Upstream,
    used: Arc<Notify>,
    used_flag: Arc<AtomicBool>,
) -> Result<(), String> {
    let mut hdr = [0u8; 2];
    client.read_exact(&mut hdr).await.map_err(|e| e.to_string())?;
    if hdr[0] != 5 {
        return Ok(());
    }
    let mut methods = vec![0u8; hdr[1] as usize];
    client
        .read_exact(&mut methods)
        .await
        .map_err(|e| e.to_string())?;
    if !methods.contains(&0) {
        let _ = client.write_all(&[5, 0xff]).await;
        return Ok(());
    }
    client.write_all(&[5, 0]).await.map_err(|e| e.to_string())?;

    let mut req = [0u8; 4];
    client.read_exact(&mut req).await.map_err(|e| e.to_string())?;
    if req[0] != 5 || req[1] != 1 {
        let _ = client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        return Ok(());
    }
    let host = match req[3] {
        1 => {
            let mut b = [0u8; 4];
            client.read_exact(&mut b).await.map_err(|e| e.to_string())?;
            Ipv4Addr::from(b).to_string()
        }
        4 => {
            let mut b = [0u8; 16];
            client.read_exact(&mut b).await.map_err(|e| e.to_string())?;
            Ipv6Addr::from(b).to_string()
        }
        3 => {
            let mut n = [0u8; 1];
            client.read_exact(&mut n).await.map_err(|e| e.to_string())?;
            let mut b = vec![0u8; n[0] as usize];
            client.read_exact(&mut b).await.map_err(|e| e.to_string())?;
            String::from_utf8_lossy(&b).into_owned()
        }
        _ => {
            let _ = client.write_all(&[5, 8, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            return Ok(());
        }
    };
    let mut pb = [0u8; 2];
    client.read_exact(&mut pb).await.map_err(|e| e.to_string())?;
    let port = u16::from_be_bytes(pb);
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };

    match up.dial_tunnel(&target).await {
        Ok(mut remote) => {
            client
                .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                .await
                .map_err(|e| e.to_string())?;
            used_flag.store(true, Ordering::SeqCst);
            used.notify_waiters();
            let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
        }
        Err(_) => {
            let _ = client.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Exit {
    pub ip: String,
    pub country: String,
    pub city: String,
    pub timezone: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub latency_ms: i64,
    pub rotating: bool,
    pub ipv6: String,
    pub ipv6_timezone: String,
    pub source: String,
}

pub async fn check(up: &Upstream) -> Result<Exit, String> {
    let t0 = Instant::now();
    let proxy = reqwest::Proxy::all(up.to_url_string()).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| e.to_string())?;

    let mut exit = match geo_ipinfo(&client, "https://ipinfo.io/json").await {
        Ok(e) => e,
        Err(e1) => geo_ipwho(&client)
            .await
            .map_err(|e2| format!("geoip through proxy: {e1}; fallback: {e2}"))?,
    };
    exit.latency_ms = t0.elapsed().as_millis() as i64;
    exit.timezone = normalize_timezone(&exit.country, &exit.timezone);

    // Quick rotating check on fresh connection.
    if let Ok(ip2) = get_text(&client, "https://api.ipify.org").await
        && !ip2.is_empty()
        && ip2 != exit.ip
    {
        exit.rotating = true;
    }
    Ok(exit)
}

async fn get_text(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("{url}: {}", resp.status()));
    }
    let text = resp.text().await.map_err(|e| e.to_string())?;
    Ok(text.trim().to_string())
}

async fn geo_ipinfo(client: &reqwest::Client, url: &str) -> Result<Exit, String> {
    #[derive(Deserialize)]
    struct R {
        #[serde(default)]
        ip: String,
        #[serde(default)]
        country: String,
        #[serde(default)]
        city: String,
        #[serde(default)]
        loc: String,
        #[serde(default)]
        timezone: String,
    }
    let body = get_text(client, url).await?;
    let r: R = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    if r.ip.is_empty() {
        return Err("ipinfo: empty answer".into());
    }
    let (mut lat, mut lon) = (None, None);
    if let Some((a, b)) = r.loc.split_once(',')
        && let (Ok(la), Ok(lo)) = (a.parse::<f64>(), b.parse::<f64>())
    {
        lat = Some(la);
        lon = Some(lo);
    }
    Ok(Exit {
        ip: r.ip,
        country: r.country,
        city: r.city,
        timezone: r.timezone,
        lat,
        lon,
        source: "ipinfo".into(),
        ..Default::default()
    })
}

async fn geo_ipwho(client: &reqwest::Client) -> Result<Exit, String> {
    #[derive(Default, Deserialize)]
    struct Tz {
        #[serde(default)]
        id: String,
    }
    #[derive(Deserialize)]
    struct R {
        #[serde(default)]
        ip: String,
        #[serde(default)]
        success: bool,
        #[serde(default)]
        country_code: String,
        #[serde(default)]
        city: String,
        #[serde(default)]
        latitude: f64,
        #[serde(default)]
        longitude: f64,
        #[serde(default)]
        timezone: Tz,
    }
    let body = get_text(client, "https://ipwho.is/").await?;
    let r: R = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    if !r.success || r.ip.is_empty() {
        return Err("ipwho.is: lookup failed".into());
    }
    Ok(Exit {
        ip: r.ip,
        country: r.country_code,
        city: r.city,
        timezone: r.timezone.id,
        lat: Some(r.latitude),
        lon: Some(r.longitude),
        source: "ipwho.is".into(),
        ..Default::default()
    })
}

#[allow(dead_code)]
fn _is_loopback_addr(a: SocketAddr) -> bool {
    a.ip().is_loopback()
}
