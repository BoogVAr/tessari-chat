//! Manifest-driven engine providers discovered in the Atomic Chat
//! distribution (research/2026-12-23-atomic-chat-engines.md): TurboQuant,
//! Prism (PrismML llama.cpp fork for Bonsai GGUF) and Atomic Engine
//! (strata-poly). Install manifests live in the public
//! `AtomicBot-ai/atomic-chat-conf` repository; the archives come from the
//! respective GitHub releases and are llama-server compatible (strata-poly
//! excepted — its serve protocol is Q-008, install works today).

use std::path::{Path, PathBuf};

use serde::Deserialize;

#[cfg(target_os = "macos")]
use super::install::prepare_gatekeeper;
use super::install::{
    contained_relative, create_file_no_symlink, download_file, extract_build_bin_tar,
    extract_build_bin_zip, make_executable, safe_single_segment, server_binary_name, smoke_version,
};
use crate::Error;
use tessari_chat_constants::SMOKE_RUN_TIMEOUT_SECS;

use super::manifest_turboquant::turboquant_asset_name_for;
pub use super::manifest_turboquant::{
    llama_candidate_provider_ids, parse_sha256_digest, pick_turboquant_release, GhAsset, GhRelease,
};

/// Raw conf-repo base carrying the backend manifests.
const CONF_RAW_BASE: &str =
    "https://raw.githubusercontent.com/AtomicBot-ai/atomic-chat-conf/main/backends";

/// One installable build resolved from a provider manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestRelease {
    /// Provider version tag (e.g. `b10269-1.7.0`, `prism-b12387-38ae4ab`).
    pub tag: String,
    /// Archive file name inside the release.
    pub asset_name: String,
    /// Full download URL of the archive.
    pub asset_url: String,
    /// Expected SHA-256 when the manifest carries one (Prism, Atomic Engine).
    pub sha256: Option<String>,
    /// Main executable inside the install (llama-server / strata-poly).
    pub executable: String,
    /// True when the archive must be extracted whole (strata-poly ships
    /// runtime `metal/` resources next to its binary).
    pub whole_archive: bool,
    /// True when sha256 came from GitHub's immutable release digest: mismatch
    /// must abort and delete the archive rather than warn and continue.
    pub strict_checksum: bool,
}

/// The TurboQuant provider id in our engines registry.
pub const TURBOQUANT_ID: &str = "turboquant";
/// The Prism provider id in our engines registry.
pub const PRISM_ID: &str = "prism";
/// The Atomic Engine provider id in our engines registry.
pub const ATOMIC_ENGINE_ID: &str = "atomic-engine";

#[derive(Debug, Deserialize)]
struct TurboquantManifest {
    #[serde(default)]
    backends: Vec<TurboquantBackend>,
}

#[derive(Debug, Deserialize)]
struct TurboquantBackend {
    id: String,
    tag: String,
    asset: String,
}

#[derive(Debug, Deserialize)]
struct PrismManifest {
    #[serde(default)]
    releases: Vec<PrismRelease>,
}

#[derive(Debug, Deserialize)]
struct PrismRelease {
    tag: String,
    #[serde(default)]
    assets: Vec<PrismAsset>,
}

#[derive(Debug, Deserialize)]
struct PrismAsset {
    backend: String,
    name: String,
    #[serde(default)]
    sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AtomicEngineManifest {
    #[serde(default)]
    releases: Vec<AtomicEngineRelease>,
}

#[derive(Debug, Deserialize)]
struct AtomicEngineRelease {
    tag: String,
    #[serde(default)]
    variants: Vec<AtomicEngineVariant>,
}

#[derive(Debug, Deserialize)]
struct AtomicEngineVariant {
    target: String,
    #[serde(default)]
    executable: Option<String>,
    engine: AtomicEngineAsset,
}

#[derive(Debug, Deserialize)]
struct AtomicEngineAsset {
    name: String,
    #[serde(default)]
    sha256: Option<String>,
}

/// TurboQuant manifest backend id for this platform.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn turboquant_platform() -> &'static str {
    "macos-arm64"
}

