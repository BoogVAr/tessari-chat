//! llama.cpp prebuilt installer: release discovery, download, extraction,
//! Gatekeeper handling and the post-install smoke run.
//!
//! Distribution facts (research/2026-12-23-llamacpp-distribution.md): binary
//! builds ride rolling `b<N>` tags; per-platform assets are
//! `llama-<tag>-bin-macos-arm64.tar.gz`, `llama-<tag>-bin-ubuntu-x64.tar.gz`
//! and `llama-<tag>-bin-win-cpu-x64.zip`, binaries under `build/bin/` (or a
//! flat root). "Newest release" must be chosen by scanning assets, never by
//! tag name. Installs are pinned to the exact tag — versions stay visible
//! and stable.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tessari_chat_constants::{
    LLAMACPP_MACOS_ASSET_SUFFIX, LLAMACPP_RELEASES_API, RELEASE_CHECK_TTL_SECS,
    SMOKE_RUN_TIMEOUT_SECS,
};

use crate::{Error, Result};

/// The llama-server binary name on this platform.
pub fn server_binary_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

/// Asset suffix of this platform's prebuilt archive; None where llama.cpp
/// ships no prebuilt (then the installer answers "not available on this OS").
fn asset_suffix() -> Option<&'static str> {
    match () {
        _ if cfg!(all(target_os = "macos", target_arch = "aarch64")) => {
            Some(LLAMACPP_MACOS_ASSET_SUFFIX)
        }
        _ if cfg!(all(target_os = "linux", target_arch = "x86_64")) => {
            Some("-bin-ubuntu-x64.tar.gz")
        }
        _ if cfg!(all(target_os = "windows", target_arch = "x86_64")) => {
            Some("-bin-win-cpu-x64.zip")
        }
        _ => None,
    }
}

/// A llama.cpp release build installable on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaCppRelease {
    /// Release tag (`b<N>` on the binary build line).
    pub tag: String,
    /// Direct download URL of the platform archive.
    pub asset_url: String,
    /// Archive size in bytes (0 when the API did not report it).
    pub asset_size: u64,
    /// Archive suffix after the tag (`-bin-<platform>.<ext>`).
    pub asset_suffix: String,
}

/// One release as returned by the GitHub releases API (only the fields used).
#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseInfo {
    /// Release tag.
    pub tag_name: String,
    /// Attached assets.
    pub assets: Vec<ReleaseAsset>,
}

/// One release asset.
#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    /// Asset file name.
    pub name: String,
    /// Direct download URL.
    pub browser_download_url: String,
    /// Size in bytes.
    pub size: u64,
}

/// Result of a successful install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledLlamaCpp {
    /// Release tag that was installed.
    pub tag: String,
    /// Directory holding the install (`<engines_root>/llama.cpp/<tag>`).
    pub install_path: PathBuf,
    /// Raw version line from the `--version` smoke run (install evidence).
    pub version_line: String,
}

/// Picks the newest release whose assets include THIS platform's build.
/// The API returns releases newest-first, so the first match wins.
pub fn pick_release(releases: &[ReleaseInfo]) -> Option<LlamaCppRelease> {
    let suffix = asset_suffix()?;
    for release in releases {
        for asset in &release.assets {
            let expected = format!("llama-{}{}", release.tag_name, suffix);
            if asset.name == expected {
                return Some(LlamaCppRelease {
                    tag: release.tag_name.clone(),
                    asset_url: asset.browser_download_url.clone(),
                    asset_size: asset.size,
                    asset_suffix: suffix.to_string(),
                });
            }
        }
    }
    None
}

struct CachedReleases {
    checked_at: Instant,
    releases: Vec<ReleaseInfo>,
}

fn releases_cache() -> &'static Mutex<Option<CachedReleases>> {
    static CACHE: Mutex<Option<CachedReleases>> = Mutex::new(None);
    &CACHE
}

