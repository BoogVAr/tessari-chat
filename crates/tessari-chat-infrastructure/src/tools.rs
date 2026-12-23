//! Chat tools: a small file-tools registry scoped to the chat's working
//! directory. The model sees the working dir ONLY through these tools —
//! every path is resolved inside it.

use std::path::{Component, Path, PathBuf};

use tessari_chat_core::engines::ToolSpec;

/// Every tool offered to the model.
pub fn tool_specs() -> Vec<ToolSpec> {
    let object =
        |properties: &str| format!("{{\"type\":\"object\",\"properties\":{{{properties}}}}}");
    let path_prop =
        "\"path\":{\"type\":\"string\",\"description\":\"Path relative to the working directory\"}";
    [
        ToolSpec {
            name: "list_files".to_string(),
            description: "Lists files and folders in a directory (empty path = the working directory).".to_string(),
            parameters_json: object(&format!("{path_prop},\"recursive\":{{\"type\":\"boolean\"}}")),
        },
        ToolSpec {
            name: "read_file".to_string(),
            description: "Reads a text file and returns its content.".to_string(),
            parameters_json: object(path_prop),
        },
        ToolSpec {
            name: "write_file".to_string(),
            description: "Writes text into a file (creating or overwriting it).".to_string(),
            parameters_json: object(&format!(
                "{path_prop},\"content\":{{\"type\":\"string\",\"description\":\"Full new content\"}}"
            )),
        },
        ToolSpec {
            name: "create_dir".to_string(),
            description: "Creates a directory (including parents).".to_string(),
            parameters_json: object(path_prop),
        },
        ToolSpec {
            name: "delete_file".to_string(),
            description: "Deletes a file or an empty directory.".to_string(),
            parameters_json: object(path_prop),
        },
        ToolSpec {
            name: "move_file".to_string(),
            description: "Moves or renames a file or directory.".to_string(),
            parameters_json: object(&format!(
                "{path_prop},\"to\":{{\"type\":\"string\",\"description\":\"Destination path\"}}"
            )),
        },
    ]
    .to_vec()
}

/// Executes one tool call. `working_dir` bounds every path; without it the
/// current directory bounds them.
pub fn execute_tool(
    name: &str,
    arguments_json: &str,
    working_dir: Option<&str>,
) -> Result<String, String> {
    let args: serde_json::Value =
        serde_json::from_str(arguments_json).map_err(|error| format!("bad arguments: {error}"))?;
    let root = resolve_root(working_dir)?;
    let arg_path = |key: &str| -> Result<PathBuf, String> {
        let value = args
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        resolve_inside(&root, value)
    };
    match name {
        "list_files" => {
            let dir = arg_path("path")?;
            let recursive = args
                .get("recursive")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let mut lines = Vec::new();
            collect_listing(&dir, recursive, 0, &mut lines)?;
            Ok(if lines.is_empty() {
                "(empty)".to_string()
            } else {
                lines.join("\n")
            })
        }
        "read_file" => {
            let path = arg_path("path")?;
            if !path.is_file() {
                return Err(format!("not a file: {}", path.display()));
            }
            std::fs::read_to_string(&path).map_err(|error| error.to_string())
        }
        "write_file" => {
            let path = arg_path("path")?;
            let content = args
                .get("content")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, content).map_err(|error| error.to_string())?;
            Ok(format!("written {} bytes", content.len()))
        }
        "create_dir" => {
            let path = arg_path("path")?;
            std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
            Ok(format!("created {}", path.display()))
        }
        "delete_file" => {
            let path = arg_path("path")?;
            if path.is_dir() {
                std::fs::remove_dir(&path).map_err(|error| error.to_string())?;
            } else {
                std::fs::remove_file(&path).map_err(|error| error.to_string())?;
            }
            Ok(format!("deleted {}", path.display()))
        }
        "move_file" => {
            let from = arg_path("path")?;
            let to = arg_path("to")?;
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::rename(&from, &to).map_err(|error| error.to_string())?;
            Ok(format!("moved {} -> {}", from.display(), to.display()))
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn resolve_root(working_dir: Option<&str>) -> Result<PathBuf, String> {
    let root = match working_dir {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    root.canonicalize().map_err(|error| error.to_string())
}

/// Resolves `user_path` strictly inside `root` (blocks `..` escapes).
fn resolve_inside(root: &Path, user_path: &str) -> Result<PathBuf, String> {
    let joined = if user_path.is_empty() {
        root.to_path_buf()
    } else {
        let candidate = Path::new(user_path);
        if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            root.join(candidate)
        }
    };
    let normalized = normalize(&joined);
    let canonical_root = root.canonicalize().map_err(|error| error.to_string())?;
    let canonical = normalized
        .canonicalize()
        .unwrap_or_else(|_| normalize(&joined));
    if canonical != canonical_root && !canonical.starts_with(&canonical_root) {
        return Err(format!("path escapes the working directory: {user_path}"));
    }
    Ok(normalized)
}

/// Lexically normalizes `.` and `..` without touching the filesystem.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn collect_listing(
    dir: &Path,
    recursive: bool,
    depth: usize,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    if depth > 8 {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let suffix = if path.is_dir() { "/" } else { "" };
        lines.push(format!("{}{suffix}", name));
        if recursive && path.is_dir() {
            collect_listing(&path, recursive, depth.saturating_add(1), lines)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        // Unique dir per test: tests run in parallel within one process and
        // a shared dir lets one test's cleanup delete another's fixture.
        let dir = std::env::temp_dir().join(format!("chat-tools-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_read_and_list_round_trip() {
        let root = root("roundtrip");
        execute_tool(
            "write_file",
            r#"{"path":"notes/today.md","content":"hello"}"#,
            Some(root.to_str().unwrap()),
        )
        .unwrap();
        let content = execute_tool(
            "read_file",
            r#"{"path":"notes/today.md"}"#,
            Some(root.to_str().unwrap()),
        )
        .unwrap();
        assert_eq!(content, "hello");
        let listing =
            execute_tool("list_files", r#"{"path":""}"#, Some(root.to_str().unwrap())).unwrap();
        assert!(listing.contains("notes/"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn path_escape_is_refused() {
        let root = root("escape");
        let result = execute_tool(
            "read_file",
            r#"{"path":"../../etc/passwd"}"#,
            Some(root.to_str().unwrap()),
        );
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn move_and_delete() {
        let root = root("movedelete");
        let root_str = root.to_str().unwrap().to_string();
        execute_tool(
            "write_file",
            r#"{"path":"a.txt","content":"x"}"#,
            Some(&root_str),
        )
        .unwrap();
        execute_tool(
            "move_file",
            r#"{"path":"a.txt","to":"b.txt"}"#,
            Some(&root_str),
        )
        .unwrap();
        assert!(root.join("b.txt").exists());
        execute_tool("delete_file", r#"{"path":"b.txt"}"#, Some(&root_str)).unwrap();
        assert!(!root.join("b.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
