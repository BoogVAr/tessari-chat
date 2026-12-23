//! Executors for the search and comparison tools. Paths arrive already
//! resolved inside the chat's working directory by the dispatch layer.

use std::path::{Path, PathBuf};

const MAX_WALK_DEPTH: usize = 12;
const MAX_WALK_ENTRIES: usize = 50_000;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_FIND_RESULTS: usize = 200;
const MAX_DIFF_LINES: usize = 400;
const MAX_DIFF_CELLS: usize = 4_000_000;

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if depth > MAX_WALK_DEPTH || out.len() >= MAX_WALK_ENTRIES {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        out.push(path.clone());
        if path.is_dir() {
            walk(&path, depth.saturating_add(1), out)?;
        }
    }
    Ok(())
}

pub fn find_files(root: &Path, start: &Path, pattern: &str) -> Result<String, String> {
    if pattern.is_empty() {
        return Err("pattern must not be empty".to_string());
    }
    let needle = pattern.to_lowercase();
    let mut paths = Vec::new();
    walk(start, 0, &mut paths)?;
    let mut matches = Vec::new();
    for path in paths {
        if matches.len() >= MAX_FIND_RESULTS {
            break;
        }
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if name.to_lowercase().contains(&needle) {
            let shown = path.strip_prefix(root).unwrap_or(&path);
            let suffix = if path.is_dir() { "/" } else { "" };
            matches.push(format!("{}{suffix}", shown.display()));
        }
    }
    Ok(if matches.is_empty() {
        "(no matches)".to_string()
    } else {
        matches.join("\n")
    })
}

pub fn search_in_files(
    root: &Path,
    start: &Path,
    query: &str,
    extension: Option<&str>,
    max_results: usize,
) -> Result<String, String> {
    if query.is_empty() {
        return Err("query must not be empty".to_string());
    }
    let needle = query.to_lowercase();
    let ext = extension.map(|e| e.trim_start_matches('.').to_lowercase());
    let mut paths = Vec::new();
    walk(start, 0, &mut paths)?;
    let mut results = Vec::new();
    let mut truncated = false;
    'outer: for path in paths {
        if !path.is_file() {
            continue;
        }
        if let Some(ext) = &ext {
            let matches_ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .as_deref()
                == Some(ext.as_str());
            if !matches_ext {
                continue;
            }
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let shown = path.strip_prefix(root).unwrap_or(&path);
        for (idx, line) in content.lines().enumerate() {
            if line.to_lowercase().contains(&needle) {
                if results.len() >= max_results {
                    truncated = true;
                    break 'outer;
                }
                let lineno = u64::try_from(idx).unwrap_or(u64::MAX).saturating_add(1);
                results.push(format!("{}:{lineno}: {}", shown.display(), line.trim()));
            }
        }
    }
    let mut out = results.join("\n");
    if out.is_empty() {
        out = "(no matches)".to_string();
    }
    if truncated {
        out.push_str("\n... (truncated)");
    }
    Ok(out)
}

pub fn diff_files(path_a: &Path, path_b: &Path) -> Result<String, String> {
    let read = |path: &Path| -> Result<Vec<String>, String> {
        let size = std::fs::metadata(path)
            .map_err(|error| error.to_string())?
            .len();
        if size > MAX_FILE_BYTES {
            return Err(format!(
                "file is too large to diff ({size} bytes, cap {MAX_FILE_BYTES})"
            ));
        }
        std::fs::read_to_string(path)
            .map(|content| content.lines().map(str::to_string).collect())
            .map_err(|error| error.to_string())
    };
    let a = read(path_a)?;
    let b = read(path_b)?;
    if a == b {
        return Ok("files are identical".to_string());
    }
    // Trim the common head and tail so the LCS table only covers the
    // region that actually changed.
    let mut start = 0;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    let mut end_a = a.len();
    let mut end_b = b.len();
    while end_a > start && end_b > start && a[end_a - 1] == b[end_b - 1] {
        end_a -= 1;
        end_b -= 1;
    }
    let a_mid = &a[start..end_a];
    let b_mid = &b[start..end_b];
    if a_mid.len().saturating_mul(b_mid.len()) > MAX_DIFF_CELLS {
        return Err("changed region is too large to diff".to_string());
    }
    let table = lcs_table(a_mid, b_mid);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a_mid.len() || j < b_mid.len() {
        if out.len() >= MAX_DIFF_LINES {
            out.push("... (diff truncated)".to_string());
            break;
        }
        if i < a_mid.len() && j < b_mid.len() && a_mid[i] == b_mid[j] {
            out.push(format!("  {}", a_mid[i]));
            i += 1;
            j += 1;
        } else if j < b_mid.len()
            && (i == a_mid.len() || table[i][j.saturating_add(1)] >= table[i.saturating_add(1)][j])
        {
            out.push(format!("+ {}", b_mid[j]));
            j += 1;
        } else {
            out.push(format!("- {}", a_mid[i]));
            i += 1;
        }
    }
    Ok(format!(
        "--- {}\n+++ {}\n{}",
        path_a.display(),
        path_b.display(),
        out.join("\n")
    ))
}

fn lcs_table(a: &[String], b: &[String]) -> Vec<Vec<usize>> {
    let mut table = vec![vec![0usize; b.len().saturating_add(1)]; a.len().saturating_add(1)];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1].saturating_add(1)
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_and_search_and_diff() {
        let dir = std::env::temp_dir().join(format!("chat-tools-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.join("README.md"), "# demo\n").unwrap();

        let found = find_files(&dir, &dir, "main").unwrap();
        assert!(found.contains("main.rs"), "found: {found}");
        let none = find_files(&dir, &dir, "zzz").unwrap();
        assert_eq!(none, "(no matches)");

        let hits = search_in_files(&dir, &dir, "fn main", Some("rs"), 10).unwrap();
        assert!(hits.contains("main.rs:1"), "hits: {hits}");
        let filtered = search_in_files(&dir, &dir, "demo", Some("rs"), 10).unwrap();
        assert_eq!(filtered, "(no matches)");

        let other = dir.join("src/copy.rs");
        std::fs::write(&other, "fn main() { println!(\"x\"); }\n").unwrap();
        let diff = diff_files(&dir.join("src/main.rs"), &other).unwrap();
        assert!(diff.contains('+'), "diff: {diff}");
        let same = diff_files(&dir.join("src/main.rs"), &dir.join("src/main.rs")).unwrap();
        assert_eq!(same, "files are identical");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