/// Fetches the releases list (cached for [`RELEASE_CHECK_TTL_SECS`] so the
/// UI's "Check for updates" does not hammer the rate-limited, unauthenticated
/// releases API).
async fn fetch_releases() -> Result<Vec<ReleaseInfo>> {
    if let Some(cached) = releases_cache()
        .lock()
        .expect("release cache poisoned")
        .as_ref()
    {
        if cached.checked_at.elapsed() < Duration::from_secs(RELEASE_CHECK_TTL_SECS) {
            return Ok(cached.releases.clone());
        }
    }
    let response = reqwest::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .build()
        .map_err(|error| Error::Http(error.to_string()))?
        .get(LLAMACPP_RELEASES_API)
        .header(reqwest::header::USER_AGENT, "tessari-chat")
        .send()
        .await
        .map_err(|error| Error::Http(error.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        let body = read_error_body_capped(response, MAX_ERROR_BODY_BYTES).await;
        return Err(Error::Http(format!("release check HTTP {status}: {body}")));
    }
    let releases: Vec<ReleaseInfo> = response
        .json()
        .await
        .map_err(|error| Error::Http(format!("release list decode: {error}")))?;
    *releases_cache().lock().expect("release cache poisoned") = Some(CachedReleases {
        checked_at: Instant::now(),
        releases: releases.clone(),
    });
    Ok(releases)
}

/// Answers which llama.cpp build is the newest installable one.
pub async fn latest_release() -> Result<Option<LlamaCppRelease>> {
    Ok(pick_release(&fetch_releases().await?))
}

/// The newest `limit` installable releases on this platform, newest first —
/// the visible tag list the user picks a pinned version from.
pub async fn list_releases(limit: usize) -> Result<Vec<LlamaCppRelease>> {
    let suffix = asset_suffix()
        .ok_or_else(|| Error::Io("no prebuilt llama.cpp build for this platform".to_string()))?;
    let releases = fetch_releases().await?;
    let mut out = Vec::new();
    for release in &releases {
        if out.len() >= limit {
            break;
        }
        let has_asset = release
            .assets
            .iter()
            .any(|asset| asset.name == format!("llama-{}{}", release.tag_name, suffix));
        if has_asset {
            let asset = release
                .assets
                .iter()
                .find(|asset| asset.name == format!("llama-{}{}", release.tag_name, suffix))
                .expect("asset presence checked");
            out.push(LlamaCppRelease {
                tag: release.tag_name.clone(),
                asset_url: asset.browser_download_url.clone(),
                asset_size: asset.size,
                asset_suffix: suffix.to_string(),
            });
        }
    }
    Ok(out)
}

/// Installs a release into `<engines_root>/llama.cpp/<tag>/`: downloads the
/// archive, extracts everything under `build/bin/` (the server plus the
/// dylibs it links), ad-hoc signs each binary, strips the quarantine
/// attribute and smoke-runs `--version` before reporting success.
///
/// The caller persists the registry row only after this returns Ok.
pub async fn install_llamacpp(
    release: &LlamaCppRelease,
    engines_root: &Path,
) -> Result<InstalledLlamaCpp> {
    if !safe_single_segment(&release.tag) {
        return Err(Error::Io(format!(
            "unsafe release tag for install path: {:?}",
            release.tag
        )));
    }
    let install_dir = engines_root.join("llama.cpp").join(&release.tag);
    let bin_dir = install_dir.join("bin");
    let downloads = engines_root.join(".downloads");
    tokio::fs::create_dir_all(&bin_dir)
        .await
        .map_err(|error| Error::Io(format!("create {}: {error}", bin_dir.display())))?;
    tokio::fs::create_dir_all(&downloads)
        .await
        .map_err(|error| Error::Io(format!("create {}: {error}", downloads.display())))?;

    let archive_path = downloads.join(format!("llama-{}{}", release.tag, release.asset_suffix));
    download_file(&release.asset_url, &archive_path).await?;

    let extracted = if release.asset_suffix.ends_with(".zip") {
        extract_build_bin_zip(&archive_path, &bin_dir)
    } else {
        extract_build_bin_tar(&archive_path, &bin_dir)
    };
    let cleanup = tokio::fs::remove_file(&archive_path).await;
    let binaries = extracted?;
    cleanup.map_err(|error| Error::Io(format!("remove {}: {error}", archive_path.display())))?;
    if binaries.is_empty() {
        return Err(Error::Io(format!(
            "no build/bin entries found in {}",
            archive_path.display()
        )));
    }

    for binary in &binaries {
        make_executable(binary)?;
        #[cfg(target_os = "macos")]
        prepare_gatekeeper(binary)?;
    }
    let server = bin_dir.join(server_binary_name());
    let version_line = smoke_version(&server).await?;

    Ok(InstalledLlamaCpp {
        tag: release.tag.clone(),
        install_path: install_dir,
        version_line,
    })
}

/// Removes an install directory (the registry row is dropped by the caller).
pub async fn remove_install(install_path: &Path) -> Result<()> {
    match tokio::fs::remove_dir_all(install_path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Error::Io(format!(
            "remove {}: {error}",
            install_path.display()
        ))),
    }
}