/// TurboQuant manifest backend id for this platform.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn turboquant_platform() -> &'static str {
    "linux-x64-cpu"
}

/// TurboQuant manifest backend id for this platform.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn turboquant_platform() -> &'static str {
    "windows-x64-cpu"
}

/// Prism manifest asset backend for this platform.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn prism_platform() -> &'static str {
    "macos-arm64"
}

/// Prism manifest asset backend for this platform.
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
fn prism_platform() -> &'static str {
    "macos-x64"
}

/// Prism manifest asset backend for this platform.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prism_platform() -> &'static str {
    "linux-cpu-x64"
}

/// Prism manifest asset backend for this platform.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn prism_platform() -> &'static str {
    "win-cpu-x64"
}

/// Atomic Engine manifest variant target for this platform.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn atomic_engine_platform() -> Option<&'static str> {
    Some("macos-arm64-metal")
}

/// Atomic Engine ships Windows (CUDA) and Linux (CUDA) variants outside
/// Apple Silicon — no build exists for Intel Macs.
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
fn atomic_engine_platform() -> Option<&'static str> {
    None
}

/// The Linux build needs CUDA 13; a CPU-only Linux host cannot run it.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn atomic_engine_platform() -> Option<&'static str> {
    None
}

/// Atomic Engine ships a CUDA 13 Windows build.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
fn atomic_engine_platform() -> Option<&'static str> {
    Some("windows-x86_64-cuda13")
}

async fn fetch_manifest<T: for<'de> Deserialize<'de>>(name: &str) -> Result<T, Error> {
    let url = format!("{CONF_RAW_BASE}/{name}");
    let response = reqwest::Client::new()
        .get(&url)
        .header(reqwest::header::USER_AGENT, "tessari-chat")
        .send()
        .await
        .map_err(|error| Error::Http(format!("manifest {name}: {error}")))?;
    let status = response.status();
    if !status.is_success() {
        return Err(Error::Http(format!("manifest {name}: HTTP {status}")));
    }
    response
        .json::<T>()
        .await
        .map_err(|error| Error::Http(format!("manifest {name} parse: {error}")))
}

/// Resolves the newest TurboQuant build for this platform from the fork's
/// GitHub releases (max numeric `b<N>` base + semver tie-break, sha256 from
/// GitHub `digest`). Falls back to `turboquant-manifest.json` ONLY when the
/// GitHub API request fails or yields no matching non-draft platform release.
pub async fn turboquant_release() -> Result<ManifestRelease, Error> {
    if let Ok(response) = reqwest::Client::new()
        .get(
            "https://api.github.com/repos/AtomicBot-ai/atomic-llama-cpp-turboquant/releases?per_page=20",
        )
        .header(reqwest::header::USER_AGENT, "tessari-chat")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
    {
        if response.status().is_success() {
            if let Ok(releases) = response.json::<Vec<GhRelease>>().await {
                let asset_name = turboquant_asset_name_for(turboquant_platform());
                if let Some(release) = pick_turboquant_release(&releases, &asset_name) {
                    return Ok(release);
                }
            }
        }
    }
    legacy_turboquant_release().await
}

async fn legacy_turboquant_release() -> Result<ManifestRelease, Error> {
    let manifest: TurboquantManifest = fetch_manifest("turboquant-manifest.json").await?;
    let platform = turboquant_platform();
    let backend = manifest
        .backends
        .iter()
        .find(|backend| backend.id == platform)
        .ok_or_else(|| Error::Io(format!("no TurboQuant build for {platform}")))?;
    Ok(ManifestRelease {
        tag: backend.tag.clone(),
        asset_url: format!(
            "https://github.com/AtomicBot-ai/atomic-llama-cpp-turboquant/releases/download/{}/{}",
            backend.tag, backend.asset
        ),
        asset_name: backend.asset.clone(),
        sha256: None,
        executable: server_binary_name().to_string(),
        whole_archive: false,
        strict_checksum: false,
    })
}

