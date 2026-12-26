//! Turndown-style HTML-to-markdown rendering for `web_fetch` bodies.

pub(crate) use super::web_html_scan::exceeds_conversion_depth;
use super::web_html_scan::{
    attr_value, decode_entities, is_non_visible, raw_text_end, tag_end, RAW_TEXT, VOID_ELEMENTS,
};

const DROP_ELEMENTS: [&str; 6] = ["template", "iframe", "object", "embed", "script", "style"];

fn collapse_ws(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_ws = false;
    for ch in input.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

struct LinkMark {
    pos: usize,
    href: String,
}

struct InlineMark {
    tag: &'static str,
    pos: usize,
}

fn ensure_block_sep(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
    if out.ends_with("\n\n") || out.is_empty() {
        return;
    }
    if out.ends_with('\n') {
        out.push('\n');
    } else {
        out.push_str("\n\n");
    }
}

fn ensure_line_sep(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
    if !out.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
}

fn apply_inline(out: &mut String, start_pos: usize, open: &str, close: &str) {
    if start_pos > out.len() {
        return;
    }
    let inner = out[start_pos..].trim().to_string();
    if inner.is_empty() {
        out.truncate(start_pos);
        return;
    }
    out.truncate(start_pos);
    out.push_str(open);
    out.push_str(&inner);
    out.push_str(close);
}

pub(crate) fn html_to_markdown(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() / 2 + 32);
    let mut links: Vec<LinkMark> = Vec::new();
    let mut inlines: Vec<InlineMark> = Vec::new();
    let mut drop_stack: Vec<String> = Vec::new();
    let mut pre_depth = 0usize;
    let mut offset = 0usize;

    while offset < html.len() {
        let next_lt = html
            .get(offset..)
            .and_then(|s| s.find('<'))
            .map(|p| offset + p);
        let text_end = next_lt.unwrap_or(html.len());
        if text_end > offset && drop_stack.is_empty() {
            let raw = html.get(offset..text_end).unwrap_or("");
            if pre_depth > 0 {
                out.push_str(&decode_entities(raw));
            } else {
                let ws = collapse_ws(&decode_entities(raw));
                if ws == " " && (out.is_empty() || out.ends_with('\n') || out.ends_with(' ')) {
                    // drop whitespace right after block boundary
                } else if !ws.is_empty() {
                    out.push_str(&ws);
                }
            }
        }
        let Some(lt) = next_lt else {
            break;
        };
        if html.get(lt..).is_some_and(|s| s.starts_with("<!--")) {
            match html.get(lt + 4..).and_then(|s| s.find("-->")) {
                Some(end) => {
                    offset = lt + 4 + end + 3;
                    continue;
                }
                None => break,
            }
        }
        let Some(gt) = tag_end(html, lt + 1) else {
            break;
        };
        let tag_token = html.get(lt..=gt).unwrap_or("").to_string();
        let inner_lower = tag_token.to_ascii_lowercase();
        let is_close = inner_lower
            .trim_start_matches('<')
            .trim_start()
            .starts_with('/');
        let name = inner_lower
            .trim_start_matches('<')
            .trim_start_matches('/')
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>();

        if name.is_empty() {
            offset = gt + 1;
            continue;
        }

        if !drop_stack.is_empty() {
            if !is_close && DROP_ELEMENTS.contains(&name.as_str()) {
                drop_stack.push(name);
            } else if is_close && drop_stack.last() == Some(&name) {
                drop_stack.pop();
            }
            offset = gt + 1;
            continue;
        }

        // Enter raw-text removal immediately after open tag.
        if !is_close && DROP_ELEMENTS.contains(&name.as_str()) {
            drop_stack.push(name);
            offset = gt + 1;
            continue;
        }

        if !is_close {
            let attrs = html.get(lt + 1 + name.len()..gt).unwrap_or("");
            let hidden_style = is_non_visible(attrs);
            if hidden_style && !VOID_ELEMENTS.contains(&name.as_str()) && name != "input" {
                if RAW_TEXT.contains(&name.as_str()) {
                    if let Some(end) = raw_text_end(&lower, &name, gt + 1) {
                        offset = end;
                    } else {
                        break;
                    }
                } else {
                    drop_stack.push(name);
                    offset = gt + 1;
                }
                continue;
            } else if hidden_style {
                offset = gt + 1;
                continue;
            }
            if RAW_TEXT.contains(&name.as_str()) {
                if let Some(end) = raw_text_end(&lower, &name, gt + 1) {
                    offset = end;
                    continue;
                } else {
                    break;
                }
            }

            match name.as_str() {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    ensure_block_sep(&mut out);
                    let level: usize = name[1..].parse().unwrap_or(1);
                    out.push_str(&"#".repeat(level));
                    out.push(' ');
                }
                "p" | "div" | "section" | "article" | "header" | "footer" | "main"
                | "blockquote" | "ul" | "ol" => {
                    ensure_block_sep(&mut out);
                }
                "li" => {
                    ensure_line_sep(&mut out);
                    out.push_str("- ");
                }
                "br" => {
                    out.push('\n');
                }
                "hr" => {
                    ensure_block_sep(&mut out);
                    out.push_str("---");
                    ensure_block_sep(&mut out);
                }
                "pre" => {
                    ensure_block_sep(&mut out);
                    out.push_str("```\n");
                    pre_depth += 1;
                }
                "b" | "strong" => {
                    let pos = out.len();
                    inlines.push(InlineMark { tag: "b", pos });
                }
                "em" | "i" => {
                    let pos = out.len();
                    inlines.push(InlineMark { tag: "i", pos });
                }
                "code" if pre_depth == 0 => {
                    let pos = out.len();
                    inlines.push(InlineMark { tag: "code", pos });
                }
                "a" => {
                    let attr_end = tag_token.len().saturating_sub(1);
                    let attr_start = tag_token.len().min(2 + name.len()).min(attr_end);
                    let attrs = tag_token
                        .get(attr_start..attr_end)
                        .unwrap_or("")
                        .to_string();
                    if let Some(href) = attr_value(&attrs, "href") {
                        if !href.is_empty() {
                            links.push(LinkMark {
                                pos: out.len(),
                                href,
                            });
                        }
                    }
                }
                _ => {}
            }
        } else {
            match name.as_str() {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "div" | "section" | "article"
                | "header" | "footer" | "main" | "blockquote" | "ul" | "ol" => {
                    ensure_block_sep(&mut out);
                }
                "li" => {
                    ensure_line_sep(&mut out);
                }
                "pre" => {
                    pre_depth = pre_depth.saturating_sub(1);
                    if pre_depth == 0 {
                        let trimmed_len = out.trim_end_matches(['\n', ' ']).len();
                        out.truncate(trimmed_len);
                        out.push_str("\n```");
                        ensure_block_sep(&mut out);
                    }
                }
                "b" | "strong" | "em" | "i" => {
                    if let Some(idx) = inlines.iter().rposition(|m| {
                        m.tag
                            == if name == "b" || name == "strong" {
                                "b"
                            } else {
                                "i"
                            }
                    }) {
                        let mark = inlines.remove(idx);
                        let (o, c) = if mark.tag == "b" {
                            ("**", "**")
                        } else {
                            ("*", "*")
                        };
                        apply_inline(&mut out, mark.pos, o, c);
                    }
                }
                "code" if pre_depth == 0 => {
                    if let Some(idx) = inlines.iter().rposition(|m| m.tag == "code") {
                        let mark = inlines.remove(idx);
                        apply_inline(&mut out, mark.pos, "`", "`");
                    }
                }
                "a" => {
                    if let Some(mark) = links.pop() {
                        if mark.pos <= out.len() {
                            let text = out[mark.pos..].trim().to_string();
                            out.truncate(mark.pos);
                            if !text.is_empty() {
                                out.push_str(&format!("[{text}]({})", mark.href));
                            } else {
                                out.push_str(&text);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        offset = gt + 1;
    }

    let mut lines: Vec<&str> = Vec::new();
    let mut prev_blank = false;
    for line in out.split('\n') {
        let t = line.trim_end();
        let blank = t.is_empty();
        if blank && prev_blank {
            continue;
        }
        lines.push(t);
        prev_blank = blank;
    }
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_anchor_tag_does_not_panic_and_preserves_markdown() {
        let html = "<a></a><p>body</p><a href=\"https://example.com\">link</a>";
        let md = html_to_markdown(html);
        assert!(md.contains("body"), "paragraph text kept: {md}");
        assert!(
            md.contains("[link](https://example.com)"),
            "attributed link still converted to markdown link: {md}"
        );
    }
}