/// Runs `llama-server --version` with a timeout. A non-zero exit is a
/// failure even when the process printed something (a dyld loader error
/// also produces output). Returns the first `version` line, or the first
/// non-empty output line, as the installed-version evidence.
pub async fn smoke_version(server: &Path) -> Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(SMOKE_RUN_TIMEOUT_SECS),
        tokio::process::Command::new(server)
            .arg("--version")
            .output(),
    )
    .await
    .map_err(|_| Error::Process(format!("smoke run timed out for {}", server.display())))?
    .map_err(|error| Error::Process(format!("smoke run {}: {error}", server.display())))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(Error::Process(format!(
            "smoke run exited with {} for {}: {}",
            output.status,
            server.display(),
            stderr.trim()
        )));
    }
    let line = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|line| line.to_lowercase().contains("version"))
        .or_else(|| {
            stdout
                .lines()
                .chain(stderr.lines())
                .map(str::trim)
                .find(|line| !line.is_empty())
        })
        .unwrap_or("version output empty");
    Ok(line.to_string())
}

const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_IDLE_CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

/// Returns path made only of Normal/CurDir components (`None` if any `..`, root or prefix appears).
/// A path with only `.` components returns `Some(PathBuf::new())` so callers can skip root markers.
pub(crate) fn contained_relative(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => out.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// Validates a single non-empty path segment (never `.`, `..`, separator or control chars).
pub(crate) fn safe_single_segment(value: &str) -> bool {
    if value.is_empty() || value.starts_with('.') || value.chars().any(char::is_control) {
        return false;
    }
    if value.contains(['/', '\\']) {
        return false;
    }
    let mut components = Path::new(value).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

/// Creates a regular file without following any existing symlink at `path`.
pub(crate) fn create_file_no_symlink(path: &Path) -> Result<std::fs::File> {
    if std::fs::symlink_metadata(path).is_ok() {
        std::fs::remove_file(path)
            .map_err(|error| Error::Io(format!("remove existing {}: {error}", path.display())))?;
    }
    std::fs::File::create(path)
        .map_err(|error| Error::Io(format!("create {}: {error}", path.display())))
}

pub(crate) async fn download_file(url: &str, dest: &Path) -> Result<()> {
    download_file_with_timeouts(url, dest, DOWNLOAD_IDLE_CHUNK_TIMEOUT).await
}

pub(crate) async fn download_file_with_timeouts(
    url: &str,
    dest: &Path,
    idle_timeout: Duration,
) -> Result<()> {
    let client = reqwest::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .build()
        .map_err(|error| Error::Http(error.to_string()))?;
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, "tessari-chat")
        .send()
        .await
        .map_err(|error| Error::Http(error.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        let body = read_error_body_capped(response, MAX_ERROR_BODY_BYTES).await;
        return Err(Error::Http(format!("download HTTP {status}: {body}")));
    }
    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(dest)
        .await
        .map_err(|error| Error::Io(format!("create {}: {error}", dest.display())))?;
    use futures::StreamExt as _;
    loop {
        let next = tokio::time::timeout(idle_timeout, stream.next())
            .await
            .map_err(|_| {
                Error::Http(format!("download stalled: idle timeout exceeded for {url}"))
            })?;
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk.map_err(|error| Error::Http(error.to_string()))?;
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
            .await
            .map_err(|error| Error::Io(format!("write {}: {error}", dest.display())))?;
    }
    Ok(())
}

pub(crate) async fn read_error_body_capped(response: reqwest::Response, cap: usize) -> String {
    use futures::StreamExt as _;
    let mut stream = response.bytes_stream();
    let mut buf = Vec::new();
    loop {
        let Ok(Some(chunk)) =
            tokio::time::timeout(DOWNLOAD_IDLE_CHUNK_TIMEOUT, stream.next()).await
        else {
            break;
        };
        let Ok(chunk) = chunk else {
            break;
        };
        let room = cap.saturating_sub(buf.len());
        if room == 0 {
            break;
        }
        let take = room.min(chunk.len());
        buf.extend_from_slice(&chunk[..take]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Extracts the server binaries from the archive. Two layouts exist in the
/// wild (verified against the b13638 asset): the historical
/// `build/bin/<name>` and the current flat `<root>/<name>`. The rule is:
/// every regular file directly under a `bin/` directory, or directly under
/// the archive's top-level directory (depth 2), or directly under a single
/// versioned leading directory (the Prism builds ship
/// `<llama-prism-…>/llama-server`), except licence text.
/// Returns the written file paths.
pub(crate) fn extract_build_bin_tar(archive_path: &Path, bin_dir: &Path) -> Result<Vec<PathBuf>> {
    let file = std::fs::File::open(archive_path).map_err(|error| Error::Io(error.to_string()))?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let mut written = Vec::new();
    for entry in archive
        .entries()
        .map_err(|error| Error::Io(error.to_string()))?
    {
        let mut entry = entry.map_err(|error| Error::Io(error.to_string()))?;
        let path = entry
            .path()
            .map_err(|error| Error::Io(error.to_string()))?
            .to_path_buf();
        let file_name = match path.file_name().and_then(|name| name.to_str()) {
            Some(name) => name,
            None => continue,
        };
        if file_name.starts_with("LICENSE") {
            continue;
        }
        // Normalized components without the leading `./` tar entries carry.
        let normal: Vec<_> = path
            .components()
            .filter(|component| matches!(component, std::path::Component::Normal(_)))
            .collect();
        let shallow = match normal.len() {
            // Flat root: `<binary>` / `<lib>.dylib`.
            1 => true,
            // `<bin>/<binary>` or `<versioned-dir>/<binary>`.
            2 => {
                let first = normal[0].as_os_str().to_str().unwrap_or_default();
                first == "bin" || first.starts_with("llama-")
            }
            // `build/bin/<binary>`.
            3 => normal[1]
                .as_os_str()
                .to_str()
                .map(|second| second == "bin")
                .unwrap_or(false),
            _ => false,
        };
        if !shallow {
            continue;
        }
        let dest = bin_dir.join(file_name);
        if entry.header().entry_type().is_symlink() {
            recreate_symlink(&mut entry, &dest)?;
            continue;
        }
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let mut out = create_file_no_symlink(&dest)?;
        std::io::copy(&mut entry, &mut out).map_err(|error| Error::Io(error.to_string()))?;
        written.push(dest);
    }
    Ok(written)
}

/// Zip variant of [`extract_build_bin_tar`] for the Windows archives
/// (`llama-<tag>-bin-win-cpu-x64.zip`). Windows archives carry plain files
/// (DLL chains are copies, not symlinks), so no symlink recreation is needed.
pub(crate) fn extract_build_bin_zip(archive_path: &Path, bin_dir: &Path) -> Result<Vec<PathBuf>> {
    let file = std::fs::File::open(archive_path).map_err(|error| Error::Io(error.to_string()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| Error::Io(error.to_string()))?;
    let mut written = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| Error::Io(error.to_string()))?;
        if !entry.is_file() {
            continue;
        }
        let path = match entry.enclosed_name() {
            Some(path) => path.to_path_buf(),
            None => continue,
        };
        let file_name = match path.file_name().and_then(|name| name.to_str()) {
            Some(name) => name,
            None => continue,
        };
        if file_name.starts_with("LICENSE") {
            continue;
        }
        let depth_two = path.components().count() == 2;
        let in_bin_dir = path
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|name| name == "bin")
            .unwrap_or(false);
        if !depth_two && !in_bin_dir {
            continue;
        }
        let dest = bin_dir.join(file_name);
        let mut out = create_file_no_symlink(&dest)?;
        std::io::copy(&mut entry, &mut out).map_err(|error| Error::Io(error.to_string()))?;
        written.push(dest);
    }
    Ok(written)
}

/// Recreates an archive symlink (the dylib name chains:
/// `libllama-common.dylib -> libllama-common.1.dylib -> …1.2.0.dylib`). The
/// target is relative and lives in the same directory, so a plain symlink at
/// the destination preserves the chain.
fn recreate_symlink(entry: &mut tar::Entry<'_, impl std::io::Read>, dest: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let target = entry
            .link_name()
            .map_err(|error| Error::Io(error.to_string()))?
            .ok_or_else(|| Error::Io(format!("symlink without target for {}", dest.display())))?;
        let components: Vec<_> = target.components().collect();
        let valid_target = !components.is_empty()
            && components.iter().all(|c| {
                matches!(
                    c,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            })
            && components
                .iter()
                .any(|c| matches!(c, std::path::Component::Normal(_)));
        if !valid_target {
            return Err(Error::Io(format!(
                "unsafe symlink target in archive for {}: {}",
                dest.display(),
                target.display()
            )));
        }
        if std::fs::symlink_metadata(dest).is_ok() {
            std::fs::remove_file(dest)
                .map_err(|error| Error::Io(format!("remove {}: {error}", dest.display())))?;
        }
        std::os::unix::fs::symlink(target.as_ref(), dest)
            .map_err(|error| Error::Io(format!("symlink {}: {error}", dest.display())))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (entry, dest);
        Ok(())
    }
}

pub(crate) fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = std::fs::metadata(path)
            .map_err(|error| Error::Io(error.to_string()))?
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions)
            .map_err(|error| Error::Io(error.to_string()))?;
    }
    let _ = path;
    Ok(())
}