/// Resolves the newest Prism build for this platform: the PrismML fork of
/// llama.cpp that loads Bonsai GGUF tensor types stock llama.cpp rejects.
pub async fn prism_release() -> Result<ManifestRelease, Error> {
    let manifest: PrismManifest = fetch_manifest("atomic-prism-manifest.json").await?;
    let platform = prism_platform();
    for release in &manifest.releases {
        if let Some(asset) = release
            .assets
            .iter()
            .find(|asset| asset.backend == platform)
        {
            return Ok(ManifestRelease {
                tag: release.tag.clone(),
                asset_url: format!(
                    "https://github.com/PrismML-Eng/llama.cpp/releases/download/{}/{}",
                    release.tag, asset.name
                ),
                asset_name: asset.name.clone(),
                sha256: asset.sha256.clone(),
                executable: server_binary_name().to_string(),
                whole_archive: false,
                strict_checksum: false,
            });
        }
    }
    Err(Error::Io(format!("no Prism build for {platform}")))
}

/// Resolves the newest Atomic Engine build (strata-poly) for this platform.
pub async fn atomic_engine_release() -> Result<ManifestRelease, Error> {
    let manifest: AtomicEngineManifest = fetch_manifest("atomic-engine-manifest.json").await?;
    let platform = atomic_engine_platform().ok_or_else(|| {
        Error::Io(
            "Atomic Engine has no build for this platform (macOS arm64 / Windows CUDA)".to_string(),
        )
    })?;
    for release in &manifest.releases {
        if let Some(variant) = release
            .variants
            .iter()
            .find(|variant| variant.target == platform)
        {
            return Ok(ManifestRelease {
                tag: release.tag.clone(),
                asset_url: format!(
                    "https://github.com/AtomicBot-ai/atomic-engine/releases/download/{}/{}",
                    release.tag, variant.engine.name
                ),
                asset_name: variant.engine.name.clone(),
                sha256: variant.engine.sha256.clone(),
                executable: variant
                    .executable
                    .clone()
                    .unwrap_or_else(|| "strata-poly".to_string()),
                whole_archive: true,
                strict_checksum: false,
            });
        }
    }
    Err(Error::Io(format!("no Atomic Engine build for {platform}")))
}

/// Resolves the manifest release for a registry engine id.
pub async fn provider_release(engine_id: &str) -> Result<ManifestRelease, Error> {
    match engine_id {
        TURBOQUANT_ID => turboquant_release().await,
        PRISM_ID => prism_release().await,
        ATOMIC_ENGINE_ID => atomic_engine_release().await,
        other => Err(Error::Io(format!("unknown manifest provider {other}"))),
    }
}

/// Result of a manifest-driven install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledManifestEngine {
    /// Provider version tag that was installed.
    pub tag: String,
    /// Absolute path of the install directory.
    pub install_path: PathBuf,
    /// Smoke-run evidence (the version line, or a usage banner line).
    pub version_line: String,
}

