//! Loopback HTTP test harness for cloud HTTP tests (blocking sockets on threads,
//! accepted sockets explicitly set to blocking mode, channel-barrier hold support).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Debug, Clone)]
pub(crate) struct CapturedHttpRequest {
    pub method: String,
    pub target: String,
    pub path: String,
    pub query: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl CapturedHttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

struct SsePhase {
    first: Vec<u8>,
    second: Vec<u8>,
    gate: Option<mpsc::Receiver<()>>,
}

pub(crate) struct TestReply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    hold: Option<mpsc::Receiver<()>>,
    sse_phase: Option<SsePhase>,
}

impl TestReply {
    pub fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.as_bytes().to_vec(),
            hold: None,
            sse_phase: None,
        }
    }

    pub fn text(status: u16, content_type: &str, body: &str) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".to_string(), content_type.to_string())],
            body: body.as_bytes().to_vec(),
            hold: None,
            sse_phase: None,
        }
    }

    pub fn redirect(status: u16, location: &str) -> Self {
        Self {
            status,
            headers: vec![("Location".to_string(), location.to_string())],
            body: Vec::new(),
            hold: None,
            sse_phase: None,
        }
    }

    pub fn held(mut self, release: mpsc::Receiver<()>) -> Self {
        self.hold = Some(release);
        self
    }

    pub fn sse_two_phase(first: &str, second: &str, gate: Option<mpsc::Receiver<()>>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: Vec::new(),
            hold: None,
            sse_phase: Some(SsePhase {
                first: first.as_bytes().to_vec(),
                second: second.as_bytes().to_vec(),
                gate,
            }),
        }
    }
}

pub(crate) struct LoopbackServer {
    pub base_url: String,
    pub addr: SocketAddr,
    requests: Arc<Mutex<Vec<CapturedHttpRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    workers: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl LoopbackServer {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&CapturedHttpRequest) -> TestReply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind: {e}"));
        listener
            .set_nonblocking(false)
            .unwrap_or_else(|e| panic!("listener blocking: {e}"));
        let addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("local_addr: {e}"));
        let requests: Arc<Mutex<Vec<CapturedHttpRequest>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let workers: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
        let h = Arc::new(handler);
        let rc = Arc::clone(&requests);
        let sc = Arc::clone(&stop);
        let wc = Arc::clone(&workers);
        // bgv-allow(raw-thread-spawn): test-only loopback HTTP server uses blocking std sockets so blocking request parsing never stalls tokio test workers
        let handle = thread::spawn(move || {
            while let Ok((stream, _)) = listener.accept() {
                if sc.load(Ordering::SeqCst) {
                    break;
                }
                let r = Arc::clone(&rc);
                let s = Arc::clone(&sc);
                let hh = Arc::clone(&h);
                // bgv-allow(raw-thread-spawn): each blocking loopback TCP connection runs on its own OS thread with read timeout for deterministic teardown
                let j = thread::spawn(move || serve_one(stream, &r, &s, &*hh));
                if let Ok(mut g) = wc.lock() {
                    g.push(j);
                }
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{}", addr.port()),
            addr,
            requests,
            stop,
            handle: Some(handle),
            workers,
        }
    }

    pub fn url(&self, suffix: &str) -> String {
        format!("{}{}", self.base_url, suffix)
    }

    pub fn snapshot(&self) -> Vec<CapturedHttpRequest> {
        match self.requests.lock() {
            Ok(g) => g.clone(),
            Err(e) => e.into_inner().clone(),
        }
    }

    pub fn count(&self) -> usize {
        self.snapshot().len()
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        if let Ok(mut g) = self.workers.lock() {
            for w in g.drain(..) {
                let _ = w.join();
            }
        }
    }
}

fn serve_one<F>(
    mut stream: TcpStream,
    requests: &Arc<Mutex<Vec<CapturedHttpRequest>>>,
    stop: &Arc<AtomicBool>,
    handler: &F,
) where
    F: Fn(&CapturedHttpRequest) -> TestReply,
{
    let _ = stream.set_nonblocking(false);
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
    let (path, query) = match target.find('?') {
        Some(i) => (target[..i].to_string(), target[i + 1..].to_string()),
        None => (target.clone(), String::new()),
    };
    let req = CapturedHttpRequest {
        method,
        target,
        path,
        query,
        headers,
        body: bb,
    };
    let reply = handler(&req);
    if let Ok(mut g) = requests.lock() {
        g.push(req);
    }
    if let Some(phase) = reply.sse_phase {
        let total_len = phase.first.len().saturating_add(phase.second.len());
        let hout = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {total_len}\r\nConnection: close\r\nContent-Type: text/event-stream\r\n\r\n"
        );
        let _ = stream.write_all(hout.as_bytes());
        let _ = stream.write_all(&phase.first);
        let _ = stream.flush();
        if let Some(gate_rx) = phase.gate {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !stop.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                match gate_rx.recv_timeout(Duration::from_millis(25)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                }
            }
        }
        let _ = stream.write_all(&phase.second);
        let _ = stream.flush();
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return;
    }
    if let Some(rx) = reply.hold {
        while !stop.load(Ordering::SeqCst) {
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        }
    }
    let reason = match reply.status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let mut hout = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    for (k, v) in &reply.headers {
        hout.push_str(&format!("{k}: {v}\r\n"));
    }
    hout.push_str("\r\n");
    let _ = stream.write_all(hout.as_bytes());
    let _ = stream.write_all(&reply.body);
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}
