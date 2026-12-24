//! `str_replace_editor` faithful dsh contract (view/create/str_replace/insert).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;
use tessari_chat_core::engines::ToolSpec;

use super::args_validate::validate_tool_args;
use super::sandbox::{resolve_inside, resolve_write_inside};

pub(crate) const MAX_OUTPUT_CHARS: usize = 16_000;
const TRUNCATED_MESSAGE: &str = "<response clipped><NOTE>To save on context only part of this file has been shown to you. You should retry this tool after you have searched inside the file with `grep -n` in order to find the line numbers of what you are looking for.</NOTE>";
const DESCRIPTION: &str = "Custom editing tool for viewing, creating and editing files\n* State is persistent across command calls and discussions with the user\n* If `path` is a file, `view` displays the result of applying `cat -n`. If `path` is a directory, `view` lists non-hidden files and directories up to 2 levels deep\n* The `create` command cannot be used if the specified `path` already exists as a file\n* If a `command` generates a long output, it will be truncated and marked with `<response clipped>`\n* A null placeholder for a parameter unused by the selected command is treated as omitted. Required parameters still need values; omit `str_replace.new_str` rather than setting it to null when deleting a match\n\nNotes for using the `str_replace` command:\n* The `old_str` parameter should match EXACTLY one or more consecutive lines from the original file. Be mindful of whitespaces!\n* If the `old_str` parameter is not unique in the file, the replacement will not be performed. Make sure to include enough context in `old_str` to make it unique\n* The `new_str` parameter should contain the edited lines that should replace the `old_str`";
const PARAMS_JSON: &str = r#"{"type":"object","properties":{"command":{"type":"string","description":"The commands to run. Allowed options are: `view`, `create`, `str_replace`, `insert`.","enum":["view","create","str_replace","insert"]},"path":{"type":"string","description":"Absolute path to file or directory, e.g. `/repo/file.py` or `/repo`."},"file_text":{"oneOf":[{"type":"string"},{"type":"null"}],"description":"Required string parameter of `create` command, with the content of the file to be created. A null placeholder is treated as omitted by commands that do not use this parameter."},"insert_line":{"oneOf":[{"type":"integer"},{"type":"null"}],"description":"Required integer parameter of `insert` command. The `new_str` will be inserted AFTER the line `insert_line` of `path`. A null placeholder is treated as omitted by commands that do not use this parameter."},"new_str":{"oneOf":[{"type":"string"},{"type":"null"}],"description":"Optional string parameter of `str_replace` command containing the new string (if omitted, no string will be added). Required string parameter of `insert` command containing the string to insert. A null placeholder is accepted only by commands that do not use this parameter."},"old_str":{"oneOf":[{"type":"string"},{"type":"null"}],"description":"Required string parameter of `str_replace` command containing the string in `path` to replace. A null placeholder is treated as omitted by commands that do not use this parameter."},"view_range":{"oneOf":[{"type":"array","items":{"type":"integer"}},{"type":"null"}],"description":"Optional parameter of `view` command when `path` points to a file. If omitted or null, the full file is shown. If provided, the file will be shown in the indicated line number range, e.g. [11, 12] will show lines 11 and 12. Indexing at 1 to start. Setting `[start_line, -1]` shows all lines from `start_line` to the end of the file."}},"required":["command","path"]}"#;
const SRE_ORDER: &[&str] = &[
    "command",
    "path",
    "file_text",
    "insert_line",
    "new_str",
    "old_str",
    "view_range",
];

fn schema_value() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        serde_json::from_str(PARAMS_JSON).expect("static str_replace_editor schema is valid JSON")
    })
}

pub fn str_replace_editor_tool_spec() -> ToolSpec {
    ToolSpec {
        name: "str_replace_editor".to_string(),
        description: DESCRIPTION.to_string(),
        parameters_json: PARAMS_JSON.to_string(),
    }
}

pub fn execute_str_replace_editor_tool(args: &Value, roots: &[PathBuf]) -> Result<String, String> {
    validate_tool_args(schema_value(), args, SRE_ORDER, None)?;
    let command = args.get("command").and_then(Value::as_str).unwrap_or("");
    let path = args.get("path").and_then(Value::as_str).unwrap_or("");
    match command {
        "view" => view_path(path, non_null_field(args, "view_range"), roots),
        "create" => create_file(path, non_null_str(args, "file_text"), roots),
        "str_replace" => replace_in_file(
            path,
            non_null_str(args, "old_str"),
            args.get("new_str"),
            roots,
        ),
        "insert" => insert_in_file(
            path,
            non_null_field(args, "insert_line").and_then(Value::as_i64),
            non_null_str(args, "new_str"),
            roots,
        ),
        other => Err(format!("unsupported str_replace_editor command: {other}")),
    }
}

fn non_null_field<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    args.get(key).filter(|v| !v.is_null())
}

fn non_null_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    non_null_field(args, key).and_then(Value::as_str)
}

