//! Executors for the filesystem tools. Every path arrives already
//! resolved inside the chat's working directory by the dispatch layer
//! (`super::resolve_inside`); these functions never see an outside path.

use std::path::Path;

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LIST_ENTRIES: usize = 500;
const MAX_WALK_DEPTH: usize = 12;
const MAX_WALK_ENTRIES: usize = 50_000;

pub fn list_files(dir: &Path, recursive: bool) -> Result<String, String> {
    let mut lines = Vec::new();
    collect_listing(dir, recursive, 0, &mut lines)?;
    Ok(if lines.is_empty() {
        // An empty directory is a dead end the model cannot resolve on its
        // own: probing again returns the same answer forever (seen in the
        // event log — rounds of get_working_dir/list_files loops until the
        // round cap). Naming the exit gives the model a concrete next step.
        "(empty) — the working directory has no files. If you expected project files here, stop probing and ASK THE USER which folder the chat should work in.".to_string()
    } else {
        lines.join("\n")
    })
}

fn collect_listing(
    dir: &Path,
    recursive: bool,
    depth: usize,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    if depth > MAX_WALK_DEPTH || lines.len() >= MAX_LIST_ENTRIES {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let suffix = if path.is_dir() { "/" } else { "" };
        lines.push(format!("{name}{suffix}"));
        if recursive && path.is_dir() {
            collect_listing(&path, recursive, depth.saturating_add(1), lines)?;
        }
    }
    Ok(())
}

pub fn read_file(path: &Path) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("not a file: {}", path.display()));
    }
    let size = std::fs::metadata(path)
        .map_err(|error| error.to_string())?
        .len();
    if size > MAX_READ_BYTES {
        return Err(format!(
            "file is too large to read whole ({size} bytes, cap {MAX_READ_BYTES})"
        ));
    }
    std::fs::read_to_string(path).map_err(|error| error.to_string())
}

pub fn read_lines(path: &Path, start_line: u64, end_line: u64) -> Result<String, String> {
    let content = read_file(path)?;
    let mut out: Vec<String> = Vec::new();
    let mut total_lines: u64 = 0;
    for (idx, line) in content.lines().enumerate() {
        let lineno = u64::try_from(idx).unwrap_or(u64::MAX).saturating_add(1);
        total_lines = lineno;
        if (start_line..=end_line).contains(&lineno) {
            if out.len() >= 500 {
                out.push("... (truncated)".to_string());
                break;
            }
            out.push(format!("{lineno}: {line}"));
        }
    }
    if start_line > total_lines {
        return Err(format!("file has {total_lines} lines"));
    }
    Ok(out.join("\n"))
}

pub fn head_file(path: &Path, n: usize) -> Result<String, String> {
    let content = read_file(path)?;
    Ok(content.lines().take(n).collect::<Vec<_>>().join("\n"))
}

pub fn tail_file(path: &Path, n: usize) -> Result<String, String> {
    let content = read_file(path)?;
    let lines: Vec<&str> = content.lines().collect();
    let skip = lines.len().saturating_sub(n);
    Ok(lines[skip..].join("\n"))
}

pub fn count_lines(path: &Path) -> Result<String, String> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut count: u64 = 0;
    for line in BufReader::new(file).lines() {
        line.map_err(|error| error.to_string())?;
        count = count
            .checked_add(1)
            .ok_or_else(|| "line count overflow".to_string())?;
    }
    Ok(format!("{count}"))
}

pub fn file_info(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|error| error.to_string())?;
    let kind = if meta.is_dir() {
        "directory"
    } else if meta.is_file() {
        "file"
    } else {
        "other"
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| format_unix_utc(duration.as_secs()))
        .unwrap_or_default();
    Ok(format!(
        "type: {kind}\nsize_bytes: {}\nmodified: {modified}",
        meta.len()
    ))
}

pub fn file_exists(path: &Path) -> String {
    if path.is_file() {
        "file".to_string()
    } else if path.is_dir() {
        "directory".to_string()
    } else {
        "missing".to_string()
    }
}

pub fn write_file(path: &Path, content: &str) -> Result<String, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, content).map_err(|error| error.to_string())?;
    Ok(format!("written {} bytes", content.len()))
}

pub fn append_file(path: &Path, content: &str) -> Result<String, String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(content.as_bytes())
        .map_err(|error| error.to_string())?;
    Ok(format!("appended {} bytes", content.len()))
}

pub fn edit_file(
    path: &Path,
    old_text: &str,
    new_text: &str,
    replace_all: bool,
) -> Result<String, String> {
    if old_text.is_empty() {
        return Err("old_text must not be empty".to_string());
    }
    let content = read_file(path)?;
    let occurrences = content.matches(old_text).count();
    if occurrences == 0 {
        return Err("old_text not found".to_string());
    }
    if !replace_all && occurrences > 1 {
        return Err(format!(
            "old_text occurs {occurrences} times; set all=true to replace every occurrence"
        ));
    }
    let limit = if replace_all { usize::MAX } else { 1 };
    let updated = content.replacen(old_text, new_text, limit);
    std::fs::write(path, &updated).map_err(|error| error.to_string())?;
    Ok(format!(
        "replaced {occurrences} occurrence(s), file now {} bytes",
        updated.len()
    ))
}

pub fn create_dir(path: &Path) -> Result<String, String> {
    std::fs::create_dir_all(path).map_err(|error| error.to_string())?;
    Ok(format!("created {}", path.display()))
}