/// Installs a manifest release into `<engines_root>/<engine_id>/<tag>/`.
/// Bin-layout archives keep the llama.cpp convention (binaries under `bin/`);
/// whole-archive releases (strata-poly) keep their directory layout because
/// the binary resolves its `metal/` resources relative to itself. The caller
/// persists the registry row only after this returns Ok.
pub async fn install_manifest_engine(
    engine_id: &str,
    release: &ManifestRelease,
    engines_root: &Path,
) -> Result<InstalledManifestEngine, Error> {
    if !safe_single_segment(&release.tag) || !safe_single_segment(&release.asset_name) {
        return Err(Error::Io(format!(
            "unsafe release tag or asset name in manifest (tag {:?}, asset {:?})",
            release.tag, release.asset_name
        )));
    }
    let install_dir = engines_root.join(engine_id).join(&release.tag);
    let downloads = engines_root.join(".downloads");
    tokio::fs::create_dir_all(&install_dir)
        .await
        .map_err(|error| Error::Io(format!("create {}: {error}", install_dir.display())))?;
    tokio::fs::create_dir_all(&downloads)
        .await
        .map_err(|error| Error::Io(format!("create {}: {error}", downloads.display())))?;

    let archive_path = downloads.join(&release.asset_name);
    download_file(&release.asset_url, &archive_path).await?;
    // Non-strict legacy manifests (Prism) keep warn-and-continue on stale sha256
    // (measured 2026-12-23); strict GitHub-digest releases abort and delete the
    // bad archive before any extraction.
    let mut checksum_note = String::new();
    if let Some(note) = check_download_checksum(&archive_path, release)? {
        checksum_note = note;
    }

    let version_line = if release.whole_archive {
        extract_whole_tar(&archive_path, &install_dir)?;
        let binary = install_dir.join(&release.executable);
        make_executable(&binary)?;
        #[cfg(target_os = "macos")]
        prepare_gatekeeper(&binary)?;
        smoke_usage(&binary).await?
    } else {
        let bin_dir = install_dir.join("bin");
        tokio::fs::create_dir_all(&bin_dir)
            .await
            .map_err(|error| Error::Io(format!("create {}: {error}", bin_dir.display())))?;
        let binaries = if release.asset_name.ends_with(".zip") {
            extract_build_bin_zip(&archive_path, &bin_dir)
        } else {
            extract_build_bin_tar(&archive_path, &bin_dir)
        };
        let cleanup = tokio::fs::remove_file(&archive_path).await;
        let binaries = binaries?;
        cleanup
            .map_err(|error| Error::Io(format!("remove {}: {error}", archive_path.display())))?;
        if binaries.is_empty() {
            return Err(Error::Io(format!(
                "no binaries found in {}",
                release.asset_name
            )));
        }
        for binary in &binaries {
            make_executable(binary)?;
            #[cfg(target_os = "macos")]
            prepare_gatekeeper(binary)?;
        }
        let server = bin_dir.join(&release.executable);
        smoke_version(&server).await?
    };
    let _ = tokio::fs::remove_file(&archive_path).await;

    Ok(InstalledManifestEngine {
        tag: release.tag.clone(),
        install_path: install_dir,
        version_line: format!("{version_line}{checksum_note}"),
    })
}

/// Verifies the downloaded archive against the manifest's SHA-256.
/// Returns a warning note for non-strict mismatch; strict mismatch removes file.
pub fn check_download_checksum(
    archive_path: &Path,
    release: &ManifestRelease,
) -> Result<Option<String>, Error> {
    let Some(expected) = &release.sha256 else {
        return Ok(None);
    };
    match verify_sha256(archive_path, expected) {
        Ok(()) => Ok(None),
        Err(mismatch) => {
            if release.strict_checksum {
                std::fs::remove_file(archive_path).map_err(|io_err| {
                    Error::Io(format!(
                        "{mismatch}; failed to delete bad archive: {io_err}"
                    ))
                })?;
                Err(Error::Io(format!("{mismatch}; unverified archive deleted")))
            } else {
                Ok(Some(format!("; manifest checksum stale ({mismatch})")))
            }
        }
    }
}

fn verify_sha256(path: &Path, expected: &str) -> Result<(), Error> {
    use sha2::Digest as _;
    let bytes = std::fs::read(path)
        .map_err(|error| Error::Io(format!("read {}: {error}", path.display())))?;
    let actual = hex_lower(&sha2::Sha256::digest(&bytes));
    if actual != expected {
        return Err(Error::Io(format!(
            "sha256 mismatch for {}: expected {expected}, got {actual}",
            path.display()
        )));
    }
    Ok(())
}

