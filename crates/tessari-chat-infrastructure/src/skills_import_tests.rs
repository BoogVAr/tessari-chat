//! Regression tests for safe skill archive import.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use super::import_skill_file;

fn temp_root(tag: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("g15-skill-{tag}-{}-{nonce}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp root");
    dir
}

fn make_zip(path: &Path, entries: &[(&str, &str)]) {
    let cursor = Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(cursor);
    let opts = zip::write::SimpleFileOptions::default();
    for (name, content) in entries {
        writer.start_file(*name, opts).expect("start zip entry");
        std::io::Write::write_all(&mut writer, content.as_bytes()).expect("write zip entry");
    }
    let finished = writer.finish().expect("finish zip");
    std::fs::write(path, finished.into_inner()).expect("write zip file");
}

#[test]
fn stem_validator_rejects_dot_and_separator_inputs() {
    assert!(
        super::is_safe_stem("good-skill_1"),
        "positive control safe name accepted"
    );
    assert!(!super::is_safe_stem(".."), "dotdot stem refused");
    assert!(!super::is_safe_stem("."), "dot stem refused");
    assert!(
        !super::is_safe_stem(".hidden"),
        "hidden dot-prefixed stem refused"
    );
    assert!(!super::is_safe_stem("a/b"), "separator stem refused");
}

#[test]
fn dotdot_stem_zip_refused_and_parent_dir_untouched() {
    let stem = Path::new("...zip")
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned());
    assert_eq!(
        stem.as_deref(),
        Some(".."),
        "control: std file_stem of ...zip is .."
    );

    let root = temp_root("stem");
    let dest_dir = root.join("skills");
    std::fs::create_dir_all(&dest_dir).expect("dest_dir");
    let archive = dest_dir.join("...zip");
    make_zip(&archive, &[("SKILL.md", "# ESCAPED_SKILL\n")]);

    let outside_marker = root.join("SKILL.md");
    let res = import_skill_file(&archive, &dest_dir);
    assert!(
        res.is_err(),
        "F-009 regression: stem .. must be refused, got {res:?}"
    );
    assert!(
        !outside_marker.exists(),
        "F-009 regression: archive content must not escape dest_dir into parent"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn symlinked_target_dir_refused_and_external_dir_untouched() {
    let root = temp_root("target-sym");
    let dest_dir = root.join("skills");
    std::fs::create_dir_all(&dest_dir).expect("dest_dir");
    let external = root.join("external");
    std::fs::create_dir_all(&external).expect("external dir");
    std::os::unix::fs::symlink(&external, dest_dir.join("evilskill")).expect("target symlink");

    let archive = dest_dir.join("evilskill.zip");
    make_zip(&archive, &[("SKILL.md", "# SYMLINKED_TARGET\n")]);

    let res = import_skill_file(&archive, &dest_dir);
    assert!(
        res.as_ref()
            .err()
            .map(|e| e.contains("symlink"))
            .unwrap_or(false),
        "F-009 regression: named symlink refusal expected, got {res:?}"
    );
    assert!(
        std::fs::symlink_metadata(dest_dir.join("evilskill"))
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false),
        "user symlink at target must remain intact (never replaced by import)"
    );
    assert!(
        !external.join("SKILL.md").exists(),
        "F-009 regression: nothing may be written through target symlink"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn missing_skill_md_refused_and_existing_target_preserved() {
    let root = temp_root("no-skillmd");
    let dest_dir = root.join("skills");
    std::fs::create_dir_all(dest_dir.join("bundle")).expect("pre-existing target");
    std::fs::write(dest_dir.join("bundle/keep.txt"), "KEEP").expect("sentinel file");

    let archive = dest_dir.join("bundle.zip");
    make_zip(&archive, &[("readme.txt", "only a readme, no manifest")]);

    let res = import_skill_file(&archive, &dest_dir);
    assert!(
        res.is_err(),
        "F-009 regression: archive without SKILL.md must return Err, got {res:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dest_dir.join("bundle/keep.txt")).expect("sentinel still there"),
        "KEEP",
        "existing target must not be touched on failed import"
    );
    assert!(
        !dest_dir.join("bundle/readme.txt").exists(),
        "no partial/stale merge into existing target on failed import"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn valid_nested_skill_archive_lifted_and_installed() {
    let root = temp_root("nested-ok");
    let dest_dir = root.join("skills");
    std::fs::create_dir_all(&dest_dir).expect("dest_dir");
    let archive = dest_dir.join("nestedpack.zip");
    make_zip(
        &archive,
        &[
            ("inner/SKILL.md", "# Nested\n\nWorks\n"),
            ("inner/run.py", "print(1)\n"),
        ],
    );

    let target = import_skill_file(&archive, &dest_dir).expect("valid nested archive imports");
    assert_eq!(target, dest_dir.join("nestedpack"));
    assert_eq!(
        std::fs::read_to_string(target.join("SKILL.md")).expect("lifted SKILL.md"),
        "# Nested\n\nWorks\n"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("run.py")).expect("lifted helper"),
        "print(1)\n"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn extract_budget_refuses_zip_bomb_at_small_parameter_seam() {
    let root = temp_root("budget");
    let staging = root.join("staging");
    std::fs::create_dir_all(&staging).expect("staging");
    let archive = root.join("bomb.zip");
    let big = "A".repeat(256);
    make_zip(&archive, &[("SKILL.md", &big)]);

    let res = super::extract_skill_zip_with_budget(&archive, &staging, 64, 16);
    assert!(
        res.as_ref()
            .err()
            .map(|e| e.contains("byte budget"))
            .unwrap_or(false),
        "expected named byte-budget refusal, got {res:?}"
    );
    assert!(res.is_err(), "budget exceeded returns Err");

    let res_ok = super::extract_skill_zip_with_budget(&archive, &staging, 512, 16);
    assert!(
        res_ok.is_ok(),
        "same archive succeeds under adequate budget: {res_ok:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn find_skill_md_never_follows_symlinked_dirs_or_loops() {
    let root = temp_root("find-sym");
    let real = root.join("real");
    std::fs::create_dir_all(&real).expect("real dir");
    std::fs::write(real.join("SKILL.md"), "# Hidden").expect("skill");
    let scan = root.join("scan");
    std::fs::create_dir_all(scan.join("a")).expect("scan/a");
    std::os::unix::fs::symlink(&real, scan.join("a/link_to_skill")).expect("dir symlink");
    std::os::unix::fs::symlink(&scan, scan.join("a/loop")).expect("cycle symlink");

    let found = super::find_skill_md(&scan, 0);
    assert!(
        found.is_none(),
        "symlinked dirs must not be followed by find_skill_md: {found:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
