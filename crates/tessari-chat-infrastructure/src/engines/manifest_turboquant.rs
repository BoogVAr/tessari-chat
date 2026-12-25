//! TurboQuant release selection from GitHub releases and turbo KV routing rules.

use serde::Deserialize;

use super::manifest::ManifestRelease;

/// One GitHub release asset entry from the releases API.
#[derive(Debug, Clone, Deserialize)]
pub struct GhAsset {
    /// Exact file name of the asset.
    pub name: String,
    /// Browser download URL of the asset archive.
    pub browser_download_url: String,
    /// GitHub-provided digest (`sha256:<64 hex>`).
    #[serde(default)]
    pub digest: Option<String>,
}

/// One GitHub release entry from the releases API.
#[derive(Debug, Clone, Deserialize)]
pub struct GhRelease {
    /// Release tag name (e.g. `b13047-3.0.0`).
    pub tag_name: String,
    /// True for draft releases (never selected).
    #[serde(default)]
    pub draft: bool,
    /// True for prereleases (never selected).
    #[serde(default)]
    pub prerelease: bool,
    /// Release assets.
    #[serde(default)]
    pub assets: Vec<GhAsset>,
}

/// Extracts a lowercase 64-hex sha256 from a GitHub `sha256:` digest string.
pub fn parse_sha256_digest(digest: Option<&str>) -> Option<String> {
    let hex = digest?.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(hex.to_ascii_lowercase())
}

/// Platform archive file name for a TurboQuant backend platform id.
pub fn turboquant_asset_name_for(platform: &str) -> String {
    let ext = if platform.starts_with("windows") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("llama-turboquant-{platform}.{ext}")
}

/// Order key: numeric `b<N>` base then `(major, minor, patch)` semver triple.
fn tag_order_key(tag: &str) -> Option<(u32, u64, u64, u64)> {
    let rest = tag.strip_prefix('b')?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let base: u32 = digits.parse().ok()?;
    let tail = &rest[digits.len()..];
    if !tail.is_empty() && !tail.starts_with('-') {
        return None;
    }
    let semver = tail.strip_prefix('-').unwrap_or("");
    let mut parts = [0_u64; 3];
    for (idx, slot) in parts.iter_mut().enumerate() {
        if let Some(seg) = semver.split('.').nth(idx) {
            let num: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
            *slot = num.parse().unwrap_or(0);
        }
    }
    Some((base, parts[0], parts[1], parts[2]))
}

/// Selects the newest TurboQuant release by numeric `b<N>` base then semver triple.
/// GitHub's list order is creation time (rollback tags can appear first), never
/// used as priority; drafts, prereleases and missing platform assets are skipped.
pub fn pick_turboquant_release(
    releases: &[GhRelease],
    platform_asset_name: &str,
) -> Option<ManifestRelease> {
    let best = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let key = tag_order_key(&r.tag_name)?;
            let asset = r.assets.iter().find(|a| a.name == platform_asset_name)?;
            Some((r, asset, key))
        })
        .max_by(|(ra, _, ka), (rb, _, kb)| {
            ka.cmp(kb).then_with(|| ra.tag_name.cmp(&rb.tag_name))
        })?;
    let sha256 = parse_sha256_digest(best.1.digest.as_deref());
    let strict_checksum = sha256.is_some();
    Some(ManifestRelease {
        tag: best.0.tag_name.clone(),
        asset_name: best.1.name.clone(),
        asset_url: best.1.browser_download_url.clone(),
        sha256,
        executable: super::server_binary_name().to_string(),
        whole_archive: false,
        strict_checksum,
    })
}

/// Ordered llama-server provider ids to try: only `turboquant` for turbo KV.
/// Non-turbo keeps preferred, stock `llama.cpp`, `turboquant`, `prism` order.
pub fn llama_candidate_provider_ids(turbo_kv: bool, preferred: &str) -> Vec<String> {
    if turbo_kv {
        return vec!["turboquant".to_string()];
    }
    let mut out: Vec<String> = Vec::with_capacity(4);
    for id in [preferred, "llama.cpp", "turboquant", "prism"] {
        if !id.is_empty() && !out.iter().any(|seen| seen == id) {
            out.push(id.to_string());
        }
    }
    out
}

#[cfg(test)]
#[path = "manifest_turboquant_tests.rs"]
mod tests;