fn hex_lower(digest: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

/// Extracts the whole tar archive into `dest`, preserving the layout and
/// stripping the leading `./` entries ship with.
fn extract_whole_tar(archive_path: &Path, dest: &Path) -> Result<(), Error> {
    let canon_dest = dest
        .canonicalize()
        .map_err(|error| Error::Io(format!("canonicalize {}: {error}", dest.display())))?;
    let file = std::fs::File::open(archive_path).map_err(|error| Error::Io(error.to_string()))?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    archive
        .entries()
        .map_err(|error| Error::Io(error.to_string()))?
        .try_for_each(|entry| -> Result<(), Error> {
            let mut entry = entry.map_err(|error| Error::Io(error.to_string()))?;
            let path = entry
                .path()
                .map_err(|error| Error::Io(error.to_string()))?
                .to_path_buf();
            let Some(relative) = contained_relative(&path) else {
                return Err(Error::Io(format!(
                    "unsafe archive entry path: {}",
                    path.display()
                )));
            };
            if relative.as_os_str().is_empty() {
                return Ok(());
            }
            let target = dest.join(&relative);
            if entry.header().entry_type().is_dir() {
                std::fs::create_dir_all(&target)
                    .map_err(|error| Error::Io(format!("create {}: {error}", target.display())))?;
                let canon_dir = target.canonicalize().map_err(|error| {
                    Error::Io(format!("canonicalize {}: {error}", target.display()))
                })?;
                if !canon_dir.starts_with(&canon_dest) {
                    return Err(Error::Io(format!(
                        "directory escapes target root: {}",
                        target.display()
                    )));
                }
                return Ok(());
            }
            if !entry.header().entry_type().is_file() {
                return Ok(());
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| Error::Io(format!("create {}: {error}", parent.display())))?;
                let canon_parent = parent.canonicalize().map_err(|error| {
                    Error::Io(format!("canonicalize {}: {error}", parent.display()))
                })?;
                if !canon_parent.starts_with(&canon_dest) {
                    return Err(Error::Io(format!(
                        "entry parent escapes target root: {}",
                        parent.display()
                    )));
                }
            }
            let mut out = create_file_no_symlink(&target)?;
            std::io::copy(&mut entry, &mut out).map_err(|error| Error::Io(error.to_string()))?;
            Ok(())
        })
}