/// Ad-hoc sign and un-quarantine a binary this app just downloaded so
/// Gatekeeper lets it launch without a right-click Open dance.
#[cfg(target_os = "macos")]
pub(crate) fn prepare_gatekeeper(path: &Path) -> Result<()> {
    let sign = std::process::Command::new("codesign")
        .args(["--sign", "-", "--force"])
        .arg(path)
        .output()
        .map_err(|error| Error::Process(format!("codesign launch: {error}")))?;
    if !sign.status.success() {
        return Err(Error::Process(format!(
            "codesign: {}",
            String::from_utf8_lossy(&sign.stderr).trim()
        )));
    }
    // Best effort: a file without the attr errors and that is fine.
    let _ = std::process::Command::new("xattr")
        .args(["-d", "com.apple.quarantine"])
        .arg(path)
        .output();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, assets: &[(&str, u64)]) -> ReleaseInfo {
        ReleaseInfo {
            tag_name: tag.to_string(),
            assets: assets
                .iter()
                .map(|(name, size)| ReleaseAsset {
                    name: name.to_string(),
                    browser_download_url: format!("https://example.invalid/{name}"),
                    size: *size,
                })
                .collect(),
        }
    }

    #[test]
    fn picks_newest_release_with_macos_asset() {
        let releases = vec![
            release("b4702", &[("llama-b4702-bin-macos-arm64.tar.gz", 123)]),
            release("b4701", &[("llama-b4701-bin-macos-arm64.tar.gz", 456)]),
        ];
        let picked = pick_release(&releases).unwrap();
        assert_eq!(picked.tag, "b4702");
        assert_eq!(picked.asset_size, 123);
        assert!(picked
            .asset_url
            .ends_with("llama-b4702-bin-macos-arm64.tar.gz"));
    }

    #[test]
    fn skips_release_without_macos_asset_and_takes_next() {
        let releases = vec![
            release("v1.2.0", &[("nightly-tag.txt", 1)]),
            release(
                "b4701",
                &[
                    ("llama-b4701-bin-ubuntu-x64.tar.gz", 10),
                    ("llama-b4701-bin-macos-arm64.tar.gz", 20),
                ],
            ),
        ];
        let picked = pick_release(&releases).unwrap();
        assert_eq!(picked.tag, "b4701");
        assert!(picked.asset_url.ends_with("macos-arm64.tar.gz"));
    }

    #[test]
    fn no_asset_anywhere_means_nothing_installable() {
        let releases = vec![release(
            "b4701",
            &[("llama-b4701-bin-ubuntu-x64.tar.gz", 10)],
        )];
        assert!(pick_release(&releases).is_none());
        assert!(pick_release(&[]).is_none());
    }
}
