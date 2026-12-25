//! Loopback HTTP/1.1 fixture server for MCP Streamable HTTP tests (blocking sockets, OS threads).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
}

pub enum FixtureReply {
    Raw {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    SseEvents {
        events: Vec<String>,
        keep_open: bool,
    },
}

pub fn json_reply(status: u16, v: &Value) -> FixtureReply {
    FixtureReply::Raw {
        status,
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: serde_json::to_vec(v).unwrap_or_default(),
    }
}

pub fn json_reply_h(status: u16, extra: Vec<(&str, &str)>, v: &Value) -> FixtureReply {
    let mut headers: Vec<(String, String)> =
        vec![("Content-Type".to_string(), "application/json".to_string())];
    for (k, val) in extra {
        headers.push((k.to_string(), val.to_string()));
    }
    FixtureReply::Raw {
        status,
        headers,
        body: serde_json::to_vec(v).unwrap_or_default(),
    }
}

pub fn rpc_ok(id: u64, result: Value) -> FixtureReply {
    json_reply(200, &json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub fn rpc_err(id: u64, code: i64, message: &str, data: Option<Value>) -> FixtureReply {
    let mut err = json!({"code": code, "message": message});
    if let Some(d) = data {
        err["data"] = d;
    }
    json_reply(200, &json!({"jsonrpc": "2.0", "id": id, "error": err}))
}

pub struct HttpFixture {
    pub url: String,
    pub addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    disconnects: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    accept_handle: Option<JoinHandle<()>>,
}

impl HttpFixture {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&RecordedRequest) -> FixtureReply + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|e| panic!("bind loopback failed: {e}"));
        listener
            .set_nonblocking(false)
            .unwrap_or_else(|e| panic!("set blocking failed: {e}"));
        let addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("local_addr failed: {e}"));
        let requests: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
        let disconnects = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let handler = Arc::new(handler);
        let workers: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));

        let reqs_c = Arc::clone(&requests);
        let disc_c = Arc::clone(&disconnects);
        let stop_c = Arc::clone(&stop);
        let workers_c = Arc::clone(&workers);
        let accept_handle = thread::spawn(move || loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    if stop_c.load(Ordering::SeqCst) {
                        break;
                    }
                    let reqs = Arc::clone(&reqs_c);
                    let disc = Arc::clone(&disc_c);
                    let stop_w = Arc::clone(&stop_c);
                    let h = Arc::clone(&handler);
                    let wh = thread::spawn(move || handle_conn(stream, &reqs, &disc, &stop_w, &*h));
                    if let Ok(mut g) = workers_c.lock() {
                        g.push(wh);
                    }
                }
                Err(_) => {
                    if stop_c.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
        });

        Self {
            url: format!("http://127.0.0.1:{}/mcp", addr.port()),
            addr,
            requests,
            disconnects,
            stop,
            accept_handle: Some(accept_handle),
        }
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        match self.requests.lock() {
            Ok(g) => g.clone(),
            Err(e) => e.into_inner().clone(),
        }
    }

    pub fn disconnect_count(&self) -> usize {
        self.disconnects.load(Ordering::SeqCst)
    }

    pub async fn wait_requests<F>(&self, pred: F)
    where
        F: Fn(&[RecordedRequest]) -> bool,
    {
        let fut = async {
            let mut iv = tokio::time::interval(Duration::from_millis(10));
            loop {
                let snap = self.requests();
                if pred(&snap) {
                    break;
                }
                iv.tick().await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(4), fut)
            .await
            .is_err()
        {
            panic!(
                "timed out waiting for fixture request condition; got {} requests",
                self.requests().len()
            );
        }
    }

    pub async fn wait_disconnects(&self, n: usize) {
        let fut = async {
            let mut iv = tokio::time::interval(Duration::from_millis(10));
            loop {
                if self.disconnect_count() >= n {
                    break;
                }
                iv.tick().await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(4), fut)
            .await
            .is_err()
        {
            panic!(
                "timed out waiting for {n} client SSE disconnects (got {})",
                self.disconnect_count()
            );
        }
    }
}

impl Drop for HttpFixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(h) = self.accept_handle.take() {
            let _ = h.join();
        }
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        307 => "Temporary Redirect",
        _ => "Response",
    }
}

fn handle_conn<F>(
    mut stream: TcpStream,
    requests: &Arc<Mutex<Vec<RecordedRequest>>>,
    disconnects: &Arc<AtomicUsize>,
    stop: &Arc<AtomicBool>,
    handler: &F,
) where
    F: Fn(&RecordedRequest) -> FixtureReply,
{
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 65_536 {
            return;
        }
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let head_str = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head_str.split("\r\n");
    let first = lines.next().unwrap_or("").to_string();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_uppercase();
    let path = parts.next().unwrap_or("").to_string();
    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    for l in lines {
        if l.is_empty() {
            continue;
        }
        if let Some(idx) = l.find(':') {
            let k = l[..idx].trim().to_ascii_lowercase();
            let v = l[idx + 1..].trim().to_string();
            headers.insert(k, v);
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body_vec = vec![0_u8; content_len.min(16 * 1024 * 1024)];
    if !body_vec.is_empty() && stream.read_exact(&mut body_vec).is_err() {
        return;
    }
    let body: Value = serde_json::from_slice(&body_vec).unwrap_or(Value::Null);
    let req = RecordedRequest {
        method: method.clone(),
        path,
        headers,
        body,
    };
    let reply = handler(&req);
    if let Ok(mut g) = requests.lock() {
        g.push(req);
    }

    match reply {
        FixtureReply::Raw {
            status,
            headers: extra,
            body,
        } => {
            let phrase = reason_phrase(status);
            let mut head_out = format!(
                "HTTP/1.1 {status} {phrase}\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in extra {
                head_out.push_str(&format!("{k}: {v}\r\n"));
            }
            head_out.push_str("\r\n");
            let _ = stream.write_all(head_out.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
        FixtureReply::SseEvents { events, keep_open } => {
            let head_out = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\nCache-Control: no-cache\r\n\r\n";
            if stream.write_all(head_out.as_bytes()).is_err() {
                return;
            }
            for ev in events {
                let chunk = format!("{:X}\r\n{}\r\n", ev.len(), ev);
                if stream.write_all(chunk.as_bytes()).is_err() {
                    return;
                }
                if stream.flush().is_err() {
                    return;
                }
            }
            if keep_open {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(30)));
                let started = Instant::now();
                let mut b = [0_u8; 16];
                loop {
                    if stop.load(Ordering::SeqCst) || started.elapsed() > Duration::from_secs(8) {
                        break;
                    }
                    match stream.read(&mut b) {
                        Ok(0) => {
                            disconnects.fetch_add(1, Ordering::SeqCst);
                            break;
                        }
                        Ok(_) => {}
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut => {}
                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                            disconnects.fetch_add(1, Ordering::SeqCst);
                            break;
                        }
                        Err(_) => break,
                    }
                }
            } else {
                let _ = stream.write_all(b"0\r\n\r\n");
            }
            let _ = stream.flush();
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}