pub fn delete_file(path: &Path) -> Result<String, String> {
    if path.is_dir() {
        std::fs::remove_dir(path).map_err(|error| error.to_string())?;
    } else {
        std::fs::remove_file(path).map_err(|error| error.to_string())?;
    }
    Ok(format!("deleted {}", path.display()))
}

pub fn move_file(from: &Path, to: &Path) -> Result<String, String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::rename(from, to).map_err(|error| error.to_string())?;
    Ok(format!("moved {} -> {}", from.display(), to.display()))
}

pub fn copy_file(from: &Path, to: &Path) -> Result<String, String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = std::fs::copy(from, to).map_err(|error| error.to_string())?;
    Ok(format!(
        "copied {} -> {} ({} bytes)",
        from.display(),
        to.display(),
        bytes
    ))
}

pub fn dir_tree(dir: &Path, max_depth: usize) -> Result<String, String> {
    let mut lines = Vec::new();
    tree_lines(dir, "", true, 0, max_depth, &mut lines)?;
    Ok(if lines.is_empty() {
        "(empty)".to_string()
    } else {
        lines.join("\n")
    })
}

fn tree_lines(
    dir: &Path,
    prefix: &str,
    last: bool,
    depth: usize,
    max_depth: usize,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    if lines.len() >= MAX_LIST_ENTRIES || depth > max_depth {
        return Ok(());
    }
    if depth > 0 {
        let name = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| dir.display().to_string());
        let connector = if last { "└─ " } else { "├─ " };
        let suffix = if dir.is_dir() { "/" } else { "" };
        lines.push(format!("{prefix}{connector}{name}{suffix}"));
    }
    if !dir.is_dir() || depth >= max_depth {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|error| error.to_string())?
        .flatten()
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let child_prefix = if depth == 0 {
        String::new()
    } else {
        format!("{prefix}{}", if last { "   " } else { "│  " })
    };
    let last_index = entries.len().saturating_sub(1);
    for (index, entry) in entries.iter().enumerate() {
        tree_lines(
            &entry.path(),
            &child_prefix,
            index == last_index,
            depth.saturating_add(1),
            max_depth,
            lines,
        )?;
    }
    Ok(())
}

pub fn list_recent(dir: &Path, max: usize) -> Result<String, String> {
    let mut all: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
    collect_files(dir, 0, &mut all)?;
    all.sort_by_key(|item| std::cmp::Reverse(item.0));
    let mut lines = Vec::new();
    for (modified, path) in all.iter().take(max) {
        let shown = path.strip_prefix(dir).unwrap_or(path);
        let stamp = modified
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| format_unix_utc(duration.as_secs()))
            .unwrap_or_default();
        lines.push(format!("{stamp}  {}", shown.display()));
    }
    Ok(if lines.is_empty() {
        "(no files)".to_string()
    } else {
        lines.join("\n")
    })
}

fn collect_files(
    dir: &Path,
    depth: usize,
    out: &mut Vec<(std::time::SystemTime, std::path::PathBuf)>,
) -> Result<(), String> {
    if depth > MAX_WALK_DEPTH || out.len() >= MAX_WALK_ENTRIES {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, depth.saturating_add(1), out)?;
        } else {
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            out.push((modified, path));
        }
    }
    Ok(())
}

pub fn dir_size(dir: &Path) -> Result<String, String> {
    let mut files: u64 = 0;
    let mut dirs: u64 = 0;
    let mut bytes: u64 = 0;
    let mut truncated = false;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        if files.saturating_add(dirs) >= u64::try_from(MAX_WALK_ENTRIES).unwrap_or(u64::MAX) {
            truncated = true;
            break;
        }
        let entries = std::fs::read_dir(&current).map_err(|error| error.to_string())?;
        for entry in entries.flatten() {
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            if meta.is_dir() {
                dirs = dirs.saturating_add(1);
                stack.push(entry.path());
            } else {
                files = files.saturating_add(1);
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    let mut out = format!("files: {files}\ndirectories: {dirs}\ntotal_bytes: {bytes}");
    if truncated {
        out.push_str("\n... (measurement truncated: too many entries)");
    }
    Ok(out)
}

/// Formats unix seconds as `YYYY-MM-DD HH:MM:SS UTC` without chrono.
pub(super) fn format_unix_utc(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// Howard Hinnant's civil-from-days algorithm (public-domain math).
fn civil_from_days(z: i64) -> (i64, u64, u64) {
    let z = z.saturating_add(719_468);
    let era = if z >= 0 { z } else { z.saturating_sub(146_096) } / 146_097;
    let doe = z - era.saturating_mul(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe.saturating_add(era.saturating_mul(400));
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (
        year,
        u64::try_from(month).unwrap_or(0),
        u64::try_from(day).unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_epoch_formats_as_utc_date() {
        assert_eq!(format_unix_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_unix_utc(86_400), "1970-01-02 00:00:00 UTC");
        // The famous 1_000_000_000 seconds anchor.
        assert_eq!(format_unix_utc(1_000_000_000), "2001-09-09 01:46:40 UTC");
    }

    #[test]
    fn tail_and_edit_refuse_bad_input() {
        let dir = std::env::temp_dir().join(format!("chat-tools-fs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        assert_eq!(tail_file(&file, 2).unwrap(), "two\nthree");
        assert_eq!(count_lines(&file).unwrap(), "3");
        assert!(edit_file(&file, "absent", "x", false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