fn resolve_target(path: &str, roots: &[PathBuf], write: bool) -> Result<PathBuf, String> {
    if path.trim().is_empty() {
        return Err("path must be a non-empty string".to_string());
    }
    if !Path::new(path).is_absolute() {
        return Err(format!(
            "The path {path} is not an absolute path, it should start with `/`. Maybe you meant /{path}?"
        ));
    }
    if write {
        resolve_write_inside(roots, path)
    } else {
        resolve_inside(roots, path)
    }
}

fn required_for_command<'a>(
    value: Option<&'a str>,
    parameter: &str,
    command: &str,
    allow_empty: bool,
) -> Result<&'a str, String> {
    let Some(v) = value else {
        return Err(format!(
            "Parameter `{parameter}` is required for command: {command}"
        ));
    };
    if !allow_empty && v.is_empty() {
        return Err(format!(
            "Parameter `{parameter}` is empty for command: {command}"
        ));
    }
    Ok(v)
}

fn stat_existing(target: &Path, display: &str, command: &str) -> Result<std::fs::Metadata, String> {
    let meta = match std::fs::metadata(target) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "The path {display} does not exist. Please provide a valid path."
            ));
        }
        Err(e) => return Err(e.to_string()),
    };
    if meta.is_dir() && command != "view" {
        return Err(format!(
            "The path {display} is a directory and only the `view` command can be used on directories"
        ));
    }
    Ok(meta)
}

fn view_path(path: &str, view_range: Option<&Value>, roots: &[PathBuf]) -> Result<String, String> {
    let target = resolve_target(path, roots, false)?;
    let display = target.display().to_string();
    let info = stat_existing(&target, &display, "view")?;
    if info.is_dir() {
        if view_range.is_some() {
            return Err(
                "The `view_range` parameter is not allowed when `path` points to a directory."
                    .to_string(),
            );
        }
        return Ok(list_directory(&target, &display, MAX_OUTPUT_CHARS));
    }
    if !info.is_file() {
        return Err(format!(
            "cannot view \"{display}\": not a regular file or directory"
        ));
    }
    let content = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
    format_file_view(&display, &content, MAX_OUTPUT_CHARS, view_range)
}

fn view_range_pair(range: &Value) -> Option<(i64, i64)> {
    let arr = range.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    Some((arr[0].as_i64()?, arr[1].as_i64()?))
}

fn format_file_view(
    path: &str,
    content: &str,
    max_output_chars: usize,
    view_range: Option<&Value>,
) -> Result<String, String> {
    let all_lines: Vec<&str> = content.split('\n').collect();
    let total = i64::try_from(all_lines.len()).unwrap_or(i64::MAX);
    let mut initial_line: i64 = 1;
    let mut prompt = format!(
        "Here's the content of {path} with line numbers (which has a total of {total} lines)"
    );
    let slice: &[&str] = if let Some(range) = view_range {
        let Some((a, b)) = view_range_pair(range) else {
            return Err("Invalid `view_range`. It should be a list of two integers.".to_string());
        };
        initial_line = a;
        if initial_line < 1 || initial_line > total {
            return Err(format!(
                "Invalid `view_range`: [{a}, {b}]. Its first element `{initial_line}` should be within the range of lines of the file: [1, {total}]"
            ));
        }
        if b > total {
            return Err(format!(
                "Invalid `view_range`: [{a}, {b}]. Its second element `{b}` should be smaller than the number of lines in the file: `{total}`"
            ));
        }
        if b != -1 && b < initial_line {
            return Err(format!(
                "Invalid `view_range`: [{a}, {b}]. Its second element `{b}` should be larger or equal than its first `{initial_line}`"
            ));
        }
        let start_idx = usize::try_from(initial_line - 1)
            .unwrap_or(0)
            .min(all_lines.len());
        let end_idx = if b == -1 {
            all_lines.len()
        } else {
            usize::try_from(b)
                .unwrap_or(all_lines.len())
                .min(all_lines.len())
        };
        prompt.push_str(&format!(" with view_range=[{initial_line}, {b}]"));
        &all_lines[start_idx..end_idx]
    } else {
        &all_lines[..]
    };
    let mut numbered = String::new();
    for (idx, line) in slice.iter().enumerate() {
        if idx > 0 {
            numbered.push('\n');
        }
        let num = initial_line.saturating_add(i64::try_from(idx).unwrap_or(0));
        numbered.push_str(&format!("{num:>6}  {line}"));
    }
    Ok(maybe_truncate(
        format!("{prompt}:\n{numbered}\n"),
        max_output_chars,
    ))
}

fn visit_rows(dir: &Path, depth: usize, rows: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') || name_str == "node_modules" || name_str == "__pycache__" {
            continue;
        }
        let ft = entry.file_type().ok();
        let kind = match ft {
            Some(t) if t.is_dir() => "d",
            Some(t) if t.is_file() => "f",
            _ => "?",
        };
        let full = entry.path();
        rows.push(format!("{kind}\t{}", full.display()));
        if kind == "d" && depth < 2 {
            visit_rows(&full, depth + 1, rows);
        }
    }
}

