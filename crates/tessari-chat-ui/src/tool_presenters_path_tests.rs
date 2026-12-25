//! Unit tests for `canonical_present_target` workspace confinement.

use super::canonical_present_target;

fn unique_temp_dir(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "tc-presenter-{label}-{}",
        tessari_chat_types::ChatId::new()
    ))
}

#[test]
fn canonical_present_target_confines_files_to_working_dir() {
    let dir = unique_temp_dir("root");
    let sub = dir.join("out");
    std::fs::create_dir_all(&sub).expect("create temp subdir");
    let file = sub.join("report.md");
    std::fs::write(&file, b"# Report").expect("write report");
    let root_str = dir.to_string_lossy().to_string();

    let via_rel = canonical_present_target("out/report.md", Some(&root_str));
    assert_eq!(
        via_rel,
        file.canonicalize().ok(),
        "relative file inside root allowed"
    );
    let via_abs = canonical_present_target(&file.to_string_lossy(), Some(&root_str));
    assert_eq!(
        via_abs,
        file.canonicalize().ok(),
        "absolute file inside root allowed"
    );

    assert_eq!(
        canonical_present_target("missing.md", Some(&root_str)),
        None,
        "missing refused"
    );
    assert_eq!(
        canonical_present_target("out", Some(&root_str)),
        None,
        "directory refused"
    );
    assert_eq!(
        canonical_present_target("../outside.md", Some(&root_str)),
        None,
        "parent escape refused"
    );
    assert_eq!(
        canonical_present_target("out/report.md", None),
        None,
        "no working dir refused"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn canonical_present_target_rejects_symlink_escape_and_outside_absolute() {
    let dir = unique_temp_dir("root-sym");
    let outside_dir = unique_temp_dir("outside");
    std::fs::create_dir_all(&dir).expect("create root dir");
    std::fs::create_dir_all(&outside_dir).expect("create outside dir");
    let secret = outside_dir.join("secret.txt");
    std::fs::write(&secret, b"secret").expect("write outside file");
    let link = dir.join("escape.txt");
    std::os::unix::fs::symlink(&secret, &link).expect("create symlink");
    let root_str = dir.to_string_lossy().to_string();

    let inside = dir.join("inside.txt");
    std::fs::write(&inside, b"inside").expect("write inside file");
    let inside_link = dir.join("inside-link.txt");
    std::os::unix::fs::symlink(&inside, &inside_link).expect("create inside symlink");
    assert_eq!(
        canonical_present_target("inside-link.txt", Some(&root_str)),
        inside.canonicalize().ok(),
        "in-root symlink to in-root file allowed"
    );
    assert_eq!(
        canonical_present_target("escape.txt", Some(&root_str)),
        None,
        "symlink escaping workspace root refused"
    );
    assert_eq!(
        canonical_present_target(&secret.to_string_lossy(), Some(&root_str)),
        None,
        "absolute path outside workspace root refused"
    );

    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&outside_dir).ok();
}
