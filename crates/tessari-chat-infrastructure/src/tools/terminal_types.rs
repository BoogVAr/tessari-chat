//! Pure terminal render and paging helpers matching `@deepseek-ai/dsh-tool-terminal` render.js.

pub(crate) const TERMINAL_PROMPT_SECTION: &str = "Use a terminal session only when work needs persistent terminal state or interactive stdin; prefer shell/read/write/edit for bounded one-shot operations. Track every terminal session id and close sessions that no longer matter. An inferred_idle or timeout result does not prove the foreground command exited.";

pub const MAX_RESULT_BYTES: usize = 262_144;
pub const MAX_READ_BYTES: usize = 262_144;
pub const SCROLLBACK_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const SCROLLBACK_LINES: usize = 10_000;
const TRUNCATED: &str = "\n[output truncated]";
const MAX_SAFE_INT: f64 = 9_007_199_254_740_991.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStatus {
    Running,
    Exited {
        code: Option<i32>,
        signal: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermSummary {
    pub session_id: String,
    pub name: Option<String>,
    pub kind: String,
    pub status: SessionStatus,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPage {
    pub text: String,
    pub total_lines: i64,
    pub line_begin: i64,
    pub line_end: i64,
    pub truncated: bool,
}

pub fn render_spawn(
    session_id: &str,
    name: Option<&str>,
    kind: &str,
    motd: &str,
    max_bytes: usize,
) -> String {
    let label = match name {
        Some(n) => format!("{session_id} ({n})"),
        None => session_id.to_string(),
    };
    let prefix = format!("started terminal session {label} [type: {kind}]\n");
    let body = if motd.is_empty() {
        "(no startup output)"
    } else {
        motd
    };
    let complete = format!("{prefix}{body}");
    if complete.len() <= max_bytes {
        complete
    } else {
        fit_with_prefix(&prefix, body, max_bytes)
    }
}

pub fn render_send(
    viewport: &str,
    wait_reason: &str,
    status: &SessionStatus,
    truncated: bool,
    max_bytes: usize,
) -> String {
    let body = if viewport.is_empty() {
        "(no new output)"
    } else {
        viewport
    };
    let st = session_status_text(status);
    bound_body_with_suffix(
        body,
        &format!("\n[wait: {wait_reason}]\n[session: {st}]"),
        truncated,
        max_bytes,
    )
}

pub fn render_read(
    text: &str,
    line_begin: i64,
    line_end: i64,
    total_lines: i64,
    truncated: bool,
    max_bytes: usize,
) -> String {
    let body = if text.is_empty() {
        "(no retained output)"
    } else {
        text
    };
    bound_body_with_suffix(
        body,
        &format!("\n[lines: {line_begin}-{line_end} of {total_lines}]"),
        truncated,
        max_bytes,
    )
}

pub fn render_list(sessions: &[TermSummary], max_bytes: usize) -> String {
    if sessions.is_empty() {
        return "(no terminal sessions)".to_string();
    }
    let lines: Vec<String> = sessions
        .iter()
        .map(|s| {
            let name = match &s.name {
                Some(n) => format!(" ({n})"),
                None => String::new(),
            };
            let pid = match s.pid {
                Some(p) => format!(" pid={p}"),
                None => String::new(),
            };
            format!(
                "{}{name} [{}] {}{pid}",
                s.session_id,
                s.kind,
                session_status_text(&s.status)
            )
        })
        .collect();
    bound_body_with_suffix(&lines.join("\n"), "", false, max_bytes)
}

pub fn session_status_text(status: &SessionStatus) -> String {
    match status {
        SessionStatus::Running => "running".to_string(),
        SessionStatus::Exited { code, signal } => {
            let c = code
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".to_string());
            let s = signal.clone().unwrap_or_else(|| "null".to_string());
            format!("exited code={c} signal={s}")
        }
    }
}

pub fn read_page(
    text: &str,
    offset: Option<f64>,
    count: Option<f64>,
    scrollback_truncated: bool,
    max_read_bytes: usize,
) -> Result<ReadPage, String> {
    let off_f = offset.unwrap_or(0.0);
    if !off_f.is_finite() || off_f.fract() != 0.0 || off_f < 0.0 || off_f > MAX_SAFE_INT {
        return Err("PTY read offset must be a non-negative safe integer".to_string());
    }
    let cnt_f = count.unwrap_or(500.0);
    if !cnt_f.is_finite() || cnt_f.fract() != 0.0 || cnt_f <= 0.0 || cnt_f > MAX_SAFE_INT {
        return Err("PTY read count must be a positive safe integer".to_string());
    }
    let off = off_f.to_string().parse::<i64>().unwrap_or(0);
    let cnt = cnt_f.to_string().parse::<i64>().unwrap_or(0);
    let lines: Vec<&str> = text.split('\n').collect();
    let total_lines = if text.is_empty() {
        0
    } else {
        i64::try_from(lines.len()).unwrap_or(i64::MAX)
    };
    if off >= total_lines {
        return Ok(ReadPage {
            text: String::new(),
            total_lines,
            line_begin: off,
            line_end: off,
            truncated: scrollback_truncated,
        });
    }
    let end = total_lines - off;
    let start = (end - cnt).max(0);
    let s = usize::try_from(start).unwrap_or(0).min(lines.len());
    let e = usize::try_from(end).unwrap_or(lines.len()).min(lines.len());
    let joined = lines[s..e].join("\n");
    let (bounded, tail_trimmed) = utf8_tail_bounded(&joined, max_read_bytes);
    let returned_lines = if bounded.is_empty() {
        0
    } else {
        i64::try_from(bounded.split('\n').count()).unwrap_or(0)
    };
    Ok(ReadPage {
        text: bounded,
        total_lines,
        line_begin: off,
        line_end: off.saturating_add(returned_lines),
        truncated: scrollback_truncated || tail_trimmed,
    })
}

pub fn bound_terminal_text(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    if TRUNCATED.len() >= max_bytes {
        return utf8_tail_bounded(TRUNCATED, max_bytes).0;
    }
    format!(
        "{}{}",
        utf8_head_bounded(text, max_bytes - TRUNCATED.len()),
        TRUNCATED
    )
}

fn fit_with_suffix(content: &str, suffix: &str, max_bytes: usize) -> String {
    if suffix.len() >= max_bytes {
        return utf8_tail_bounded(suffix, max_bytes).0;
    }
    format!(
        "{}{}",
        utf8_tail_bounded(content, max_bytes - suffix.len()).0,
        suffix
    )
}

fn fit_with_prefix(prefix: &str, content: &str, max_bytes: usize) -> String {
    let fixed = format!("{prefix}{TRUNCATED}");
    if fixed.len() >= max_bytes {
        return utf8_head_bounded(&fixed, max_bytes);
    }
    let body = utf8_tail_bounded(content, max_bytes - fixed.len()).0;
    format!("{prefix}{body}{TRUNCATED}")
}

fn bound_body_with_suffix(
    content: &str,
    metadata: &str,
    upstream_truncated: bool,
    max_bytes: usize,
) -> String {
    let complete = format!(
        "{content}{metadata}{}",
        if upstream_truncated { TRUNCATED } else { "" }
    );
    if complete.len() <= max_bytes {
        return complete;
    }
    fit_with_suffix(content, &format!("{metadata}{TRUNCATED}"), max_bytes)
}

fn utf8_head_bounded(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s[..cut].to_string()
}

pub(crate) fn utf8_tail_bounded(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    (s[start..].to_string(), true)
}

pub fn signal_number(sig: &str) -> Option<i32> {
    match sig {
        "SIGHUP" => Some(1),
        "SIGINT" => Some(2),
        "SIGKILL" => Some(9),
        "SIGTERM" => Some(15),
        "SIGTSTP" => Some(18),
        _ => None,
    }
}

pub fn signal_name(num: i32) -> String {
    match num {
        1 => "SIGHUP".to_string(),
        2 => "SIGINT".to_string(),
        9 => "SIGKILL".to_string(),
        15 => "SIGTERM".to_string(),
        18 => "SIGTSTP".to_string(),
        3 => "SIGQUIT".to_string(),
        4 => "SIGILL".to_string(),
        11 => "SIGSEGV".to_string(),
        other => format!("SIG{other}"),
    }
}
