//! dsh `glob` and `grep` over `rg` (`rg_runner`) inside resolved sandbox roots.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::rg_runner::{rg_binary, run_rg, stderr_tail};

const GLOB_MAX_RESULTS: usize = 100;
const GREP_MAX_MATCHES: usize = 250;
const GREP_MAX_LINE_BYTES: usize = 2_000;
const SEARCH_TIMEOUT: Duration = Duration::from_millis(30_000);
const GLOB_VCS_EXCLUDES: &[&str] = &[".git", ".svn", ".hg", ".bzr", ".jj", ".sl"];

#[derive(Debug, Deserialize)]
struct RgJsonRecord {
    #[serde(rename = "type")]
    kind: String,
    data: Option<RgJsonData>,
}

#[derive(Debug, Deserialize)]
struct RgJsonData {
    path: Option<RgTextField>,
    line_number: Option<u64>,
    lines: Option<RgLines>,
}

#[derive(Debug, Deserialize)]
struct RgTextField {
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RgLines {
    text: Option<String>,
    bytes: Option<String>,
}

fn to_workdir_relative(line: &str, workdir: &Path) -> String {
    let p = Path::new(line);
    if p.is_absolute() {
        if let Ok(rel) = p.strip_prefix(workdir) {
            let s = rel.to_string_lossy().replace('\\', "/");
            if !s.is_empty() {
                return s;
            }
        }
        return line.to_string();
    }
    line.to_string()
}

/// dsh `glob`: files matching glob pattern (`rg --files`, hidden+ignored, VCS pruned, max 100).
pub fn glob(args: &Value, roots: &[PathBuf]) -> Result<String, String> {
    let workdir = roots
        .first()
        .ok_or_else(|| "no working directory".to_string())?;
    let pattern = args
        .get("pattern")
        .and_then(Value::as_str)
        .ok_or_else(|| "pattern must be a string".to_string())?;
    if pattern.trim().is_empty() {
        return Err("pattern must be a non-empty string".to_string());
    }
    let path_arg = match args.get("path").and_then(Value::as_str) {
        None => None,
        Some(p) if p.trim().is_empty() => {
            return Err("path must be a non-empty string when given".to_string());
        }
        Some(p) => Some(super::resolve_inside(roots, p)?),
    };

    let mut argv: Vec<String> = vec![
        "--files".to_string(),
        format!("--glob={pattern}"),
        "--sort=modified".to_string(),
        "--no-ignore".to_string(),
        "--hidden".to_string(),
    ];
    for name in GLOB_VCS_EXCLUDES {
        argv.push(format!("--glob=!**/{name}"));
        argv.push(format!("--glob=!**/{name}/**"));
    }
    if let Some(p) = &path_arg {
        argv.push("--".to_string());
        argv.push(p.display().to_string());
    }

    let rg = rg_binary()?;
    let run = run_rg(&rg, &argv, workdir, SEARCH_TIMEOUT)?;
    if run.timed_out {
        return Err("glob timed out after 30000ms; narrow pattern or path".to_string());
    }
    if run.overflow {
        return Err("glob result exceeded output cap; narrow pattern or path".to_string());
    }
    if run.code == 1 {
        return Ok("No files found".to_string());
    }
    if run.code != 0 {
        return Err(format!("glob failed: {}", stderr_tail(&run.stderr, 1_500)));
    }
    let paths: Vec<String> = run
        .stdout
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| to_workdir_relative(l, workdir))
        .collect();
    if paths.is_empty() {
        return Ok("No files found".to_string());
    }
    if paths.len() <= GLOB_MAX_RESULTS {
        return Ok(paths.join("\n"));
    }
    let seen = paths.len();
    let kept: Vec<String> = paths.into_iter().take(GLOB_MAX_RESULTS).collect();
    Ok(format!(
        "{}\n\n(Showing {} of {seen} paths. The complete result could not be saved; narrow pattern or path to see more.)",
        kept.join("\n"),
        kept.len()
    ))
}

fn validate_include(include: &str) -> Result<(), String> {
    if include.trim().is_empty() {
        return Err("include must be a non-empty glob when given".to_string());
    }
    if include.starts_with('!') {
        return Err(
            "include must be a positive glob filter; negated patterns (\"!…\") are not supported"
                .to_string(),
        );
    }
    let mut brace_depth = 0i32;
    for ch in include.chars() {
        if ch == '{' {
            brace_depth = brace_depth.saturating_add(1);
        } else if ch == '}' {
            brace_depth = (brace_depth - 1).max(0);
        } else if ch == ',' && brace_depth == 0 {
            return Err(
                "include must be one glob, not a comma-separated list (use {a,b} alternation instead)"
                    .to_string(),
            );
        }
    }
    Ok(())
}

fn preview_line(line: &str) -> String {
    if line.len() <= GREP_MAX_LINE_BYTES {
        return line.to_string();
    }
    let cut = (0..=GREP_MAX_LINE_BYTES)
        .rev()
        .find(|i| line.is_char_boundary(*i))
        .unwrap_or(0);
    format!("{} (line truncated)", &line[..cut])
}

