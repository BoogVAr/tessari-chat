//! Official Strata catalog and installed-model disk sizes (from Control's `strata_mcp`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct StrataCatalogItem {
    pub family: String,
    pub family_title: String,
    pub model: String,
    #[serde(default, rename = "id")]
    pub catalog_id: String,
    #[serde(default)]
    pub about: String,
    pub download_bytes: u64,
    #[serde(default)]
    pub ram_needed_gb: Option<f64>,
    #[serde(default)]
    pub on_this_pc: String,
    #[serde(default)]
    pub installed: bool,
}

pub fn parse_strata_catalog(json_text: &str) -> Result<Vec<StrataCatalogItem>, String> {
    #[derive(serde::Deserialize)]
    struct CatalogFile {
        models: Vec<StrataCatalogItem>,
    }
    serde_json::from_str::<CatalogFile>(json_text)
        .map(|file| file.models)
        .map_err(|error| error.to_string())
}

pub fn filter_strata_catalog(items: &[StrataCatalogItem], query: &str) -> Vec<StrataCatalogItem> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .filter(|item| {
            item.family.to_ascii_lowercase().contains(&needle)
                || item.family_title.to_ascii_lowercase().contains(&needle)
                || item.model.to_ascii_lowercase().contains(&needle)
                || item.about.to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

pub fn parse_strata_installed_disk_bytes(json_text: &str) -> BTreeMap<String, u64> {
    #[derive(serde::Deserialize)]
    struct InstalledFile {
        #[serde(default)]
        models: Vec<InstalledRow>,
    }
    #[derive(serde::Deserialize)]
    struct InstalledRow {
        model: String,
        #[serde(default)]
        disk_bytes: u64,
    }
    let Ok(file) = serde_json::from_str::<InstalledFile>(json_text) else {
        return BTreeMap::new();
    };
    file.models
        .into_iter()
        .filter(|row| row.disk_bytes > 0)
        .map(|row| (row.model, row.disk_bytes))
        .collect()
}

pub fn safe_model_folder_name(raw: &str) -> String {
    let mut cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "-");
    }
    let trimmed = cleaned.trim_start_matches('.');
    if trimmed.is_empty() {
        "model".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Fallback total bytes of files referenced by an install run-config's `args` (deduplicated).
pub fn fallback_config_size_bytes(config_json: &str) -> u64 {
    #[derive(serde::Deserialize)]
    struct RunArgs {
        #[serde(default)]
        args: Vec<serde_json::Value>,
    }
    let Ok(parsed) = serde_json::from_str::<RunArgs>(config_json) else {
        return 0;
    };
    let mut files: BTreeSet<PathBuf> = BTreeSet::new();
    for arg in &parsed.args {
        let Some(text) = arg.as_str() else { continue };
        let path = PathBuf::from(text);
        if !path.is_absolute() {
            continue;
        }
        if path.is_dir() {
            collect_regular_files(&path, 0, &mut files);
        } else if path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext, "strata" | "gguf" | "safetensors"))
        {
            if let Ok(canonical) = path.canonicalize() {
                files.insert(canonical);
            }
        }
    }
    files
        .iter()
        .filter_map(|file| std::fs::metadata(file).ok().map(|m| m.len()))
        .fold(0u64, |acc, len| acc.saturating_add(len))
}

fn collect_regular_files(dir: &Path, depth: u8, out: &mut BTreeSet<PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_regular_files(&path, depth.saturating_add(1), out);
        } else if path.is_file() {
            if let Ok(canonical) = path.canonicalize() {
                out.insert(canonical);
            }
        }
    }
}

pub fn strata_control_paths() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let cli = super::strata::resolve_strata()?;
    let bin_dir = cli.parent()?;
    let control_dir = bin_dir.parent()?.to_path_buf();
    let python_bin = control_dir.join("python/bin/python3");
    let python_bin = if python_bin.is_file() {
        python_bin
    } else {
        PathBuf::from("python3")
    };
    Some((control_dir, python_bin, cli))
}
