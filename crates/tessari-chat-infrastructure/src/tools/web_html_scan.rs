//! HTML tag scanning and nesting-depth ceiling guard for `web_fetch` conversion.

use super::web_types::CONVERSION_MAX_DEPTH;

pub(crate) const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
pub(crate) const RAW_TEXT: [&str; 3] = ["script", "style", "noscript"];

fn is_void(name: &str) -> bool {
    VOID_ELEMENTS.contains(&name)
}

pub(crate) fn tag_end(html: &str, mut i: usize) -> Option<usize> {
    let b = html.as_bytes();
    let mut quote = 0u8;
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

pub(crate) fn raw_text_end(lower: &str, name: &str, from: usize) -> Option<usize> {
    let needle = format!("</{name}");
    let mut pos = from;
    while let Some(idx) = lower.get(pos..)?.find(&needle).map(|p| pos + p) {
        let after = idx + needle.len();
        let boundary = match lower.as_bytes().get(after) {
            None => true,
            Some(b) => *b == b'>' || *b == b'/' || b.is_ascii_whitespace(),
        };
        if boundary {
            return Some(idx);
        }
        pos = after;
    }
    None
}

/// Port of dsh `exceedsConversionDepth` (`MAX_CONVERSION_DEPTH = 512`).
pub(crate) fn exceeds_conversion_depth(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let mut stack: Vec<String> = Vec::new();
    let mut offset = 0usize;
    while offset < html.len() {
        let Some(start) = html
            .get(offset..)
            .and_then(|s| s.find('<'))
            .map(|p| offset + p)
        else {
            break;
        };
        if html.get(start..).is_some_and(|s| s.starts_with("<!--")) {
            match html
                .get(start + 4..)
                .and_then(|s| s.find("-->"))
                .map(|p| start + 4 + p)
            {
                Some(end) => {
                    offset = end + 3;
                    continue;
                }
                None => break,
            }
        }
        let mut cursor = start + 1;
        if html.get(cursor..).is_some_and(|s| s.starts_with('!')) {
            offset = start + 1;
            continue;
        }
        let mut closing = false;
        if html.as_bytes().get(cursor) == Some(&b'/') {
            closing = true;
            cursor += 1;
        }
        let name_start = cursor;
        while html
            .as_bytes()
            .get(cursor)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            cursor += 1;
        }
        if cursor == name_start
            || !html
                .as_bytes()
                .get(name_start)
                .is_some_and(|b| b.is_ascii_alphabetic())
        {
            offset = start + 1;
            continue;
        }
        let Some(name) = lower.get(name_start..cursor) else {
            break;
        };
        let Some(gt) = tag_end(html, name_start) else {
            break;
        };
        let next_tag_end = gt;
        if closing {
            if stack.last().is_some_and(|last| last == name) {
                stack.pop();
            }
        } else {
            let self_close = html[name_start..next_tag_end].trim_end().ends_with('/');
            if !is_void(name) && !self_close {
                stack.push(name.to_string());
                if stack.len() > CONVERSION_MAX_DEPTH {
                    return true;
                }
                if RAW_TEXT.contains(&name) {
                    match raw_text_end(&lower, name, next_tag_end + 1) {
                        Some(end) => {
                            offset = end;
                            continue;
                        }
                        None => break,
                    }
                }
            }
        }
        offset = next_tag_end + 1;
    }
    false
}

pub(crate) fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 1..];
        let semi = tail.find(';').unwrap_or(0);
        if semi == 0 || semi > 10 {
            out.push('&');
            rest = tail;
            continue;
        }
        let key = &tail[..semi];
        let decoded: Option<char> = match key {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => {
                if let Some(hex) = key.strip_prefix("#x").or_else(|| key.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .filter(|c| *c != '\0')
                } else if let Some(dec) = key.strip_prefix('#') {
                    dec.parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .filter(|c| *c != '\0')
                } else {
                    None
                }
            }
        };
        if let Some(ch) = decoded {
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

pub(crate) fn attr_value(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower.get(search_from..).and_then(|s| s.find(name)) {
        let idx = search_from + rel;
        let before_ok = idx == 0
            || lower
                .as_bytes()
                .get(idx - 1)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'<');
        let after = idx + name.len();
        let after_byte = lower.as_bytes().get(after).copied();
        if before_ok && after_byte.is_none_or(|b| b.is_ascii_whitespace() || b == b'=') {
            let after_ws = attrs.get(after..)?.trim_start();
            if !after_ws.starts_with('=') {
                return Some(String::new());
            }
            let val = after_ws.strip_prefix('=')?.trim_start();
            let mut chars = val.chars();
            let first = chars.next()?;
            if first == '"' || first == '\'' {
                let end = chars.as_str().find(first)?;
                return Some(chars.as_str()[..end].to_string());
            }
            let end = chars
                .as_str()
                .find(|c: char| c.is_whitespace())
                .unwrap_or(chars.as_str().len());
            return Some(chars.as_str()[..end].to_string());
        }
        search_from = after;
    }
    None
}

pub(crate) fn is_non_visible(attrs: &str) -> bool {
    if attr_value(attrs, "hidden").is_some() {
        return true;
    }
    if attr_value(attrs, "aria-hidden").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        return true;
    }
    if attr_value(attrs, "style").is_some_and(|style| {
        style.split(';').any(|decl| {
            let Some((prop, val)) = decl.split_once(':') else {
                return false;
            };
            let p = prop.trim().to_ascii_lowercase();
            let v = val
                .trim()
                .to_ascii_lowercase()
                .replace("!important", "")
                .trim()
                .to_string();
            (p == "display" && v == "none")
                || (p == "visibility" && (v == "hidden" || v == "collapse"))
        })
    }) {
        return true;
    }
    false
}
