//! dsh `web_search` tool over Strata's keyless DuckDuckGo (+ Bing fallback) search provider.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use tessari_chat_core::engines::ToolSpec;

use super::web_bridge::run_web_future;
use super::web_format::{
    bing_looks_blocked, compute_pacer_wait, ddg_looks_blocked, format_search_output,
    merge_search_results, parse_bing_results, parse_ddg_html_results, parse_ddg_lite_results,
    parse_search_args, take_chars,
};
use super::web_types::{
    search_schema_string, SearchEndpoints, SearchOutcome, WebSource, BLOCKED_MESSAGE,
    DDG_REQ_TIMEOUT_MS, DDG_USER_AGENT, SEARCH_MAX_RESULTS, SEARCH_TIMEOUT_MS, UNREACHABLE_MESSAGE,
};

#[derive(Debug, Default, Clone)]
struct Gate {
    strikes: u32,
    blocked_until_ms: u64,
    last_ms: Option<u64>,
    starts_ms: Vec<u64>,
}

/// Mutable per-provider cache and cooldown state (process-wide for default tool).
#[derive(Debug, Default)]
pub(crate) struct SearchState {
    cache: Vec<(String, u64, Vec<WebSource>)>,
    ddg: Gate,
    bing: Gate,
}

fn global_state() -> &'static Mutex<SearchState> {
    static STATE: OnceLock<Mutex<SearchState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(SearchState::default()))
}

pub fn web_search_tool_spec() -> ToolSpec {
    ToolSpec {
        name: "web_search".to_string(),
        description: "Search the web for current information. Returns an optional summary answer and a list of source URLs."
            .to_string(),
        parameters_json: search_schema_string(),
    }
}

pub fn execute_web_search_tool(args: &Value) -> Result<String, String> {
    let now = super::web_types::now_ms_since_epoch();
    let mut guard = global_state()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    execute_web_search_with_state(args, &SearchEndpoints::default(), &mut guard, now)
}

pub(crate) fn execute_web_search_with_state(
    args: &Value,
    endpoints: &SearchEndpoints,
    state: &mut SearchState,
    now_ms: u64,
) -> Result<String, String> {
    super::web_types::validate_web_search_schema(args)?;
    let queries = parse_search_args(args)?;
    let call_start = Instant::now();
    let mut results = Vec::with_capacity(queries.len());
    for q in &queries {
        let r = run_one_query(q, SEARCH_MAX_RESULTS, endpoints, state, now_ms, call_start)?;
        results.push(r);
    }
    let combined = if queries.len() == 1 {
        results.into_iter().next().unwrap_or(SearchOutcome {
            content: None,
            sources: Vec::new(),
            truncated: false,
        })
    } else {
        merge_search_results(&queries, &results, SEARCH_MAX_RESULTS)
    };
    Ok(format_search_output(&combined))
}

fn eff_now(base_now: u64, call_start: Instant) -> u64 {
    base_now.saturating_add(u64::try_from(call_start.elapsed().as_millis()).unwrap_or(0))
}

enum Attempt {
    Sources(Vec<WebSource>),
    Refused(Option<u64>),
    Failure,
}

