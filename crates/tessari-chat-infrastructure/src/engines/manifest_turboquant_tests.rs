//! Unit tests for TurboQuant release picking, digest parsing and KV routing.

use super::{
    llama_candidate_provider_ids, parse_sha256_digest, pick_turboquant_release,
    turboquant_asset_name_for, GhAsset, GhRelease,
};
use crate::engines::manifest::{check_download_checksum, ManifestRelease};

const GOOD_HEX: &str = "9ba02f87131577b178de0e0a2d694e19ab6162004a21f96778df3e466b07c4d6";
const OTHER_HEX: &str = "792330a9600440a884d89bc53128ade245522463ef08366322772888dd8a7232";

fn asset(name: &str, digest: Option<&str>) -> GhAsset {
    GhAsset {
        name: name.to_string(),
        browser_download_url: format!("https://example.invalid/download/{name}"),
        digest: digest.map(str::to_string),
    }
}

fn rel(tag: &str, draft: bool, pre: bool, assets: Vec<GhAsset>) -> GhRelease {
    GhRelease {
        tag_name: tag.to_string(),
        draft,
        prerelease: pre,
        assets,
    }
}

fn mac_assets(digest: Option<&str>) -> Vec<GhAsset> {
    vec![asset("llama-turboquant-macos-arm64.tar.gz", digest)]
}

#[test]
fn asset_name_uses_tar_gz_except_windows_zip() {
    assert_eq!(
        turboquant_asset_name_for("macos-arm64"),
        "llama-turboquant-macos-arm64.tar.gz"
    );
    assert_eq!(
        turboquant_asset_name_for("linux-x64-cpu"),
        "llama-turboquant-linux-x64-cpu.tar.gz"
    );
    assert_eq!(
        turboquant_asset_name_for("windows-x64-cpu"),
        "llama-turboquant-windows-x64-cpu.zip"
    );
}

#[test]
fn digest_parser_requires_prefix_and_64_hex_chars() {
    let d = format!("sha256:{GOOD_HEX}");
    assert_eq!(parse_sha256_digest(Some(&d)), Some(GOOD_HEX.to_string()));
    assert_eq!(parse_sha256_digest(None), None);
    assert_eq!(parse_sha256_digest(Some(GOOD_HEX)), None);
    assert_eq!(parse_sha256_digest(Some("sha256:abc")), None);
    let non_hex = format!("sha256:{}", "z".repeat(64));
    assert_eq!(parse_sha256_digest(Some(&non_hex)), None);
    let upper = format!("sha256:{}", GOOD_HEX.to_uppercase());
    assert_eq!(
        parse_sha256_digest(Some(&upper)),
        Some(GOOD_HEX.to_string())
    );
}

#[test]
fn picker_uses_numeric_base_then_semver_not_api_order() {
    // Mirrors live GitHub order 2026-12-25: rollback b10298-2.1.1 first, b13047 next.
    let releases = vec![
        rel(
            "b10298-2.1.1",
            false,
            false,
            mac_assets(Some(&format!("sha256:{OTHER_HEX}"))),
        ),
        rel(
            "b13047-3.0.0",
            false,
            false,
            mac_assets(Some(&format!("sha256:{GOOD_HEX}"))),
        ),
    ];
    let picked = pick_turboquant_release(&releases, "llama-turboquant-macos-arm64.tar.gz")
        .expect("valid release picked");
    assert_eq!(picked.tag, "b13047-3.0.0");
    assert_eq!(picked.asset_name, "llama-turboquant-macos-arm64.tar.gz");
    assert_eq!(picked.sha256.as_deref(), Some(GOOD_HEX));
    assert!(picked.strict_checksum);
    assert!(!picked.whole_archive);

    // Same base b13047: higher semver triple (3,1,0) beats (3,0,0).
    let same_base = vec![
        rel(
            "b13047-3.0.0",
            false,
            false,
            mac_assets(Some(&format!("sha256:{OTHER_HEX}"))),
        ),
        rel(
            "b13047-3.1.0",
            false,
            false,
            mac_assets(Some(&format!("sha256:{GOOD_HEX}"))),
        ),
        rel(
            "b13047-3.0.9",
            false,
            false,
            mac_assets(Some(&format!("sha256:{OTHER_HEX}"))),
        ),
    ];
    let picked2 = pick_turboquant_release(&same_base, "llama-turboquant-macos-arm64.tar.gz")
        .expect("semver tie-break picks 3.1.0");
    assert_eq!(picked2.tag, "b13047-3.1.0");
}

