//! Compact unified-diff previews for `write` and `edit` tool rows.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Added,
    Removed,
    Context,
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(serde::Deserialize)]
struct FileArgs {
    #[serde(default)]
    old_string: Option<String>,
    #[serde(default)]
    new_string: Option<String>,
    #[serde(default)]
    content: Option<String>,
}

pub fn tool_diff_preview(name: &str, arguments: &str, expanded: bool) -> Option<Vec<DiffLine>> {
    let args: FileArgs = serde_json::from_str(arguments).ok()?;
    match name {
        "write" => write_preview(&args.content?, expanded),
        "edit" => {
            let old = args.old_string?;
            let new = args.new_string?;
            if old == new {
                return None;
            }
            edit_preview(&old, &new, expanded)
        }
        _ => None,
    }
}

fn write_preview(content: &str, expanded: bool) -> Option<Vec<DiffLine>> {
    let rows: Vec<&str> = content.lines().collect();
    if rows.is_empty() {
        return None;
    }
    let total = rows.len();
    if !expanded {
        if total <= 8 {
            return Some(
                rows.into_iter()
                    .map(|r| DiffLine {
                        kind: DiffKind::Added,
                        text: r.to_string(),
                    })
                    .collect(),
            );
        }
        let mut out: Vec<DiffLine> = Vec::with_capacity(7);
        for r in &rows[..3] {
            out.push(DiffLine {
                kind: DiffKind::Added,
                text: (*r).to_string(),
            });
        }
        out.push(DiffLine {
            kind: DiffKind::Gap,
            text: format!(
                "{} lines hidden - click row to expand",
                total.saturating_sub(6)
            ),
        });
        for r in &rows[total - 3..] {
            out.push(DiffLine {
                kind: DiffKind::Added,
                text: (*r).to_string(),
            });
        }
        return Some(out);
    }
    let cap = total.min(100);
    let mut out: Vec<DiffLine> = rows[..cap]
        .iter()
        .map(|r| DiffLine {
            kind: DiffKind::Added,
            text: (*r).to_string(),
        })
        .collect();
    if total > cap {
        out.push(DiffLine {
            kind: DiffKind::Gap,
            text: format!("{} more lines in file", total - cap),
        });
    }
    Some(out)
}

fn edit_preview(old: &str, new: &str, expanded: bool) -> Option<Vec<DiffLine>> {
    let a: Vec<&str> = old.split('\n').collect();
    let b: Vec<&str> = new.split('\n').collect();
    let ops = line_diff_ops(&a, &b);
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| op.kind != DiffKind::Context)
        .map(|(i, _)| i)
        .collect();
    if changed.is_empty() {
        return None;
    }

    // Merge change windows with 2 unchanged context lines of margin on each side.
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for pos in changed {
        let start = pos.saturating_sub(2);
        let end = (pos + 3).min(ops.len());
        if let Some(last) = ranges.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        ranges.push((start, end));
    }

    let mut out: Vec<DiffLine> = Vec::new();
    let mut prev_end = 0usize;
    for (start, end) in ranges {
        if start > prev_end {
            let hidden = start - prev_end;
            out.push(DiffLine {
                kind: DiffKind::Gap,
                text: format!("{hidden} unchanged lines"),
            });
        }
        out.extend(ops[start..end].iter().cloned());
        prev_end = end;
    }
    if prev_end < ops.len() {
        let hidden = ops.len() - prev_end;
        out.push(DiffLine {
            kind: DiffKind::Gap,
            text: format!("{hidden} unchanged lines"),
        });
    }

    if !expanded && out.len() > 8 {
        let mut compact: Vec<DiffLine> = Vec::new();
        let mut non_gap = 0usize;
        for line in out {
            if line.kind != DiffKind::Gap {
                non_gap += 1;
                if non_gap > 6 {
                    compact.push(DiffLine {
                        kind: DiffKind::Gap,
                        text: "more diff - click row to expand".to_string(),
                    });
                    break;
                }
            }
            compact.push(line);
        }
        return Some(compact);
    }
    Some(out)
}

fn line_diff_ops(a: &[&str], b: &[&str]) -> Vec<DiffLine> {
    let n = a.len();
    let m = b.len();
    if n.saturating_mul(m) > 200_000 {
        let mut out: Vec<DiffLine> = a
            .iter()
            .map(|r| DiffLine {
                kind: DiffKind::Removed,
                text: (*r).to_string(),
            })
            .collect();
        out.extend(b.iter().map(|r| DiffLine {
            kind: DiffKind::Added,
            text: (*r).to_string(),
        }));
        return out;
    }
    let width = m + 1;
    let mut lcs = vec![0usize; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * width + j] = if a[i] == b[j] {
                lcs[(i + 1) * width + (j + 1)] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + (j + 1)])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push(DiffLine {
                kind: DiffKind::Context,
                text: a[i].to_string(),
            });
            i += 1;
            j += 1;
        } else if lcs[(i + 1) * width + j] >= lcs[i * width + (j + 1)] {
            ops.push(DiffLine {
                kind: DiffKind::Removed,
                text: a[i].to_string(),
            });
            i += 1;
        } else {
            ops.push(DiffLine {
                kind: DiffKind::Added,
                text: b[j].to_string(),
            });
            j += 1;
        }
    }
    while i < n {
        ops.push(DiffLine {
            kind: DiffKind::Removed,
            text: a[i].to_string(),
        });
        i += 1;
    }
    while j < m {
        ops.push(DiffLine {
            kind: DiffKind::Added,
            text: b[j].to_string(),
        });
        j += 1;
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_diff_shows_changed_lines_and_hides_unchanged_middle() {
        let old_lines: Vec<String> = (0..30).map(|i| format!("line {i}")).collect();
        let mut new_lines = old_lines.clone();
        new_lines[0] = "changed top".to_string();
        new_lines[29] = "changed bottom".to_string();
        let args = serde_json::json!({
            "file_path": "src/a.rs",
            "old_string": old_lines.join("\n"),
            "new_string": new_lines.join("\n")
        })
        .to_string();
        let lines = tool_diff_preview("edit", &args, true).expect("edit diff");
        assert!(
            lines
                .iter()
                .any(|l| l.kind == DiffKind::Removed && l.text == "line 0"),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.kind == DiffKind::Added && l.text == "changed bottom"),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.kind == DiffKind::Gap),
            "unchanged middle hidden: {lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l.text == "line 15"),
            "middle context line hidden: {lines:?}"
        );
    }

    #[test]
    fn write_diff_preview_shows_sample_lines_and_expands_on_open() {
        let content: String = (0..40).map(|i| format!("row {i}\n")).collect();
        let args = serde_json::json!({"file_path": "src/new.rs", "content": content}).to_string();
        let preview = tool_diff_preview("write", &args, false).expect("write preview");
        let added_preview = preview.iter().filter(|l| l.kind == DiffKind::Added).count();
        assert!(
            added_preview <= 6,
            "preview must be compact, got {added_preview}"
        );
        assert!(
            preview.iter().any(|l| l.kind == DiffKind::Gap),
            "{preview:?}"
        );
        let full = tool_diff_preview("write", &args, true).expect("expanded write");
        let added_full = full.iter().filter(|l| l.kind == DiffKind::Added).count();
        assert!(
            added_full > added_preview,
            "expanded shows more lines ({added_full} vs {added_preview})"
        );
    }

    #[test]
    fn non_file_tools_or_bad_args_return_none() {
        assert!(tool_diff_preview("bash", r#"{"command":"ls"}"#, true).is_none());
        assert!(tool_diff_preview("write", "not-json", true).is_none());
    }
}
