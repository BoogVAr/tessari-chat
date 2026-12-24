//! Bing HTML result parser and redirect target unwrapper (`web-search-bing.mjs`).

use super::web_parse::{attr, decode_entities, plain, scan_tags, tag_end};
use super::web_types::WebSource;

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    while !clean.len().is_multiple_of(4) {
        clean.push(b'=');
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let mut val = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            if c == b'=' {
                continue;
            }
            let pos = table.iter().position(|&t| t == c)?;
            let v = u32::try_from(pos).ok()?;
            let shift = u32::try_from(18usize.checked_sub(6 * i)?).ok()?;
            val |= v << shift;
        }
        let b0 = u8::try_from((val >> 16) & 0xff).ok()?;
        out.push(b0);
        if chunk[2] != b'=' {
            out.push(u8::try_from((val >> 8) & 0xff).ok()?);
        }
        if chunk[3] != b'=' {
            out.push(u8::try_from(val & 0xff).ok()?);
        }
    }
    Some(out)
}

pub(crate) fn bing_target(href: &str) -> Option<String> {
    let value = decode_entities(href).trim().to_string();
    let base = reqwest::Url::parse("https://www.bing.com/").ok()?;
    let url = reqwest::Url::options()
        .base_url(Some(&base))
        .parse(&value)
        .ok()?;
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if host == "bing.com" || host.ends_with(".bing.com") {
        let u = url
            .query_pairs()
            .find(|(k, _)| k == "u")
            .map(|(_, v)| v.into_owned())?;
        let encoded = u.strip_prefix("a1")?;
        let bytes = base64_decode(encoded)?;
        let target = String::from_utf8(bytes).ok()?;
        let real = reqwest::Url::parse(&target).ok()?;
        if real.scheme() == "http" || real.scheme() == "https" {
            return Some(real.to_string());
        }
        return None;
    }
    if url.scheme() == "http" || url.scheme() == "https" {
        Some(url.to_string())
    } else {
        None
    }
}

pub(crate) fn parse_bing_results(html: &str) -> Vec<WebSource> {
    let lower = html.to_ascii_lowercase();
    let mut starts: Vec<(usize, bool)> = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = lower.get(pos..).and_then(|s| s.find("<li")) {
        let lt = pos + rel;
        let boundary_ok = lower
            .as_bytes()
            .get(lt + 3)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>');
        let Some(gt) = tag_end(html, lt + 3) else {
            break;
        };
        let tag = html.get(lt..=gt).unwrap_or("");
        if boundary_ok {
            if let Some(classes) = attr(tag, "class") {
                let lower_c = classes.to_ascii_lowercase();
                let is_algo = lower_c.split_whitespace().any(|t| t == "b_algo");
                let is_group = lower_c
                    .split_whitespace()
                    .any(|t| matches!(t, "b_algo" | "b_ans" | "b_ad" | "b_pag"));
                if is_group {
                    starts.push((lt, is_algo));
                }
            }
        }
        pos = gt + 1;
    }

    let mut out: Vec<WebSource> = Vec::new();
    for i in 0..starts.len() {
        if !starts[i].1 {
            continue;
        }
        let content_start = starts[i].0;
        let content_end = starts.get(i + 1).map(|p| p.0).unwrap_or(html.len());
        let block = html.get(content_start..content_end).unwrap_or("");
        let lower_block = block.to_ascii_lowercase();
        let Some(h2_pos) = lower_block.find("<h2") else {
            continue;
        };
        let Some(a_rel) = lower_block.get(h2_pos..).and_then(|s| s.find("<a")) else {
            continue;
        };
        let a_start = h2_pos + a_rel;
        let Some(a_gt) = tag_end(block, a_start + 2) else {
            continue;
        };
        let Some(a_close) = lower_block
            .get(a_gt + 1..)
            .and_then(|s| s.find("</a>"))
            .map(|p| a_gt + 1 + p)
        else {
            continue;
        };
        let a_tag = &block[a_start..=a_gt];
        let Some(href) = attr(a_tag, "href") else {
            continue;
        };
        let Some(url) = bing_target(&href) else {
            continue;
        };
        if out.iter().any(|s| s.url == url) {
            continue;
        }
        let title = plain(&block[a_gt + 1..a_close]);
        if title.is_empty() {
            continue;
        }
        let mut snippet = String::new();
        let p_tags = scan_tags(block, &["p"], "b_lineclamp");
        if let Some(p) = p_tags.first() {
            let rest = &block[p.end + 1..];
            if let Some(end) = rest.to_ascii_lowercase().find("</p>") {
                snippet = plain(&rest[..end]);
            }
        } else if let Some(cap_pos) = lower_block.find("b_caption") {
            if let Some(p_rel) = lower_block.get(cap_pos..).and_then(|s| s.find("<p")) {
                let p_start = cap_pos + p_rel;
                if let Some(p_gt) = tag_end(block, p_start + 2) {
                    let rest = &block[p_gt + 1..];
                    if let Some(end) = rest.to_ascii_lowercase().find("</p>") {
                        snippet = plain(&rest[..end]);
                    }
                }
            }
        }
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
    out
}

pub(crate) fn bing_looks_blocked(status: u16, html: &str) -> bool {
    if matches!(status, 403 | 429 | 503) {
        return true;
    }
    let text: String = html
        .chars()
        .take(80_000)
        .collect::<String>()
        .to_ascii_lowercase();
    if text.contains("b_algo") {
        return false;
    }
    text.contains("captcha")
        || text.contains("unusual traffic")
        || text.contains("are you a robot")
        || text.contains("verify you are human")
        || text.contains("verify you are a human")
        || text.contains("cf-chl")
        || text.contains("challenge-platform")
}
