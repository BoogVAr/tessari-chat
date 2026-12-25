//! Atomic file writes and reversible sidecar backups for client config writers.
//!
//! `serde_json::Value` is used here because client `settings.json` is an untrusted dynamic document
//! whose unrelated user keys must be preserved verbatim (cold path on explicit user Connect/Disconnect).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::error::{ServerError, ServerResult};

pub(super) const BACKUP_SUFFIX: &str = ".tessari-backup.json";
const BACKUP_VERSION: u32 = 1;
static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct BackupEntry {
    pub path: Vec<String>,
    pub existed: bool,
    pub previous: Value,
    pub written: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Backup {
    pub version: u32,
    pub file_existed: bool,
    pub created: Vec<Vec<String>>,
    pub entries: Vec<BackupEntry>,
}

pub(super) fn write_file_atomically(path: &Path, bytes: &[u8]) -> ServerResult<()> {
    let target = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(path).map_err(|e| {
            ServerError::Integration(format!("cannot resolve symlink {}: {e}", path.display()))
        })?,
        _ => path.to_path_buf(),
    };
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&parent).map_err(|e| {
        ServerError::Integration(format!("cannot create directory {}: {e}", parent.display()))
    })?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.tessari-tmp-{}-{seq}", std::process::id()));
    let existing_perms = fs::metadata(&target).ok().map(|m| m.permissions());

    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        match existing_perms {
            Some(p) => fs::set_permissions(&tmp, p)?,
            None => set_owner_only(&tmp)?,
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|e| ServerError::Integration(format!("cannot write {}: {e}", target.display())))
}

#[cfg(unix)]
fn set_owner_only(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn set_owner_only(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(super) fn remove_file_if_present(path: &Path) -> ServerResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(ServerError::Integration(format!(
            "cannot remove {}: {e}",
            path.display()
        ))),
    }
}

pub(super) fn sidecar_path(config: &Path) -> PathBuf {
    let name = config
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    config.with_file_name(format!("{name}{BACKUP_SUFFIX}"))
}

pub(super) fn read_sidecar(config: &Path) -> Option<Backup> {
    let text = fs::read_to_string(sidecar_path(config)).ok()?;
    serde_json::from_str::<Backup>(&text).ok()
}

pub(super) fn write_sidecar(config: &Path, backup: &Backup) -> ServerResult<()> {
    let bytes = serde_json::to_vec_pretty(backup)
        .map_err(|e| ServerError::Integration(format!("sidecar encode failed: {e}")))?;
    write_file_atomically(&sidecar_path(config), &bytes)
}

pub(super) fn read_object_for_connect(config: &Path) -> ServerResult<(Value, bool)> {
    match fs::read_to_string(config) {
        Ok(text) => {
            let value: Value = serde_json::from_str(&text).map_err(|e| {
                ServerError::Conflict(format!(
                    "{} is not valid JSON ({e}); refusing to overwrite",
                    config.display()
                ))
            })?;
            if value.is_object() {
                Ok((value, true))
            } else {
                Err(ServerError::Conflict(format!(
                    "{} is not a JSON object; refusing to overwrite",
                    config.display()
                )))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Ok((Value::Object(Map::new()), false))
        }
        Err(e) => Err(ServerError::Integration(format!(
            "cannot read {}: {e}",
            config.display()
        ))),
    }
}

pub(super) fn get_at<'a>(root: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter()
        .try_fold(root, |node, key| node.as_object()?.get(key.as_str()))
}

fn set_at(
    node: &mut Value,
    path: &[String],
    value: Value,
    created: &mut Vec<Vec<String>>,
    prefix: &mut Vec<String>,
) {
    let Some((key, rest)) = path.split_first() else {
        *node = value;
        return;
    };
    if !node.is_object() {
        *node = Value::Object(Map::new());
        if !prefix.is_empty() && !created.contains(prefix) {
            created.push(prefix.clone());
        }
    }
    let Some(object) = node.as_object_mut() else {
        return;
    };
    if rest.is_empty() {
        object.insert(key.to_string(), value);
        return;
    }
    let need_new_container = !object
        .get(key.as_str())
        .map(Value::is_object)
        .unwrap_or(false);
    if need_new_container {
        let mut child_path = prefix.clone();
        child_path.push(key.to_string());
        if !created.contains(&child_path) {
            created.push(child_path);
        }
        object.insert(key.to_string(), Value::Object(Map::new()));
    }
    if let Some(child) = object.get_mut(key.as_str()) {
        prefix.push(key.to_string());
        set_at(child, rest, value, created, prefix);
        prefix.pop();
    }
}

pub(super) fn put(root: &mut Value, path: &[String], value: Value, created: &mut Vec<Vec<String>>) {
    set_at(root, path, value, created, &mut Vec::new());
}

fn remove_at(node: &mut Value, path: &[String]) {
    let Some((key, rest)) = path.split_first() else {
        return;
    };
    let Some(object) = node.as_object_mut() else {
        return;
    };
    if rest.is_empty() {
        object.remove(key.as_str());
    } else if let Some(child) = object.get_mut(key.as_str()) {
        remove_at(child, rest);
    }
}

fn is_empty_container(value: &Value) -> bool {
    value.as_object().is_some_and(Map::is_empty)
}

fn restore_entries(root: &mut Value, backup: &Backup) {
    for entry in backup.entries.iter().rev() {
        let Some(current) = get_at(root, &entry.path) else {
            continue;
        };
        if *current != entry.written {
            continue;
        }
        if entry.existed {
            put(root, &entry.path, entry.previous.clone(), &mut Vec::new());
        } else {
            remove_at(root, &entry.path);
        }
    }
}

pub(super) fn undo(root: &mut Value, backup: &Backup) -> bool {
    restore_entries(root, backup);
    for path in backup.created.iter().rev() {
        if get_at(root, path).is_some_and(is_empty_container) {
            remove_at(root, path);
        }
    }
    !backup.file_existed && is_empty_container(root)
}

pub(super) fn redo(
    root: &mut Value,
    previous: Option<Backup>,
    file_existed: bool,
    mut writes: Vec<(Vec<String>, Value)>,
    carry: &[Vec<String>],
) -> Backup {
    let mut created = Vec::new();
    let file_existed = match previous {
        Some(prev) => {
            let kept: Vec<(Vec<String>, Value)> = carry
                .iter()
                .filter(|path| !writes.iter().any(|(wpath, _)| wpath == *path))
                .filter_map(|path| prev.entries.iter().find(|e| &e.path == path))
                .filter(|e| get_at(root, &e.path) == Some(&e.written))
                .map(|e| (e.path.clone(), e.written.clone()))
                .collect();
            restore_entries(root, &prev);
            writes.extend(kept);
            created = prev.created.clone();
            prev.file_existed
        }
        None => file_existed,
    };

    let mut entries = Vec::with_capacity(writes.len());
    for (path, value) in writes {
        let before = get_at(root, &path).cloned();
        put(root, &path, value.clone(), &mut created);
        entries.push(BackupEntry {
            path,
            existed: before.is_some(),
            previous: before.unwrap_or(Value::Null),
            written: value,
        });
    }
    Backup {
        version: BACKUP_VERSION,
        file_existed,
        created,
        entries,
    }
}
