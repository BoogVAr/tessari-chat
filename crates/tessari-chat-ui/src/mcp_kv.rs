//! Pure key-value pair <-> line serialization helpers for MCP env and header editors.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KvKind {
    Env,
    Headers,
}

pub fn parse_kv_rows_loose(text: &str, kind: KvKind) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match kind {
            KvKind::Env => match line.split_once('=') {
                Some((k, v)) => rows.push((k.trim().to_string(), v.to_string())),
                None => rows.push((line.trim().to_string(), String::new())),
            },
            KvKind::Headers => match line.split_once(':') {
                Some((k, v)) => rows.push((k.trim().to_string(), v.trim().to_string())),
                None => rows.push((line.trim().to_string(), String::new())),
            },
        }
    }
    rows
}

pub fn serialize_kv_rows(kind: KvKind, rows: &[(String, String)]) -> String {
    let mut out: Vec<String> = Vec::new();
    for (k, v) in rows {
        let kt = k.trim();
        if kt.is_empty() && v.is_empty() {
            continue;
        }
        match kind {
            KvKind::Env => out.push(format!("{kt}={v}")),
            KvKind::Headers => out.push(format!("{kt}: {}", v.trim_end())),
        }
    }
    out.join("\n")
}