/// dsh `grep`: ripgrep regex (`rg --json`) with `path`/`include`, grouped matches, max 250.
pub fn grep(args: &Value, roots: &[PathBuf]) -> Result<String, String> {
    let workdir = roots
        .first()
        .ok_or_else(|| "no working directory".to_string())?;
    let pattern = args
        .get("pattern")
        .and_then(Value::as_str)
        .ok_or_else(|| "pattern must be a non-empty string".to_string())?;
    if pattern.is_empty() {
        return Err("pattern must be a non-empty string".to_string());
    }
    let path_str = match args.get("path").and_then(Value::as_str) {
        None => None,
        Some(p) if p.trim().is_empty() => {
            return Err("path must be a non-empty string when given".to_string());
        }
        Some(p) => Some(p),
    };
    let path_arg = match path_str {
        Some(p) => Some(super::resolve_inside(roots, p)?),
        None => None,
    };
    let include = args.get("include").and_then(Value::as_str);
    if let Some(inc) = include {
        validate_include(inc)?;
    }

    let mut argv: Vec<String> = vec!["--json".to_string(), format!("--regexp={pattern}")];
    if let Some(inc) = include {
        argv.push(format!("--glob={inc}"));
    }
    if let Some(p) = &path_arg {
        argv.push("--".to_string());
        argv.push(p.display().to_string());
    }

    let rg = rg_binary()?;
    let run = run_rg(&rg, &argv, workdir, SEARCH_TIMEOUT)?;
    if run.timed_out {
        return Err("grep timed out after 30000ms; narrow pattern, path, or include".to_string());
    }
    if run.overflow {
        return Err(
            "grep output exceeded raw output cap; narrow pattern, path, or include".to_string(),
        );
    }
    if run.code != 0 && run.code != 1 {
        let tail = stderr_tail(&run.stderr, 1_500);
        if tail.contains("regex parse error") {
            return Err(format!("invalid regular expression: {tail}"));
        }
        return Err(format!("grep failed: {tail}"));
    }
    if run.code == 1 {
        return Ok("No matches found".to_string());
    }

    let mut seen: u64 = 0;
    let mut kept: Vec<(String, u64, String)> = Vec::with_capacity(GREP_MAX_MATCHES);
    for raw in run.stdout.split('\n').filter(|l| !l.is_empty()) {
        let rec: RgJsonRecord = serde_json::from_str(raw).map_err(|e| {
            format!("grep received malformed ripgrep --json output (a line is not JSON: {e})")
        })?;
        if rec.kind != "match" {
            continue;
        }
        let data = rec.data.ok_or_else(|| {
            "grep received malformed ripgrep --json output (a match record has no data)".to_string()
        })?;
        let path = data.path.and_then(|p| p.text).ok_or_else(|| {
            "grep received malformed ripgrep --json output (a match record has no path text)"
                .to_string()
        })?;
        let line_number = data.line_number.ok_or_else(|| {
            "grep received malformed ripgrep --json output (a match record has no line number)"
                .to_string()
        })?;
        let lines = data.lines.ok_or_else(|| {
            "grep received malformed ripgrep --json output (a match record has no line content)"
                .to_string()
        })?;
        let line = if let Some(text) = lines.text {
            text.strip_suffix("\r\n")
                .or_else(|| text.strip_suffix('\n'))
                .unwrap_or(&text)
                .to_string()
        } else if lines.bytes.is_some() {
            "(line is not valid UTF-8)".to_string()
        } else {
            return Err(
                "grep received malformed ripgrep --json output (a match record has neither line text nor bytes)"
                    .to_string(),
            );
        };
        seen = seen.saturating_add(1);
        if kept.len() < GREP_MAX_MATCHES {
            kept.push((
                to_workdir_relative(&path, workdir),
                line_number,
                preview_line(&line),
            ));
        }
    }

    if seen == 0 {
        return Ok("No matches found".to_string());
    }
    // Group retained matches by file in first-seen order (dsh formatGrepMatches).
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for (path, line_no, text) in &kept {
        let row = format!("Line {line_no}: {text}");
        if let Some(idx) = groups.iter().position(|(p, _)| p == path) {
            if let Some(group) = groups.get_mut(idx) {
                group.1.push(row);
            }
        } else {
            groups.push((path.clone(), vec![row]));
        }
    }
    let body = groups
        .iter()
        .map(|(p, rows)| format!("{p}\n{}", rows.join("\n")))
        .collect::<Vec<_>>()
        .join("\n\n");
    let max_matches_u64 = u64::try_from(GREP_MAX_MATCHES).unwrap_or(250);
    if seen > max_matches_u64 {
        return Ok(format!(
            "Found {} of {seen} matches\n\n{body}\n\n(The complete result could not be saved; narrow pattern, path, or include to see more.)",
            kept.len()
        ));
    }
    let noun = if seen == 1 { "match" } else { "matches" };
    Ok(format!("Found {seen} {noun}\n\n{body}"))
}