fn list_directory(target: &Path, display: &str, max_output_chars: usize) -> String {
    let mut rows = vec![format!("d\t{display}")];
    visit_rows(target, 1, &mut rows);
    rows.sort_by(|left, right| {
        let lk = left.find('\t').map(|i| &left[i + 1..]).unwrap_or("");
        let rk = right.find('\t').map(|i| &right[i + 1..]).unwrap_or("");
        lk.cmp(rk)
    });
    let listing = maybe_truncate(format!("{}\n", rows.join("\n")), max_output_chars);
    format!(
        "Here're the files and directories up to 2 levels deep in {display}, excluding hidden items, node_modules, and Python cache directories:\n{listing}\n"
    )
}

fn create_file(path: &str, file_text: Option<&str>, roots: &[PathBuf]) -> Result<String, String> {
    let content = required_for_command(file_text, "file_text", "create", true)?;
    let target = resolve_target(path, roots, true)?;
    let display = target.display().to_string();
    if target.exists() {
        return Err(format!(
            "File already exists at: {display}. Cannot overwrite files using command `create`."
        ));
    }
    std::fs::write(&target, content).map_err(|e| e.to_string())?;
    Ok(format!("New file created successfully at: {display}"))
}

fn replace_in_file(
    path: &str,
    old_str: Option<&str>,
    new_str_val: Option<&Value>,
    roots: &[PathBuf],
) -> Result<String, String> {
    if matches!(new_str_val, Some(Value::Null)) {
        return Err(
            "Parameter `new_str` must be omitted or contain a string for command: str_replace"
                .to_string(),
        );
    }
    let target = resolve_target(path, roots, true)?;
    let display = target.display().to_string();
    let old_value = required_for_command(old_str, "old_str", "str_replace", false)?;
    let new_value = new_str_val.and_then(Value::as_str).unwrap_or("");
    let info = stat_existing(&target, &display, "str_replace")?;
    if !info.is_file() {
        return Err(format!("cannot edit \"{display}\": not a regular file"));
    }
    let before = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
    let offsets: Vec<usize> = before.match_indices(old_value).map(|(i, _)| i).collect();
    if offsets.is_empty() {
        return Err(format!(
            "No replacement was performed, old_str `{old_value}` did not appear verbatim in {display}."
        ));
    }
    if offsets.len() > 1 {
        let lines: Vec<String> = offsets
            .iter()
            .map(|off| {
                let n = before[..*off].bytes().filter(|b| *b == b'\n').count() + 1;
                n.to_string()
            })
            .collect();
        return Err(format!(
            "No replacement was performed. Multiple occurrences of old_str `{old_value}` in lines [{}]. Please ensure it is unique",
            lines.join(", ")
        ));
    }
    let off = offsets[0];
    let mut after = String::with_capacity(before.len() - old_value.len() + new_value.len());
    after.push_str(&before[..off]);
    after.push_str(new_value);
    after.push_str(&before[off + old_value.len()..]);
    std::fs::write(&target, after).map_err(|e| e.to_string())?;
    Ok(format!("The file {display} has been edited successfully."))
}

fn insert_in_file(
    path: &str,
    insert_line: Option<i64>,
    new_str: Option<&str>,
    roots: &[PathBuf],
) -> Result<String, String> {
    let Some(line_num) = insert_line else {
        return Err("Parameter `insert_line` is required for command: insert".to_string());
    };
    let value = required_for_command(new_str, "new_str", "insert", true)?;
    let target = resolve_target(path, roots, true)?;
    let display = target.display().to_string();
    let info = stat_existing(&target, &display, "insert")?;
    if !info.is_file() {
        return Err(format!(
            "cannot insert into \"{display}\": not a regular file"
        ));
    }
    let content = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
    let lines: Vec<&str> = content.split('\n').collect();
    let total = i64::try_from(lines.len()).unwrap_or(i64::MAX);
    if line_num < 0 || line_num > total {
        return Err(format!(
            "Invalid `insert_line` parameter: {line_num}. It should be within the range of lines of the file: [0, {total}]"
        ));
    }
    let idx = usize::try_from(line_num).unwrap_or(0).min(lines.len());
    let insert_parts: Vec<&str> = value.split('\n').collect();
    let mut out_lines = Vec::with_capacity(lines.len() + insert_parts.len());
    out_lines.extend_from_slice(&lines[..idx]);
    out_lines.extend_from_slice(&insert_parts);
    out_lines.extend_from_slice(&lines[idx..]);
    std::fs::write(&target, out_lines.join("\n")).map_err(|e| e.to_string())?;
    Ok(format!("The file {display} has been edited successfully."))
}

fn maybe_truncate(content: String, max_output_chars: usize) -> String {
    if content.encode_utf16().count() <= max_output_chars {
        return content;
    }
    let mut used = 0usize;
    let mut kept = String::new();
    for ch in content.chars() {
        let units = ch.len_utf16();
        if used.saturating_add(units) > max_output_chars {
            break;
        }
        used = used.saturating_add(units);
        kept.push(ch);
    }
    kept.push_str(TRUNCATED_MESSAGE);
    kept
}
