//! Pure models-folder path resolver and input validator (never touches DB, skills or engines paths).

use std::path::{Path, PathBuf};

use crate::{DEFAULT_DATA_ROOT, DEFAULT_MODELS_DIR};

/// Default data base directory (`~/.tessari.ai/tessari-chat` or temp fallback when `HOME` unset).
pub fn default_models_data_root() -> PathBuf {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) if !home.as_os_str().is_empty() => home.join(DEFAULT_DATA_ROOT),
        _ => std::env::temp_dir().join(DEFAULT_DATA_ROOT),
    }
}

/// Resolves the effective models root: explicit `models_dir_setting` when non-blank, else `<data root>/models`.
pub fn models_root(data_root: &Path, models_dir_setting: &str) -> PathBuf {
    let trimmed = models_dir_setting.trim();
    if trimmed.is_empty() {
        data_root.join(DEFAULT_MODELS_DIR)
    } else {
        PathBuf::from(trimmed)
    }
}

/// Resolves a named model collection folder inside `models_root` (`""` -> root itself, e.g. `"strata"` / `"tessari.ai"`).
pub fn scoped_models_dir(models_root: &Path, subdir: &str) -> PathBuf {
    if subdir.is_empty() {
        models_root.to_path_buf()
    } else {
        models_root.join(subdir)
    }
}

/// Validates and normalizes a models folder input (`""` means default `<data root>/models`).
pub fn validate_models_dir_input(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Models folder path cannot contain control characters".to_string());
    }
    if !Path::new(trimmed).is_absolute() {
        return Err(format!(
            "Models folder must be an absolute path (example: /Users/you/Models), got '{trimmed}'"
        ));
    }
    let no_trailing = trimmed.trim_end_matches('/');
    if no_trailing.is_empty() {
        Ok("/".to_string())
    } else {
        Ok(no_trailing.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_root_default_is_data_root_models_and_ignores_whitespace() {
        let base = Path::new("/tmp/base-data-root");
        assert_eq!(models_root(base, ""), base.join(DEFAULT_MODELS_DIR));
        assert_eq!(models_root(base, "   "), base.join(DEFAULT_MODELS_DIR));
        assert_eq!(
            models_root(base, ""),
            PathBuf::from("/tmp/base-data-root/models")
        );
    }

    #[test]
    fn models_root_explicit_path_used_and_never_derives_db_skills_or_engines() {
        let base = Path::new("/tmp/base-data-root");
        let custom = "/Volumes/fast-ssd/llm-weights";
        let resolved = models_root(base, custom);
        assert_eq!(resolved, PathBuf::from(custom));
        assert_eq!(
            resolved.join("strata"),
            PathBuf::from("/Volumes/fast-ssd/llm-weights/strata")
        );
        assert_eq!(
            resolved.join("tessari.ai"),
            PathBuf::from("/Volumes/fast-ssd/llm-weights/tessari.ai")
        );
        assert_eq!(base.join("db"), PathBuf::from("/tmp/base-data-root/db"));
        assert_eq!(
            base.join("skills"),
            PathBuf::from("/tmp/base-data-root/skills")
        );
        assert!(!resolved.starts_with(base));
    }

    #[test]
    fn default_models_data_root_ends_with_default_layout_folder() {
        let root = default_models_data_root();
        assert_eq!(
            root.file_name().and_then(|s| s.to_str()),
            Some(
                DEFAULT_DATA_ROOT
                    .rsplit('/')
                    .next()
                    .unwrap_or("tessari-chat")
            ),
            "default data root should end with {DEFAULT_DATA_ROOT}, got {root:?}"
        );
    }

    #[test]
    fn validate_models_dir_input_rules() {
        assert_eq!(validate_models_dir_input(""), Ok(String::new()));
        assert_eq!(validate_models_dir_input("   "), Ok(String::new()));
        assert_eq!(
            validate_models_dir_input("  /tmp/models/custom/  "),
            Ok("/tmp/models/custom".to_string())
        );
        assert_eq!(validate_models_dir_input("/"), Ok("/".to_string()));

        let rel = validate_models_dir_input("relative/models");
        assert!(rel.is_err(), "relative path must be refused, got {rel:?}");
        assert!(rel.err().unwrap_or_default().contains("absolute"));

        let ctrl = validate_models_dir_input("/tmp/good\nbad");
        assert!(
            ctrl.is_err(),
            "control char in path must be refused, got {ctrl:?}"
        );
        assert!(ctrl.err().unwrap_or_default().contains("control"));
    }

    #[test]
    fn scoped_models_dir_maps_three_download_collections() {
        let root = Path::new("/custom/weights");
        assert_eq!(
            scoped_models_dir(root, ""),
            PathBuf::from("/custom/weights")
        );
        assert_eq!(
            scoped_models_dir(root, "strata"),
            PathBuf::from("/custom/weights/strata")
        );
        assert_eq!(
            scoped_models_dir(root, "tessari.ai"),
            PathBuf::from("/custom/weights/tessari.ai")
        );
        assert_eq!(
            scoped_models_dir(root, "tessari.ai").join("m1"),
            PathBuf::from("/custom/weights/tessari.ai/m1")
        );
    }
}
