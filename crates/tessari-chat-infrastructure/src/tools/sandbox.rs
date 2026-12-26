//! Sandbox path resolution and confinement helpers for chat tools.

use std::path::{Component, Path, PathBuf};

pub(crate) fn resolve_roots(
    working_dir: Option<&str>,
    extra_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let primary = match working_dir {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir().map_err(|error| error.to_string())?,
    };
    std::fs::create_dir_all(&primary).map_err(|error| error.to_string())?;
    let mut roots = vec![primary.canonicalize().map_err(|error| error.to_string())?];
    for extra in extra_roots {
        if let Ok(canonical) = extra.canonicalize() {
            roots.push(canonical);
        }
    }
    Ok(roots)
}

/// Resolves `user_path` strictly inside one of `roots` (blocks `..` escapes).
pub(crate) fn resolve_inside(roots: &[PathBuf], user_path: &str) -> Result<PathBuf, String> {
    let base = roots
        .first()
        .ok_or_else(|| "no working directory".to_string())?;
    let joined = if user_path.is_empty() {
        base.to_path_buf()
    } else {
        let candidate = Path::new(user_path);
        if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            base.join(candidate)
        }
    };
    let normalized = normalize(&joined);
    let canonical = normalized
        .canonicalize()
        .unwrap_or_else(|_| normalize(&joined));
    let inside_any = roots
        .iter()
        .any(|root| canonical == *root || canonical.starts_with(root));
    if !inside_any {
        return Err(format!("path escapes the working directory: {user_path}"));
    }
    Ok(normalized)
}

/// Confines mutations (`write`, `edit`, `bash` workdir) to `roots[0]` only, also
/// checking the nearest existing parent directory so symlinked parents cannot escape.
pub(crate) fn resolve_write_inside(roots: &[PathBuf], user_path: &str) -> Result<PathBuf, String> {
    let base = roots
        .first()
        .ok_or_else(|| "no working directory".to_string())?;
    let resolved = resolve_inside(std::slice::from_ref(base), user_path)?;
    let mut probe = resolved.as_path();
    while std::fs::symlink_metadata(probe).is_err() {
        match probe.parent() {
            Some(parent) => probe = parent,
            None => break,
        }
    }
    let canon_probe = probe.canonicalize().map_err(|e| {
        format!(
            "cannot resolve write target through symlink or inaccessible entry ({user_path}): {e}"
        )
    })?;
    if canon_probe != *base && !canon_probe.starts_with(base) {
        return Err(format!("path escapes the working directory: {user_path}"));
    }
    Ok(resolved)
}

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
