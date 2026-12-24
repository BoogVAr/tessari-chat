//! Pure HTML result parsers for Strata `web-search-ddg.mjs` and `web-search-bing.mjs`.

use super::web_types::WebSource;

pub(crate) fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 1..];
        let Some(semi) = tail.find(';') else {
            out.push('&');
            rest = tail;
            continue;
        };
        if semi == 0 || semi > 10 {
            out.push('&');
            rest = tail;
            continue;
        }
        let key = &tail[..semi];
        let decoded = match key {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => {
                if let Some(hex) = key.strip_prefix("#x").or_else(|| key.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = key.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(ch) = decoded.filter(|c| *c != '\0') {
            out.push(ch);
            rest = &tail[semi + 1..];
        } else {
            out.push('&');
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn plain(html: &str) -> String {
    let mut no_tags = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            no_tags.push(ch);
        }
    }
    decode_entities(&no_tags)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn tag_end(html: &str, from: usize) -> Option<usize> {
    let b = html.as_bytes();
    let mut quote = 0u8;
    let mut i = from;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

pub(crate) fn attr(html_tag: &str, name: &str) -> Option<String> {
    let lower = html_tag.to_ascii_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = lower.get(pos..).and_then(|s| s.find(name)) {
        let idx = pos + rel;
        let before_ok = idx == 0
            || lower
                .as_bytes()
                .get(idx - 1)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'<');
        let after = idx + name.len();
        let ws = html_tag.get(after..)?.trim_start();
        if before_ok && ws.starts_with('=') {
            let val = ws[1..].trim_start();
            let first = val.chars().next()?;
            if first == '"' || first == '\'' {
                let end = val[1..].find(first)?;
                return val.get(1..1 + end).map(str::to_string);
            }
            let end = val
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(val.len());
            return Some(val[..end].to_string());
        }
        pos = after;
    }
    None
}

pub(crate) struct OpenTag {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) raw: String,
}

pub(crate) fn scan_tags(html: &str, allowed_names: &[&str], class_token: &str) -> Vec<OpenTag> {
    let lower = html.to_ascii_lowercase();
    let mut out: Vec<OpenTag> = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = lower.get(pos..).and_then(|s| s.find("<")) {
        let start = pos + rel;
        let after_lt = start + 1;
        let name_len = lower
            .as_bytes()
            .get(after_lt..)
            .map(|b| b.iter().take_while(|c| c.is_ascii_alphanumeric()).count())
            .unwrap_or(0);
        if name_len == 0 {
            pos = after_lt;
            continue;
        }
        let name = &lower[after_lt..after_lt + name_len];
        let boundary_ok = lower
            .as_bytes()
            .get(after_lt + name_len)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>');
        if !allowed_names.contains(&name) || !boundary_ok {
            pos = after_lt + name_len;
            continue;
        }
        let Some(end) = tag_end(html, after_lt + name_len) else {
            break;
        };
        let raw = html.get(start..=end).unwrap_or("").to_string();
        let has_class = attr(&raw, "class").is_some_and(|c| {
            c.to_ascii_lowercase()
                .split_whitespace()
                .any(|tok| tok == class_token)
                || c.to_ascii_lowercase().contains(class_token)
        });
        if has_class {
            out.push(OpenTag { start, end, raw });
        }
        pos = end + 1;
    }
    out
}

pub(crate) fn real_url(href: &str) -> Option<String> {
    let mut value = decode_entities(href).trim().to_string();
    if value.starts_with("//") {
        value = format!("https:{value}");
    }
    let base = reqwest::Url::parse("https://duckduckgo.com/").ok()?;
    let url = reqwest::Url::options()
        .base_url(Some(&base))
        .parse(&value)
        .ok()?;
    if let Some((_, target)) = url.query_pairs().find(|(k, _)| k == "uddg") {
        if !target.is_empty() {
            return reqwest::Url::parse(&target).ok().map(|u| u.to_string());
        }
    }
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if host.ends_with("duckduckgo.com") {
        return None;
    }
    if url.scheme() == "http" || url.scheme() == "https" {
        Some(url.to_string())
    } else {
        None
    }
}

fn find_snippet(chunk: &str, tag_names: &[&str], class_token: &str) -> String {
    let tags = scan_tags(chunk, tag_names, class_token);
    let Some(first) = tags.first() else {
        return String::new();
    };
    let inner = chunk.get(first.end + 1..).unwrap_or("");
    let close_needle = format!("</{}>", tag_names[0]);
    let close_idx = inner
        .to_ascii_lowercase()
        .find(&close_needle)
        .or_else(|| {
            for name in tag_names {
                let n = format!("</{name}>");
                if let Some(p) = inner.to_ascii_lowercase().find(&n) {
                    return Some(p);
                }
            }
            None
        })
        .unwrap_or(0);
    plain(&inner[..close_idx])
}

fn dedupe_sources(rows: Vec<WebSource>) -> Vec<WebSource> {
    let mut out: Vec<WebSource> = Vec::new();
    for row in rows {
        if !out.iter().any(|r| r.url == row.url) {
            out.push(row);
        }
    }
    out
}

pub(crate) fn parse_ddg_html_results(html: &str) -> Vec<WebSource> {
    let links = scan_tags(html, &["a"], "result__a");
    let mut out = Vec::new();
    for (i, link) in links.iter().enumerate() {
        let next = links.get(i + 1).map(|l| l.start).unwrap_or(html.len());
        let chunk = html.get(link.end + 1..next).unwrap_or("");
        let Some(close) = chunk.find("</a>") else {
            continue;
        };
        let Some(href) = attr(&link.raw, "href") else {
            continue;
        };
        let Some(url) = real_url(&href) else {
            continue;
        };
        let title = plain(&chunk[..close]);
        if title.is_empty() {
            continue;
        }
        if let Some(bpos) = html
            .get(..link.start)
            .and_then(|h| h.rfind("<div class=\"result"))
        {
            let open_tag = html
                .get(bpos..)
                .and_then(|t| t.find('>').map(|e| &t[..=e]))
                .unwrap_or("");
            if open_tag.contains("result--ad") || open_tag.contains("result__ad") {
                continue;
            }
        }
        let snippet = find_snippet(chunk, &["a", "td", "div"], "result__snippet");
        out.push(WebSource {
            url,
            title: Some(title),
            snippet: if snippet.is_empty() {
                None
            } else {
                Some(snippet)
            },
            published_at: None,
        });
    }
    dedupe_sources(out)
}

pub(crate) fn parse_ddg_lite_results(html: &str) -> Vec<WebSource> {
    let links = scan_tags(html, &["a"], "result-link");
    let mut out = Vec::new();
    for (i, link) in links.iter().enumerate() {
        let next = links.get(i + 1).map(|l| l.start).unwrap_or(html.len());
        let chunk = html.get(link.end + 1..next).unwrap_or("");
        let Some(close) = chunk.find("</a>") else {
            continue;
        };
        let Some(href) = attr(&link.raw, "href") else {
            continue;
        };
        let Some(url) = real_url(&href) else {
            continue;
        };
        let title = plain(&chunk[..close]);
        if title.is_empty() {
            continue;
        }
        let snippet = find_snippet(chunk, &["td"], "result-snippet");
        out.push(WebSource {
            url,
            title: Some(title),
            snippet: if snippet.is_empty() {
                None
            } else {
                Some(snippet)
            },
            published_at: None,
        });
    }
    dedupe_sources(out)
}

pub(crate) fn ddg_looks_blocked(status: u16, html: &str) -> bool {
    if matches!(status, 202 | 403 | 418 | 429) {
        return true;
    }
    let head: String = html
        .chars()
        .take(60_000)
        .collect::<String>()
        .to_ascii_lowercase();
    let has_challenge = head.contains("anomaly-modal")
        || head.contains("anomaly.js")
        || head.contains("unusual traffic")
        || head.contains("are you a robot")
        || head.contains("are you a human")
        || head.contains("captcha")
        || head.contains("challenge-form");
    has_challenge && !html.contains("result__a")
}
