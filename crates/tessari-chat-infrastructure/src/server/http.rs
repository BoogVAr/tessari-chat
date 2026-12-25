//! Hyper HTTP/1.1 listener lifecycle and centralized security pipeline.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper::{HeaderMap, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};
use tokio::task::{JoinHandle, JoinSet};

use super::config::{is_allowed_cors_origin, is_valid_host_header, ServerSettings};
use super::error::{ServerError, ServerResult};
use super::http_chat::handle_model_route;
use super::http_guards::{is_authorized, preflight_response, rate_limit_with_retry};
use super::model_provider::ModelProvider;
use super::telemetry::RequestTelemetry;

pub(super) type BoxedBody = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

pub(super) struct HttpContext {
    pub settings: ServerSettings,
    pub actual_port: u16,
    pub provider: Arc<dyn ModelProvider>,
    pub telemetry: Arc<RequestTelemetry>,
    pub model_sem: Arc<Semaphore>,
    pub queue_sem: Arc<Semaphore>,
    // bgv-allow(shared-map-lock): rate limiter updates share one consistent multi-bucket lock
    pub rate_buckets: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
}

pub struct RunningServer {
    pub actual_port: u16,
    pub bind_host: String,
    pub settings: ServerSettings,
    shutdown_tx: watch::Sender<bool>,
    join: JoinHandle<()>,
}

pub fn http_response(
    status: StatusCode,
    content_type: &str,
    bytes: Vec<u8>,
) -> Response<BoxedBody> {
    let body = Full::new(Bytes::from(bytes))
        .map_err(|never| match never {})
        .boxed();
    let mut resp = Response::new(body);
    *resp.status_mut() = status;
    if let Ok(v) = http::HeaderValue::from_str(content_type) {
        resp.headers_mut().insert("content-type", v);
    }
    resp
}

pub fn error_response(err: &ServerError, anthropic: bool) -> Response<BoxedBody> {
    let mut resp = http_response(
        StatusCode::from_u16(err.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        "application/json",
        err.body_bytes(anthropic),
    );
    let h = resp.headers_mut();
    if err.http_status() == 429 {
        h.insert("retry-after", http::HeaderValue::from_static("60"));
    } else if err.http_status() == 503 {
        h.insert("retry-after", http::HeaderValue::from_static("2"));
    } else if matches!(err, ServerError::Unauthorized) {
        h.insert("www-authenticate", http::HeaderValue::from_static("Bearer"));
    }
    resp
}

pub async fn start_http_server(
    settings: ServerSettings,
    provider: Arc<dyn ModelProvider>,
    telemetry: Arc<RequestTelemetry>,
) -> ServerResult<RunningServer> {
    settings.validate()?;
    let bind_host = settings.effective_bind_host();
    let listener = TcpListener::bind((bind_host.as_str(), settings.port))
        .await
        .map_err(|e| ServerError::Bind(e.to_string()))?;
    let actual_port = listener
        .local_addr()
        .map_err(|e| ServerError::Bind(e.to_string()))?
        .port();
    let ctx = Arc::new(HttpContext {
        model_sem: Arc::new(Semaphore::new(settings.max_in_flight)),
        queue_sem: Arc::new(Semaphore::new(settings.max_in_flight)),
        settings: settings.clone(),
        actual_port,
        provider,
        telemetry,
        rate_buckets: Mutex::new(HashMap::new()),
    });
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let join = tokio::spawn(accept_loop(listener, ctx, shutdown_rx));
    Ok(RunningServer {
        actual_port,
        bind_host,
        settings,
        shutdown_tx,
        join,
    })
}

async fn accept_loop(
    listener: TcpListener,
    ctx: Arc<HttpContext>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = shutdown_rx.changed() => break,
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else { continue };
                let ctx = Arc::clone(&ctx);
                let conn_rx = shutdown_rx.clone();
                conns.spawn(serve_connection(stream, conn_rx, ctx, peer));
            }
        }
    }
    // Close listening socket before draining so callers can immediately rebind the port.
    drop(listener);
    conns.shutdown().await;
}

async fn serve_connection(
    stream: TcpStream,
    mut rx: watch::Receiver<bool>,
    ctx: Arc<HttpContext>,
    peer: SocketAddr,
) {
    let io = TokioIo::new(stream);
    let peer_ip = peer.ip();
    let svc = service_fn(move |req: Request<Incoming>| {
        let ctx = Arc::clone(&ctx);
        async move { Ok::<_, Infallible>(handle_request(ctx, req, peer_ip).await) }
    });
    let conn = hyper::server::conn::http1::Builder::new().serve_connection(io, svc);
    tokio::pin!(conn);
    tokio::select! {
        _ = &mut conn => {}
        _ = async {
            if *rx.borrow() { return; }
            let _ = rx.changed().await;
        } => {
            conn.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(Duration::from_secs(1), &mut conn).await;
        }
    }
}