fn form_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'*' | b'-' | b'.' | b'_') {
            out.push(char::from(b));
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn origin_of_endpoint(endpoint: &str) -> Option<String> {
    let u = reqwest::Url::parse(endpoint).ok()?;
    let host = u.host_str()?;
    let h_fmt = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    Some(match u.port() {
        Some(p) => format!("{}://{h_fmt}:{p}", u.scheme()),
        None => format!("{}://{h_fmt}", u.scheme()),
    })
}

async fn fetch_page(
    client: &reqwest::Client,
    url: &str,
    method_post: bool,
    form_body: &str,
    origin: Option<&str>,
) -> Result<(u16, Option<u64>, String), String> {
    let mut req = if method_post {
        client
            .post(url)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(form_body.to_string())
    } else {
        client.get(url)
    };
    req = req
        .header(
            "accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("accept-language", "en-US,en;q=0.9");
    if let Some(orig) = origin {
        req = req
            .header("referer", format!("{orig}/"))
            .header("origin", orig);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .and_then(|sec| format!("{:.0}", sec * 1000.0).parse::<u64>().ok())
        .map(|ms| ms.min(600_000));
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok((status, retry_after, text))
}

fn compute_pace_before(
    gate: &mut Gate,
    base_now: u64,
    call_start: Instant,
    endpoints: &SearchEndpoints,
) -> u64 {
    let now = eff_now(base_now, call_start);
    gate.starts_ms.retain(|t| now.saturating_sub(*t) <= 60_000);
    let spacing = endpoints.pacing_gap_ms.unwrap_or(2_500 + now % 1_501);
    let wait = compute_pacer_wait(gate.last_ms, &gate.starts_ms, now, spacing, 8);
    if wait <= 30_000 {
        gate.last_ms = Some(now.saturating_add(wait));
        gate.starts_ms.push(now.saturating_add(wait));
    }
    wait
}

#[derive(Clone, Copy)]
struct PaceCtx<'a> {
    endpoints: &'a SearchEndpoints,
    base_now: u64,
    call_start: Instant,
}

async fn ask_once(
    gate: &mut Gate,
    client: &reqwest::Client,
    url: &str,
    method_post: bool,
    form: &str,
    origin: Option<&str>,
    ctx: PaceCtx<'_>,
) -> Result<(u16, Option<u64>, String), String> {
    let mut last_err = String::new();
    for attempt in 0..2u32 {
        let wait = compute_pace_before(gate, ctx.base_now, ctx.call_start, ctx.endpoints);
        if wait > 30_000 {
            return Err("rate limited".to_string());
        }
        if wait > 0 && ctx.endpoints.pacing_gap_ms.is_none() {
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
        match fetch_page(client, url, method_post, form, origin).await {
            Ok((status, retry_after, text)) if !(500..600).contains(&status) => {
                return Ok((status, retry_after, text));
            }
            Ok((status, _, _)) => {
                last_err = format!("HTTP {status}");
            }
            Err(e) => {
                last_err = e;
            }
        }
        if attempt == 0 && ctx.endpoints.pacing_gap_ms.is_none() {
            tokio::time::sleep(Duration::from_millis(1_500)).await;
        }
    }
    Err(last_err)
}

async fn run_source_attempt(
    is_ddg: bool,
    query: String,
    endpoints: SearchEndpoints,
    base_now: u64,
    call_start: Instant,
) -> Attempt {
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(10))
        .timeout(Duration::from_millis(DDG_REQ_TIMEOUT_MS))
        .user_agent(DDG_USER_AGENT)
        .build()
    {
        Ok(c) => c,
        Err(_) => return Attempt::Failure,
    };

    if is_ddg {
        let form = format!("q={}&b=&kl=wt-wt&df=", form_encode(&query));
        let html_origin = origin_of_endpoint(&endpoints.ddg_html);
        let lite_origin = origin_of_endpoint(&endpoints.ddg_lite);
        let mut gate_local = Gate::default();
        for (idx, (url, origin)) in [
            (&endpoints.ddg_html, html_origin.as_deref()),
            (&endpoints.ddg_lite, lite_origin.as_deref()),
        ]
        .into_iter()
        .enumerate()
        {
            let page = ask_once(
                &mut gate_local,
                &client,
                url,
                true,
                &form,
                origin,
                PaceCtx {
                    endpoints: &endpoints,
                    base_now,
                    call_start,
                },
            )
            .await;
            let Ok((status, retry_after, body)) = page else {
                return Attempt::Failure;
            };
            if ddg_looks_blocked(status, &body) {
                return Attempt::Refused(retry_after);
            }
            let sources = if idx == 0 {
                parse_ddg_html_results(&body)
            } else {
                parse_ddg_lite_results(&body)
            };
            if !sources.is_empty() {
                return Attempt::Sources(sources);
            }
        }
        return Attempt::Sources(Vec::new());
    }

    let bing_url = format!("{}?q={}&setlang=en", endpoints.bing, form_encode(&query));
    let mut gate_local = Gate::default();
    let page = ask_once(
        &mut gate_local,
        &client,
        &bing_url,
        false,
        "",
        None,
        PaceCtx {
            endpoints: &endpoints,
            base_now,
            call_start,
        },
    )
    .await;
    let Ok((status, retry_after, body)) = page else {
        return Attempt::Failure;
    };
    if bing_looks_blocked(status, &body) {
        return Attempt::Refused(retry_after);
    }
    Attempt::Sources(parse_bing_results(&body))
}

fn run_one_query(
    query: &str,
    max_results: usize,
    endpoints: &SearchEndpoints,
    state: &mut SearchState,
    now_ms: u64,
    call_start: Instant,
) -> Result<SearchOutcome, String> {
    let q: String = take_chars(query.trim(), 400).to_string();
    let key: String = q
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let now0 = eff_now(now_ms, call_start);
    if let Some((_, _, cached)) = state
        .cache
        .iter()
        .find(|(k, at, _)| k == &key && now0.saturating_sub(*at) < 1_800_000)
    {
        return Ok(SearchOutcome {
            content: None,
            sources: cached.iter().take(max_results).cloned().collect(),
            truncated: false,
        });
    }

    let mut limited = false;
    let mut unreachable = false;
    for is_ddg in [true, false] {
        let gate_snapshot = if is_ddg {
            state.ddg.clone()
        } else {
            state.bing.clone()
        };
        if gate_snapshot.blocked_until_ms > now0 {
            limited = true;
            continue;
        }
        let q_owned = q.clone();
        let ep_owned = endpoints.clone();
        let fut = async move {
            Ok::<Attempt, String>(
                run_source_attempt(is_ddg, q_owned, ep_owned, now_ms, call_start).await,
            )
        };
        let attempt =
            run_web_future(fut, SEARCH_TIMEOUT_MS, BLOCKED_MESSAGE).unwrap_or(Attempt::Failure);

        match attempt {
            Attempt::Refused(retry_after) => {
                let gate = if is_ddg {
                    &mut state.ddg
                } else {
                    &mut state.bing
                };
                gate.strikes = gate.strikes.saturating_add(1);
                let mut base = 60_000u64;
                for _ in 1..gate.strikes {
                    base = base.saturating_mul(2).min(600_000);
                }
                let cooldown = retry_after.unwrap_or(0).max(base);
                gate.blocked_until_ms = now_ms.saturating_add(cooldown);
                limited = true;
                continue;
            }
            Attempt::Failure => {
                unreachable = true;
                continue;
            }
            Attempt::Sources(sources) => {
                let gate = if is_ddg {
                    &mut state.ddg
                } else {
                    &mut state.bing
                };
                gate.strikes = 0;
                gate.blocked_until_ms = 0;
                if sources.is_empty() {
                    return Ok(SearchOutcome {
                        content: None,
                        sources: Vec::new(),
                        truncated: false,
                    });
                }
                state.cache.retain(|(k, _, _)| k != &key);
                state.cache.push((key.clone(), now_ms, sources.clone()));
                while state.cache.len() > 120 {
                    state.cache.remove(0);
                }
                return Ok(SearchOutcome {
                    content: None,
                    sources: sources.into_iter().take(max_results).collect(),
                    truncated: false,
                });
            }
        }
    }

    if limited {
        Err(BLOCKED_MESSAGE.to_string())
    } else if unreachable {
        Err(UNREACHABLE_MESSAGE.to_string())
    } else {
        Err(BLOCKED_MESSAGE.to_string())
    }
}
