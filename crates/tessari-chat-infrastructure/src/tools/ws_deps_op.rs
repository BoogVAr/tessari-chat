//! `load_workspace_dependencies` mapped to a real existing Python environment on disk.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use tessari_chat_core::engines::ToolSpec;

use super::args_validate::validate_tool_args;

const DESCRIPTION: &str = "Get absolute paths to bundled Python and library directories, plus bundled Python distribution versions. Node.js and pnpm paths are included when the payload provides them. Python includes numpy, pandas, python-docx, python-pptx, openpyxl, Pillow, lxml, and XlsxWriter. Use these libraries for Office files unless the user or workspace instructions select another environment. When Node.js and pnpm paths are returned, run pnpm with that Node executable and pnpm script path. This does not change PATH or package-manager settings.";
const PARAMS_JSON: &str = r#"{"type":"object","properties":{}}"#;

const STRATA_PYTHON: &str =
    "/Applications/Strata.app/Contents/Resources/control/python/bin/python3";
const SYSTEM_PYTHON: &str = "/usr/bin/python3";

#[derive(Serialize)]
struct WorkspaceDeps {
    python: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pnpm: Option<String>,
    #[serde(rename = "pythonPackages")]
    python_packages: String,
    #[serde(rename = "nodePackages", skip_serializing_if = "Option::is_none")]
    node_packages: Option<String>,
    #[serde(rename = "pythonDistributions")]
    python_distributions: BTreeMap<String, String>,
}

pub fn load_workspace_dependencies_tool_spec() -> ToolSpec {
    ToolSpec {
        name: "load_workspace_dependencies".to_string(),
        description: DESCRIPTION.to_string(),
        parameters_json: PARAMS_JSON.to_string(),
    }
}

pub fn execute_load_workspace_dependencies_tool(args: &Value) -> Result<String, String> {
    let schema: Value = serde_json::from_str(PARAMS_JSON)
        .map_err(|e| format!("internal workspace dependencies schema: {e}"))?;
    validate_tool_args(&schema, args, &[], None)?;

    let python = [STRATA_PYTHON, SYSTEM_PYTHON]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .ok_or_else(|| "no Python interpreter found for workspace dependencies".to_string())?;
    let python_packages = find_site_packages(&python)
        .ok_or_else(|| format!("site-packages directory not found for {}", python.display()))?;
    let python_distributions = read_distributions(&python_packages);

    let out = WorkspaceDeps {
        python: python.to_string_lossy().into_owned(),
        node: None,
        pnpm: None,
        python_packages: python_packages.to_string_lossy().into_owned(),
        node_packages: None,
        python_distributions,
    };
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

fn find_site_packages(python: &Path) -> Option<PathBuf> {
    if let Some(prefix) = python.parent().and_then(Path::parent) {
        let lib = prefix.join("lib");
        if let Ok(entries) = std::fs::read_dir(&lib) {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("python"))
                })
                .collect();
            dirs.sort();
            for dir in dirs {
                let sp = dir.join("site-packages");
                if sp.is_dir() {
                    return Some(sp);
                }
            }
        }
    }
    let output = std::process::Command::new(python)
        .arg("-c")
        .arg("import sysconfig; print(sysconfig.get_path('purelib'))")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let path = PathBuf::from(s);
    if path.is_dir() {
        Some(path)
    } else {
        None
    }
}

fn read_distributions(site_packages: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(site_packages) else {
        return map;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dist = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".dist-info"));
        if !is_dist || !path.is_dir() {
            continue;
        }
        let meta_path = path.join("METADATA");
        let Ok(text) = std::fs::read_to_string(&meta_path) else {
            continue;
        };
        let mut name: Option<String> = None;
        let mut version: Option<String> = None;
        for line in text.lines().take(80) {
            if let Some(rest) = line.strip_prefix("Name:") {
                name = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("Version:") {
                version = Some(rest.trim().to_string());
            }
            if name.is_some() && version.is_some() {
                break;
            }
        }
        if let (Some(n), Some(v)) = (name, version) {
            if !n.is_empty() && !v.is_empty() {
                map.entry(n).or_insert(v);
            }
        }
    }
    map
}
