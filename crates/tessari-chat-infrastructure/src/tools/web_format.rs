//! Pure URL policy, content-type checks, search args/merge and text formatters.

use std::net::IpAddr;

use serde_json::Value;

use super::web_markdown::{exceeds_conversion_depth, html_to_markdown};
use super::web_types::{
    FetchOutcome, SearchOutcome, WebSource, EXTERNAL_WEB_CONTENT_NOTICE, TRUNCATION_FOOTER,
};

pub(crate) use super::web_bing_parse::{bing_looks_blocked, parse_bing_results};
pub(crate) use super::web_parse::{
    ddg_looks_blocked, parse_ddg_html_results, parse_ddg_lite_results,
};

const OMIT_HTML_TEXT: &str = "[HTML content omitted: unable to convert safely.]";

pub(crate) fn take_chars(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let end = s
        .char_indices()
        .nth(n)
        .map(|(idx, _)| idx)
        .unwrap_or(s.len());
    &s[..end]
}

pub(crate) fn parse_search_args(args: &Value) -> Result<Vec<String>, String> {
    let queries: Vec<&str> = args
        .get("queries")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if queries.is_empty() {
        return Err("queries must contain at least one query".to_string());
    }
    if queries.len() > super::web_types::SEARCH_MAX_QUERIES {
        return Err(format!(
            "queries must contain at most {} queries",
            super::web_types::SEARCH_MAX_QUERIES
        ));
    }
    if queries.iter().any(|q| q.trim().is_empty()) {
        return Err("each query must be a non-empty string".to_string());
    }
    let mut out: Vec<String> = Vec::new();
    for q in queries {
        if !out.iter().any(|existing| existing == q) {
            out.push(q.to_string());
        }
    }
    Ok(out)
}

pub(crate) fn merge_search_results(
    queries: &[String],
    results: &[SearchOutcome],
    max_results: usize,
) -> SearchOutcome {
    let mut seen: Vec<String> = Vec::new();
    let mut sources: Vec<WebSource> = Vec::new();
    let mut dropped_source = false;
    let source_ranks = results.iter().map(|r| r.sources.len()).max().unwrap_or(0);
    'merge: for rank in 0..source_ranks {
        for result in results {
            if let Some(source) = result.sources.get(rank) {
                if !seen.iter().any(|u| u == &source.url) {
                    if sources.len() == max_results {
                        dropped_source = true;
                        break 'merge;
                    }
                    seen.push(source.url.clone());
                    sources.push(source.clone());
                }
            }
        }
    }
    let mut contents: Vec<String> = Vec::new();
    for (index, result) in results.iter().enumerate() {
        if let Some(c) = &result.content {
            if !c.is_empty() {
                let q = queries.get(index).map(String::as_str).unwrap_or("");
                contents.push(format!("### {q}\n\n{c}"));
            }
        }
    }
    SearchOutcome {
        content: if contents.is_empty() {
            None
        } else {
            Some(contents.join("\n\n"))
        },
        sources,
        truncated: dropped_source || results.iter().any(|r| r.truncated),
    }
}

pub(crate) fn format_search_output(result: &SearchOutcome) -> String {
    let mut parts: Vec<String> = vec![EXTERNAL_WEB_CONTENT_NOTICE.to_string()];
    if let Some(c) = &result.content {
        if !c.is_empty() {
            parts.push(c.clone());
        }
    }
    if !result.sources.is_empty() {
        let mut lines: Vec<String> = Vec::new();
        for source in &result.sources {
            let label = match &source.title {
                Some(t) if !t.is_empty() => t.clone(),
                _ => reqwest::Url::parse(&source.url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| source.url.clone()),
            };
            let mut meta: Vec<String> = Vec::new();
            if let Some(sn) = &source.snippet {
                if !sn.is_empty() {
                    meta.push(sn.clone());
                }
            }
            if let Some(pa) = &source.published_at {
                if !pa.is_empty() {
                    meta.push(format!("({pa})"));
                }
            }
            let suffix = if meta.is_empty() {
                String::new()
            } else {
                format!(" \u{2014} {}", meta.join(" "))
            };
            lines.push(format!("- [{label}]({}){suffix}", source.url));
        }
        parts.push(format!("Sources:\n{}", lines.join("\n")));
    } else if result.content.as_ref().is_none_or(String::is_empty) {
        parts.push("No results found.".to_string());
    }
    if result.truncated {
        parts.push(format!(
            "(Showing the first {} sources. Refine the query for more.)",
            result.sources.len()
        ));
    }
    parts.push("Cite the relevant URLs above as markdown links in your answer.".to_string());
    parts.join("\n\n")
}