#[test]
fn picker_ignores_draft_prerelease_and_missing_asset_or_bad_digest() {
    let releases = vec![
        rel(
            "b99999-9.0.0",
            true,
            false,
            mac_assets(Some(&format!("sha256:{OTHER_HEX}"))),
        ),
        rel(
            "b99998-8.0.0",
            false,
            true,
            mac_assets(Some(&format!("sha256:{OTHER_HEX}"))),
        ),
        rel(
            "dev-latest",
            false,
            true,
            mac_assets(Some(&format!("sha256:{OTHER_HEX}"))),
        ),
        rel(
            "b14000-4.0.0",
            false,
            false,
            vec![asset("llama-turboquant-linux-x64-cpu.tar.gz", None)],
        ),
        rel("b13047-3.0.0", false, false, mac_assets(Some("sha256:bad"))),
    ];
    let picked = pick_turboquant_release(&releases, "llama-turboquant-macos-arm64.tar.gz")
        .expect("fallback to release without valid digest allowed");
    assert_eq!(picked.tag, "b13047-3.0.0");
    assert_eq!(picked.sha256, None);
    assert!(!picked.strict_checksum);

    let no_mac = vec![rel(
        "b14000-4.0.0",
        false,
        false,
        vec![asset("llama-turboquant-linux-x64-cpu.tar.gz", None)],
    )];
    assert!(pick_turboquant_release(&no_mac, "llama-turboquant-macos-arm64.tar.gz").is_none());
}

#[test]
fn candidate_provider_ids_route_only_turboquant_for_turbo_kv() {
    assert_eq!(
        llama_candidate_provider_ids(true, "llama.cpp"),
        vec!["turboquant".to_string()]
    );
    assert_eq!(
        llama_candidate_provider_ids(true, "prism"),
        vec!["turboquant".to_string()]
    );
    assert_eq!(
        llama_candidate_provider_ids(false, "prism"),
        vec![
            "prism".to_string(),
            "llama.cpp".to_string(),
            "turboquant".to_string(),
        ]
    );
    assert_eq!(
        llama_candidate_provider_ids(false, ""),
        vec![
            "llama.cpp".to_string(),
            "turboquant".to_string(),
            "prism".to_string(),
        ]
    );
}

#[test]
fn strict_checksum_mismatch_errors_and_deletes_archive() {
    let dir = std::env::temp_dir().join(format!("tq-strict-cksum-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir created");

    let bad_file = dir.join("bad.tar.gz");
    std::fs::write(&bad_file, b"tampered archive bytes").expect("write bad");
    let strict_rel = ManifestRelease {
        tag: "b13047-3.0.0".to_string(),
        asset_name: "bad.tar.gz".to_string(),
        asset_url: "https://example.invalid/bad.tar.gz".to_string(),
        sha256: Some(GOOD_HEX.to_string()),
        executable: "llama-server".to_string(),
        whole_archive: false,
        strict_checksum: true,
    };
    let err = check_download_checksum(&bad_file, &strict_rel)
        .expect_err("strict mismatch must return Err");
    assert!(err.to_string().contains("sha256 mismatch"), "{err}");
    assert!(
        !bad_file.exists(),
        "bad archive must be deleted on strict mismatch"
    );

    // Positive controls: non-strict legacy mismatch warns and keeps file; matching hash passes.
    let legacy_file = dir.join("legacy.tar.gz");
    std::fs::write(&legacy_file, b"legacy bytes").expect("write legacy");
    let legacy_rel = ManifestRelease {
        strict_checksum: false,
        ..strict_rel.clone()
    };
    let note = check_download_checksum(&legacy_file, &legacy_rel)
        .expect("non-strict mismatch is a warning note");
    assert!(note.unwrap_or_default().contains("manifest checksum stale"));
    assert!(legacy_file.exists());

    // Compute the actual sha256 of b"legacy bytes" via known reference check on non-strict
    // matching path: empty file has well-known sha256.
    let empty_file = dir.join("empty.tar.gz");
    std::fs::write(&empty_file, b"").expect("write empty");
    let empty_rel = ManifestRelease {
        sha256: Some(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string(),
        ),
        strict_checksum: true,
        ..strict_rel
    };
    assert!(check_download_checksum(&empty_file, &empty_rel).is_ok());
    assert!(empty_file.exists());

    std::fs::remove_dir_all(&dir).ok();
}
