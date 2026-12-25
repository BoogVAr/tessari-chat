//! Loopback HTTP server and raw HTTP client for `McpManager` tests.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Clone)]
pub struct LHttpReq {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub raw_body: String,
    pub json: Value,
    pub form: BTreeMap<String, String>,
}

pub enum LHttpResp {
    Raw {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    Hang,
}

impl LHttpResp {
    pub fn json(status: u16, v: &Value) -> Self {
        Self::Raw {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: serde_json::to_vec(v).unwrap_or_default(),
        }
    }

    pub fn redirect(location: &str) -> Self {
        Self::Raw {
            status: 302,
            headers: vec![("Location".to_string(), location.to_string())],
            body: Vec::new(),
        }
    }

    pub fn status_only(status: u16) -> Self {
        Self::Raw {
            status,
            headers: vec![],
            body: Vec::new(),
        }
    }
}

fn hex_nibble(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some(u32::from(b - b'0')),
        b'a'..=b'f' => Some(u32::from(b - b'a') + 10),
        b'A'..=b'F' => Some(u32::from(b - b'A') + 10),
        _ => None,
    }
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                let val = (h << 4) | l;
                if let Ok(byte) = u8::try_from(val) {
                    out.push(byte);
                    i += 3;
                    continue;
                }
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn decode_params(encoded: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in encoded.split('&').filter(|s| !s.is_empty()) {
        if let Some(eq) = pair.find('=') {
            map.insert(percent_decode(&pair[..eq]), percent_decode(&pair[eq + 1..]));
        } else {
            map.insert(percent_decode(pair), String::new());
        }
    }
    map
}

pub struct LoopbackHttp {
    pub origin: String,
    pub addr: SocketAddr,
    pub requests: Arc<Mutex<Vec<LHttpReq>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LoopbackHttp {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&LHttpReq) -> LHttpResp + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|e| panic!("bind loopback failed: {e}"));
        listener
            .set_nonblocking(false)
            .unwrap_or_else(|e| panic!("blocking listener: {e}"));
        let addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("local_addr failed: {e}"));
        let requests: Arc<Mutex<Vec<LHttpReq>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let h = Arc::new(handler);
        let rc = Arc::clone(&requests);
        let sc = Arc::clone(&stop);
        let handle = thread::spawn(move || loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    if sc.load(Ordering::SeqCst) {
                        break;
                    }
                    let r = Arc::clone(&rc);
                    let s = Arc::clone(&sc);
                    let hh = Arc::clone(&h);
                    thread::spawn(move || serve_loop_conn(stream, &r, &s, &*hh));
                }
                Err(_) => {
                    if sc.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
        });
        Self {
            origin: format!("http://127.0.0.1:{}", addr.port()),
            addr,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    pub fn url(&self, p: &str) -> String {
        format!("{}{}", self.origin, p)
    }

    pub fn snapshot(&self) -> Vec<LHttpReq> {
        match self.requests.lock() {
            Ok(g) => g.clone(),
            Err(e) => e.into_inner().clone(),
        }
    }

    pub fn count_path(&self, p: &str) -> usize {
        self.snapshot().iter().filter(|r| r.path == p).count()
    }
}

impl Drop for LoopbackHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn serve_loop_conn<F>(
    mut stream: TcpStream,
    requests: &Arc<Mutex<Vec<LHttpReq>>>,
    stop: &Arc<AtomicBool>,
    handler: &F,
) where
    F: Fn(&LHttpReq) -> LHttpResp,
{
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut head = Vec::new();
    let mut b = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 65_536 {
            return;
        }
        match stream.read(&mut b) {
            Ok(1) => head.push(b[0]),
            _ => return,
        }
    }
    let hs = String::from_utf8_lossy(&head).into_owned();
    let mut lines = hs.split("\r\n");
    let first = lines.next().unwrap_or("").to_string();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut headers = BTreeMap::new();
    for l in lines {
        if l.is_empty() {
            continue;
        }
        if let Some(i) = l.find(':') {
            headers.insert(
                l[..i].trim().to_ascii_lowercase(),
                l[i + 1..].trim().to_string(),
            );
        }
    }
    let cl: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut bb = vec![0_u8; cl.min(16 * 1024 * 1024)];
    if !bb.is_empty() && stream.read_exact(&mut bb).is_err() {
        return;
    }
    if method.is_empty() {
        return;
    }
    let (path, qs) = match target.find('?') {
        Some(i) => (target[..i].to_string(), target[i + 1..].to_string()),
        None => (target, String::new()),
    };
    let raw_body = String::from_utf8_lossy(&bb).into_owned();
    let form = if headers
        .get("content-type")
        .map(|c| c.starts_with("application/x-www-form-urlencoded"))
        .unwrap_or(false)
    {
        decode_params(&raw_body)
    } else {
        BTreeMap::new()
    };
    let req = LHttpReq {
        method: method.clone(),
        path,
        query: decode_params(&qs),
        headers,
        json: serde_json::from_slice(&bb).unwrap_or(Value::Null),
        raw_body,
        form,
    };
    let reply = handler(&req);
    if let Ok(mut g) = requests.lock() {
        g.push(req);
    }
    match reply {
        LHttpResp::Raw {
            status,
            headers: extra,
            body,
        } => {
            let mut hout = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in extra {
                hout.push_str(&format!("{k}: {v}\r\n"));
            }
            hout.push_str("\r\n");
            let _ = stream.write_all(hout.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
        LHttpResp::Hang => {
            let start = std::time::Instant::now();
            while !stop.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(5) {
                thread::park_timeout(Duration::from_millis(25));
            }
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// Minimal async HTTP/1.1 client over loopback (no extra crate deps in `app` tests; no redirects followed).
pub async fn raw_http(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &str,
    budget: Duration,
) -> (u16, BTreeMap<String, String>, String) {
    let fut = async {
        let rest = url.strip_prefix("http://").unwrap_or(url);
        let (host_port, path_q) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match host_port.rfind(':') {
            Some(i) => (
                host_port[..i].to_string(),
                host_port[i + 1..].parse::<u16>().unwrap_or(80),
            ),
            None => (host_port.to_string(), 80),
        };
        let mut stream = tokio::net::TcpStream::connect((host.as_str(), port))
            .await
            .map_err(|_| ())?;
        let mut head = format!("{method} {path_q} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).await.map_err(|_| ())?;
        stream.write_all(body.as_bytes()).await.map_err(|_| ())?;
        stream.flush().await.map_err(|_| ())?;
        let mut all = Vec::new();
        stream.read_to_end(&mut all).await.map_err(|_| ())?;
        let text = String::from_utf8_lossy(&all).into_owned();
        let (hpart, bpart) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
        let mut lines = hpart.split("\r\n");
        let status = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let mut rh = BTreeMap::new();
        for l in lines {
            if let Some(i) = l.find(':') {
                rh.insert(
                    l[..i].trim().to_ascii_lowercase(),
                    l[i + 1..].trim().to_string(),
                );
            }
        }
        Ok::<_, ()>((status, rh, bpart.to_string()))
    };
    match tokio::time::timeout(budget, fut).await {
        Ok(Ok(v)) => v,
        _ => (0, BTreeMap::new(), String::new()),
    }
}