pub(crate) fn format_fetch_output(result: &FetchOutcome, max_output_chars: usize) -> String {
    let header = format!(
        "Fetched {} (HTTP {})\n\n{}\n\n",
        result.url, result.status_code, EXTERNAL_WEB_CONTENT_NOTICE
    );
    let src_slice = take_chars(&result.content, max_output_chars);
    let source_truncated = src_slice.len() != result.content.len();
    let rendered_text = if result.is_html {
        if exceeds_conversion_depth(src_slice) {
            OMIT_HTML_TEXT.to_string()
        } else {
            html_to_markdown(src_slice)
        }
    } else {
        src_slice.to_string()
    };
    let prefix = format!("{header}{rendered_text}");
    let truncated =
        result.truncated || source_truncated || prefix.chars().count() > max_output_chars;
    let full = if truncated {
        format!("{prefix}{TRUNCATION_FOOTER}")
    } else {
        prefix.clone()
    };
    if full.chars().count() <= max_output_chars {
        return full;
    }
    if max_output_chars < 78 {
        return take_chars(&full, max_output_chars).to_string();
    }
    format!(
        "{}{}",
        take_chars(&prefix, max_output_chars - 78),
        TRUNCATION_FOOTER
    )
}

pub(crate) fn validate_fetch_url(input: &str) -> Result<reqwest::Url, String> {
    if input.len() > super::web_types::MAX_URL_LEN {
        return Err(format!(
            "URL exceeds the maximum length of {}",
            super::web_types::MAX_URL_LEN
        ));
    }
    let url = reqwest::Url::parse(input).map_err(|_| format!("invalid URL: {input}"))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(format!(
            "unsupported URL scheme \"{}:\" (only http and https are allowed)",
            url.scheme()
        ));
    }
    if !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        return Err("credentials in URLs are not allowed".to_string());
    }
    Ok(url)
}

pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            if a == 0 || a == 10 || a == 127 || a >= 224 {
                return false;
            }
            if a == 172 && (16..=31).contains(&b) {
                return false;
            }
            if a == 192 && b == 168 {
                return false;
            }
            if a == 169 && b == 254 {
                return false;
            }
            if a == 100 && (64..=127).contains(&b) {
                return false;
            }
            if a == 192 && b == 0 {
                return false;
            }
            if a == 192 && b == 0 && c == 2 {
                return false;
            }
            if a == 198 && (18..=19).contains(&b) {
                return false;
            }
            if a == 198 && b == 51 && c == 100 {
                return false;
            }
            if a == 203 && b == 0 && c == 113 {
                return false;
            }
            true
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return false;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let b = v6.octets();
            let seg0 = u16::from_be_bytes([b[0], b[1]]);
            if seg0 & 0xfe00 == 0xfc00 || seg0 & 0xffc0 == 0xfe80 {
                return false;
            }
            if seg0 == 0x2001 && b[2] == 0x0d && b[3] == 0xb8 {
                return false;
            }
            true
        }
    }
}

pub(crate) fn classify_content_type(ct: Option<&str>) -> Option<&'static str> {
    let raw = ct.unwrap_or("");
    let mime = raw
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime == "text/html" || mime == "application/xhtml+xml" {
        return Some("html");
    }
    if mime.starts_with("text/") {
        return Some("text");
    }
    if mime == "application/json"
        || mime == "application/xml"
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
    {
        return Some("text");
    }
    None
}

pub(crate) fn parse_charset_supported(ct: Option<&str>) -> Result<(), String> {
    let Some(raw) = ct else {
        return Ok(());
    };
    let lower = raw.to_ascii_lowercase();
    let Some(idx) = lower.find("charset") else {
        return Ok(());
    };
    let after = lower[idx + 7..].trim_start();
    let Some(val_part) = after.strip_prefix('=') else {
        return Ok(());
    };
    let val = val_part
        .trim_start()
        .trim_matches('"')
        .split([';', '"', ' '])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if val.is_empty() || matches!(val.as_str(), "utf-8" | "utf8" | "us-ascii" | "ascii") {
        return Ok(());
    }
    Err(format!("unsupported charset \"{val}\""))
}

/// Pure pacing decision from Strata `Pacer`: returns milliseconds to wait before starting
/// the next request (0 means start immediately).
pub(crate) fn compute_pacer_wait(
    last_ms: Option<u64>,
    starts_ms: &[u64],
    now_ms: u64,
    spacing_ms: u64,
    per_minute: usize,
) -> u64 {
    let Some(last) = last_ms else {
        return 0;
    };
    let gap = now_ms.saturating_sub(last);
    let rate_gap = if starts_ms.len() >= per_minute {
        starts_ms
            .first()
            .map(|first| 60_000u64.saturating_sub(now_ms.saturating_sub(*first)))
            .unwrap_or(0)
    } else {
        0
    };
    spacing_ms.saturating_sub(gap).max(rate_gap)
}