impl RunningServer {
    pub fn port(&self) -> u16 {
        self.actual_port
    }
    pub fn settings(&self) -> &ServerSettings {
        &self.settings
    }
    pub async fn stop(self) -> ServerResult<()> {
        let _ = self.shutdown_tx.send(true);
        let mut join = self.join;
        if tokio::time::timeout(Duration::from_secs(5), &mut join)
            .await
            .is_err()
        {
            join.abort();
        }
        Ok(())
    }
}

fn attach_common_headers(
    resp: &mut Response<BoxedBody>,
    headers: &HeaderMap,
    settings: &ServerSettings,
) {
    resp.headers_mut().insert(
        "x-content-type-options",
        http::HeaderValue::from_static("nosniff"),
    );
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    if let Some(o) = origin.filter(|o| is_allowed_cors_origin(o, settings)) {
        if let Ok(v) = http::HeaderValue::from_str(o) {
            resp.headers_mut().insert("access-control-allow-origin", v);
            resp.headers_mut()
                .insert("vary", http::HeaderValue::from_static("Origin"));
        }
    }
}

async fn handle_request(
    ctx: Arc<HttpContext>,
    req: Request<Incoming>,
    peer_ip: IpAddr,
) -> Response<BoxedBody> {
    let headers = req.headers().clone();
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let anthropic = is_anthropic_path(&ctx.settings, &path);
    let result = dispatch(Arc::clone(&ctx), req, &headers, &method, &path, peer_ip).await;
    let mut resp = match result {
        Ok(r) => r,
        Err((e, allow)) => {
            let mut r = error_response(&e, anthropic);
            if let Some(a) = allow {
                r.headers_mut()
                    .insert("allow", http::HeaderValue::from_static(a));
            }
            r
        }
    };
    attach_common_headers(&mut resp, &headers, &ctx.settings);
    resp
}

fn is_anthropic_path(settings: &ServerSettings, path: &str) -> bool {
    let p = settings.normalized_prefix();
    path.strip_prefix(&p)
        .map(|sub| sub == "/messages" || sub == "/messages/count_tokens")
        .unwrap_or(false)
}

async fn dispatch(
    ctx: Arc<HttpContext>,
    req: Request<Incoming>,
    headers: &HeaderMap,
    method: &http::Method,
    path: &str,
    peer_ip: IpAddr,
) -> Result<Response<BoxedBody>, (ServerError, Option<&'static str>)> {
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !is_valid_host_header(host, &ctx.settings, ctx.actual_port) {
        return Err((ServerError::ForbiddenHost, None));
    }

    if path == "/health" || path == "/ready" {
        if method != http::Method::GET {
            return Err((ServerError::MethodNotAllowed, Some("GET")));
        }
        if path == "/health" {
            return Ok(http_response(
                StatusCode::OK,
                "application/json",
                b"{\"status\":\"ok\"}".to_vec(),
            ));
        }
        #[derive(serde::Serialize)]
        struct ReadyBody<'a> {
            status: &'static str,
            model: &'a str,
        }
        return match ctx.provider.current_model().await {
            Some(m) => Ok(http_response(
                StatusCode::OK,
                "application/json",
                serde_json::to_vec(&ReadyBody {
                    status: "ready",
                    model: &m.label,
                })
                .unwrap_or_default(),
            )),
            None => Err((ServerError::ModelNotLoaded, None)),
        };
    }

    let prefix = ctx.settings.normalized_prefix();
    let Some(sub) = path.strip_prefix(&prefix) else {
        return Err((ServerError::NotFound, None));
    };

    if method == http::Method::OPTIONS {
        return preflight_response(headers, &ctx.settings).map_err(|e| (e, None));
    }
    {
        let Some(allow) = allowed_method_for(sub) else {
            return Err((ServerError::NotFound, None));
        };
        let want = if sub == "/models" {
            http::Method::GET
        } else {
            http::Method::POST
        };
        if method != want {
            return Err((ServerError::MethodNotAllowed, Some(allow)));
        }

        if !is_authorized(headers, &ctx.settings.api_key) {
            return Err((ServerError::Unauthorized, None));
        }
        if let Err(retry) =
            rate_limit_with_retry(&ctx.rate_buckets, peer_ip, ctx.settings.rate_limit_per_min)
        {
            let mut r = error_response(&ServerError::RateLimited, anthropic_for_sub(sub));
            r.headers_mut().insert(
                "retry-after",
                http::HeaderValue::from_str(&retry.to_string())
                    .unwrap_or_else(|_| http::HeaderValue::from_static("60")),
            );
            return Ok(r);
        }

        let body = req.into_body();
        handle_model_route(ctx, sub, method, headers, body, peer_ip)
            .await
            .map_err(|e| (e, None))
    }
}

fn anthropic_for_sub(sub: &str) -> bool {
    sub == "/messages" || sub == "/messages/count_tokens"
}

fn allowed_method_for(sub: &str) -> Option<&'static str> {
    match sub {
        "/models" => Some("GET"),
        "/chat/completions" | "/responses" | "/messages" | "/messages/count_tokens" => Some("POST"),
        _ => None,
    }
}
