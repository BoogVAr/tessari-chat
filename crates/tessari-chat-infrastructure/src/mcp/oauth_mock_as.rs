//! Loopback mock Authorization Server / PRM HTTP fixture (blocking sockets, OS threads).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct MockReq {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub form: BTreeMap<String, String>,
}

pub struct MockResp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl MockResp {
    pub fn json(status: u16, v: &Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: serde_json::to_vec(v).unwrap_or_default(),
        }
    }

    pub fn redirect(location: &str) -> Self {
        Self {
            status: 302,
            headers: vec![("Location".to_string(), location.to_string())],
            body: Vec::new(),
        }
    }

    pub fn status_only(status: u16) -> Self {
        Self {
            status,
            headers: vec![],
            body: Vec::new(),
        }
    }
}

pub fn parse_params(encoded: &str) -> BTreeMap<String, String> {
    let u = format!("http://127.0.0.1/?{encoded}");
    reqwest::Url::parse(&u)
        .ok()
        .map(|url| {
            url.query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default()
}

pub struct MockAsServer {
    pub origin: String,
    pub addr: SocketAddr,
    requests: Arc<Mutex<Vec<MockReq>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockAsServer {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&MockReq) -> MockResp + Send + Sync + 'static,
    {
        let listener =
            TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("bind mock AS failed: {e}"));
        listener
            .set_nonblocking(false)
            .unwrap_or_else(|e| panic!("blocking listener: {e}"));
        let addr = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("addr: {e}"));
        let requests: Arc<Mutex<Vec<MockReq>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let h = Arc::new(handler);
        let reqs_c = Arc::clone(&requests);
        let stop_c = Arc::clone(&stop);
        let handle = thread::spawn(move || loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    if stop_c.load(Ordering::SeqCst) {
                        break;
                    }
                    let r = Arc::clone(&reqs_c);
                    let s = Arc::clone(&stop_c);
                    let hh = Arc::clone(&h);
                    thread::spawn(move || serve_conn(stream, &r, &s, &*hh));
                }
                Err(_) => {
                    if stop_c.load(Ordering::SeqCst) {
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

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.origin, path)
    }

    pub fn requests(&self) -> Vec<MockReq> {
        match self.requests.lock() {
            Ok(g) => g.clone(),
            Err(e) => e.into_inner().clone(),
        }
    }

    pub fn count_path(&self, p: &str) -> usize {
        self.requests().iter().filter(|r| r.path == p).count()
    }
}

impl Drop for MockAsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn status_text(s: u16) -> &'static str {
    match s {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Response",
    }
}

fn serve_conn<F>(
    mut stream: TcpStream,
    requests: &Arc<Mutex<Vec<MockReq>>>,
    stop: &Arc<AtomicBool>,
    handler: &F,
) where
    F: Fn(&MockReq) -> MockResp,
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
    if method.is_empty() && target == "/" && !stop.load(Ordering::SeqCst) {
        // dummy wake connection typically sends no request and returns above
    }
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
    let mut body_b = vec![0_u8; cl.min(4 * 1024 * 1024)];
    if !body_b.is_empty() && stream.read_exact(&mut body_b).is_err() {
        return;
    }
    let (path, raw_q) = match target.find('?') {
        Some(i) => (target[..i].to_string(), target[i + 1..].to_string()),
        None => (target.clone(), String::new()),
    };
    let body_str = String::from_utf8_lossy(&body_b).into_owned();
    let form = if headers
        .get("content-type")
        .map(|c| c.starts_with("application/x-www-form-urlencoded"))
        .unwrap_or(false)
    {
        parse_params(&body_str)
    } else {
        BTreeMap::new()
    };
    let req = MockReq {
        method,
        path,
        query: parse_params(&raw_q),
        headers,
        body: body_str,
        form,
    };
    if req.method.is_empty() {
        return;
    }
    let resp = handler(&req);
    if let Ok(mut g) = requests.lock() {
        g.push(req);
    }
    let mut hout = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp.status,
        status_text(resp.status),
        resp.body.len()
    );
    for (k, v) in resp.headers {
        hout.push_str(&format!("{k}: {v}\r\n"));
    }
    hout.push_str("\r\n");
    let _ = stream.write_all(hout.as_bytes());
    let _ = stream.write_all(&resp.body);
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}
