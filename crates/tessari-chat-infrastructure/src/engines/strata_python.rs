//! Read-only Python helpers invoking Strata Control's own `strata_mcp` API.
//!
//! Paths are passed via `sys.argv`, never interpolated into Python source.
//! Neither script writes run configs or model files.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use super::strata_catalog::{
    parse_strata_catalog, parse_strata_installed_disk_bytes, strata_control_paths,
    StrataCatalogItem,
};

const TIMEOUT_SECS: u64 = 30;

/// Default Strata run-config directory (same location `install_config` reads).
pub fn strata_install_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".local/share/strata/install")
}

pub const STRATA_INSTALLED_DISK_SCRIPT: &str = r#"
import sys, json
control, install = sys.argv[1], sys.argv[2]
sys.path.insert(0, control)
sys.path.insert(0, control + "/tools")
import strata_mcp
s = strata_mcp.Strata(root=install, src=control)
print(json.dumps(s.installed(), default=str))
"#;

pub const STRATA_CATALOG_SCRIPT: &str = r#"
import sys, json
control, install = sys.argv[1], sys.argv[2]
sys.path.insert(0, control)
sys.path.insert(0, control + "/tools")
import strata_mcp
from strata_control import qwen4_family, qwen4_fit
s = strata_mcp.Strata(root=install, src=control)
t = strata_mcp.Tools(s)
data = t.strata_models()
hw = s.hardware()
ram = hw.get("ram_gb")
usable = s.engine_gpus(hw)
pc = s.qwen4_pc(ram, usable) if (ram is not None and usable) else None
rows = []
for fam in data.get("families", []):
    family = str(fam.get("family", ""))
    title = str(fam.get("title", family))
    for sz in fam.get("sizes", []):
        model = str(sz.get("model", ""))
        about = str(sz.get("about") or fam.get("about") or "")
        entry_id = str(sz.get("id") or (family + "-" + model))
        default_gb = float(sz.get("download_gb") or 0)
        dl_bytes = int(round(default_gb * 1e9))
        try:
            if pc is not None and (family == "qwen4-35b-a3b" or isinstance(sz.get("qwen4"), dict)):
                q4 = sz.get("qwen4") or {}
                build = q4.get("build") or model
                ple = q4.get("ple")
                S = s.setup_module()
                if qwen4_family.is_gguf_build(build):
                    roles = ("shard1", qwen4_family.gguf_ple_role(build, ple), "mmproj")
                    total = sum(S.qwen4_gguf_bytes(r, build) for r in roles)
                    mtp = q4.get("mtp_default", True) and qwen4_fit.mtp_auto_on(
                        None if pc["unified"] else pc["vram_gib"], pc["unified"], build, pc["card_name"]
                    )
                    if mtp:
                        total += qwen4_fit.gguf_mtp_fetch_bytes(build)
                    dl_bytes = int(total)
                else:
                    names = qwen4_fit.strata_install_names(
                        build, backend=pc["backend"], vram_gib=pc["vram_gib"], ram_gib=pc["ram_gib"],
                        unified=pc["unified"], ctx=qwen4_family.DEFAULT_CONTEXT, ple=ple,
                        vision=True, mtp_mode="auto", loop=False, card_name=pc["card_name"]
                    )
                    dl_bytes = int(sum(qwen4_family.size_of(n) for n in names))
        except Exception:
            pass
        ram_needed = sz.get("ram_needed_gb")
        rows.append({
            "family": family,
            "family_title": title,
            "model": model,
            "id": entry_id,
            "about": about,
            "download_bytes": dl_bytes,
            "ram_needed_gb": float(ram_needed) if isinstance(ram_needed, (int, float)) else None,
            "on_this_pc": str(sz.get("on_this_pc") or ""),
            "installed": bool(sz.get("installed")),
        })
print(json.dumps({"models": rows}, default=str))
"#;

async fn run_readonly_python(script: &str) -> Result<String, String> {
    let (control, python, _cli) =
        strata_control_paths().ok_or_else(|| "strata CLI is not installed".to_string())?;
    let install_dir = strata_install_dir();
    let fut = tokio::process::Command::new(&python)
        .args(["-I", "-c", script])
        .arg(&control)
        .arg(&install_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(TIMEOUT_SECS), fut)
        .await
        .map_err(|_| format!("strata metadata script timed out after {TIMEOUT_SECS}s"))?
        .map_err(|error| format!("failed to run strata python: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr
            .chars()
            .rev()
            .take(600)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Err(format!(
            "strata metadata script exited with {}: {tail}",
            output.status
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Full official Strata catalog with complete (not remaining) download byte counts.
pub async fn fetch_strata_catalog() -> Result<Vec<StrataCatalogItem>, String> {
    let json = run_readonly_python(STRATA_CATALOG_SCRIPT).await?;
    parse_strata_catalog(&json)
}

/// Best-effort map of installed run-config name -> real disk bytes (empty on failure).
pub async fn fetch_strata_installed_disk_bytes() -> BTreeMap<String, u64> {
    match run_readonly_python(STRATA_INSTALLED_DISK_SCRIPT).await {
        Ok(json) => parse_strata_installed_disk_bytes(&json),
        Err(_) => BTreeMap::new(),
    }
}