/// Smoke-runs a binary whose `--help` exits non-zero by design (strata-poly
/// exits 2 and prints its usage banner). Success = the process produced the
/// `usage:` banner within the timeout, which proves the binary loads and its
/// dynamic links resolve.
async fn smoke_usage(binary: &Path) -> Result<String, Error> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(SMOKE_RUN_TIMEOUT_SECS),
        tokio::process::Command::new(binary).arg("--help").output(),
    )
    .await
    .map_err(|_| Error::Process(format!("smoke run timed out for {}", binary.display())))?
    .map_err(|error| Error::Process(format!("smoke run {}: {error}", binary.display())))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let banner = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|line| line.starts_with("usage:"))
        .or_else(|| {
            stdout
                .lines()
                .chain(stderr.lines())
                .map(str::trim)
                .find(|line| !line.is_empty())
        })
        .unwrap_or("no output");
    if !banner.to_lowercase().contains("usage") {
        return Err(Error::Process(format!(
            "smoke run produced no usage banner for {}: {banner}",
            binary.display()
        )));
    }
    Ok(banner.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turboquant_manifest_picks_platform_entry() {
        let json = r#"{
            "backends": [
                {"id": "windows-x64-cpu", "tag": "b1-1.0.0", "asset": "tq-win.zip"},
                {"id": "macos-arm64", "tag": "b2-1.7.0", "asset": "tq-mac.tar.gz"},
                {"id": "linux-x64-cpu", "tag": "b2-1.7.0", "asset": "tq-lin.tar.gz"}
            ]
        }"#;
        let manifest: TurboquantManifest = serde_json::from_str(json).expect("parse");
        let backend = manifest.backends.iter().find(|b| b.id == "macos-arm64");
        assert!(backend.is_some());
        assert_eq!(backend.expect("present").tag, "b2-1.7.0");
    }

    #[test]
    fn prism_manifest_finds_release_with_platform_asset() {
        let json = r#"{
            "releases": [
                {"tag": "prism-b2-x", "assets": [
                    {"backend": "linux-cpu-x64", "name": "p-lin.tar.gz", "sha256": "aa"}
                ]},
                {"tag": "prism-b1-x", "assets": [
                    {"backend": "macos-arm64", "name": "p-mac.tar.gz", "sha256": "bb"}
                ]}
            ]
        }"#;
        let manifest: PrismManifest = serde_json::from_str(json).expect("parse");
        let release = manifest
            .releases
            .iter()
            .find(|release| {
                release
                    .assets
                    .iter()
                    .any(|asset| asset.backend == "macos-arm64")
            })
            .expect("release with macos asset");
        assert_eq!(release.tag, "prism-b1-x");
    }

    #[test]
    fn atomic_engine_manifest_reads_variant() {
        let json = r#"{
            "releases": [{
                "tag": "atomic-v0.1.66-r9",
                "variants": [{
                    "target": "macos-arm64-metal",
                    "executable": "strata-poly",
                    "engine": {"name": "atomic-engine.tgz", "sha256": "cc"}
                }]
            }]
        }"#;
        let manifest: AtomicEngineManifest = serde_json::from_str(json).expect("parse");
        let variant = &manifest.releases[0].variants[0];
        assert_eq!(variant.engine.name, "atomic-engine.tgz");
        assert_eq!(variant.executable.as_deref(), Some("strata-poly"));
    }

    #[test]
    fn sha256_mismatch_is_an_error() {
        let dir = std::env::temp_dir().join("tessari-manifest-test");
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("blob.bin");
        std::fs::write(&file, b"tessari").expect("write");
        assert!(verify_sha256(&file, "deadbeef").is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}

#[cfg(test)]
mod goal015_whole_tar_tests {
    use super::*;

    fn write_raw_tar_gz(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).expect("create tar");
        let enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(enc);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            {
                let raw = header.as_mut_bytes();
                raw[..100].fill(0);
                let bytes = name.as_bytes();
                assert!(bytes.len() <= 100, "test entry name fits USTAR name field");
                raw[..bytes.len()].copy_from_slice(bytes);
            }
            header.set_size(u64::try_from(data.len()).expect("data len fits u64"));
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_cksum();
            builder
                .append(&header, *data)
                .expect("append raw tar entry");
        }
        let enc = builder.into_inner().expect("finish tar builder");
        let _finished = enc.finish().expect("finish gzip stream");
    }

    #[test]
    fn whole_tar_rejects_parent_dir_entry_and_never_writes_outside_dest() {
        let root = std::env::temp_dir().join(format!(
            "g15-tar-escape-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dest = root.join("engines/e1/v1");
        std::fs::create_dir_all(&dest).expect("dest dirs");
        let archive = root.join("escape.tar.gz");
        write_raw_tar_gz(&archive, &[("../../escaped_g15.txt", b"outside-payload")]);

        let res = extract_whole_tar(&archive, &dest);
        let outside_file = root.join("engines/escaped_g15.txt");
        assert!(
            res.is_err(),
            "F-002 regression: tar entry with ParentDir must be refused, got {res:?}"
        );
        assert!(
            !outside_file.exists(),
            "F-002 regression: archive entry must not be written outside dest"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn whole_tar_refuses_preexisting_symlinked_subdir_escape() {
        let root = std::env::temp_dir().join(format!("g15-tar-symdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dest = root.join("dest");
        let external = root.join("external");
        std::fs::create_dir_all(&dest).expect("dest dir");
        std::fs::create_dir_all(&external).expect("external dir");
        std::os::unix::fs::symlink(&external, dest.join("linkdir"))
            .expect("pre-existing symlink dir");
        let archive = root.join("symdir.tar.gz");
        write_raw_tar_gz(&archive, &[("linkdir/pwn.txt", b"outside")]);

        let res = extract_whole_tar(&archive, &dest);
        assert!(
            res.is_err(),
            "expected canonical parent containment refusal on symlinked subdir, got {res:?}"
        );
        assert!(
            !external.join("pwn.txt").exists(),
            "external dir untouched through symlink subdir"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn whole_tar_extracts_normal_relative_entries_inside_dest() {
        let root = std::env::temp_dir().join(format!("g15-tar-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dest = root.join("dest");
        std::fs::create_dir_all(&dest).expect("dest dir");
        let archive = root.join("ok.tar.gz");
        write_raw_tar_gz(
            &archive,
            &[
                ("./bin/server", b"binary-bytes"),
                ("resources/metal.txt", b"shader"),
            ],
        );

        extract_whole_tar(&archive, &dest).expect("safe archive extracts");
        assert_eq!(
            std::fs::read(dest.join("bin/server")).expect("bin"),
            b"binary-bytes"
        );
        assert_eq!(
            std::fs::read(dest.join("resources/metal.txt")).expect("res"),
            b"shader"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
