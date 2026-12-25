//! Tests for data-root layout resolution and non-destructive `db/` relocation.

use std::path::{Path, PathBuf};

use tessari_chat_storage::engines::EngineKind;
use tessari_chat_storage::Storage;

use crate::data_layout::{relocate_legacy_db_dirs, resolve_layout, standard_layout, DataLayout};

const HOME_FIXTURE: &str = "/Users/test-home-fixture";
const BASE_FIXTURE: &str = "/Users/test-home-fixture/.tessari.ai/tessari-chat";

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "tessari-eng-root-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("mkdir temp: {e}"));
        Self(path)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .unwrap_or_else(|e| panic!("mkdir {}: {e}", parent.display()));
    }
    std::fs::write(path, content).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

#[test]
fn default_layout_places_engines_logs_and_skills_beside_db_not_inside_it() {
    let layout = resolve_layout(None, Some(Path::new(HOME_FIXTURE)))
        .unwrap_or_else(|| panic!("default layout expected"));
    assert_eq!(layout.app_base, PathBuf::from(BASE_FIXTURE));
    assert_eq!(layout.db_dir, PathBuf::from(format!("{BASE_FIXTURE}/db")));
    assert_eq!(
        layout.engines_dir,
        PathBuf::from(format!("{BASE_FIXTURE}/engines"))
    );
    assert_eq!(
        layout.logs_dir,
        PathBuf::from(format!("{BASE_FIXTURE}/logs"))
    );
    assert_eq!(
        layout.skills_dir,
        PathBuf::from(format!("{BASE_FIXTURE}/skills"))
    );
    assert_eq!(
        layout.system_skills_dir,
        PathBuf::from(format!("{BASE_FIXTURE}/system-skills"))
    );
    assert!(!layout.engines_dir.starts_with(&layout.db_dir));
    assert!(!layout.logs_dir.starts_with(&layout.db_dir));
    assert!(!layout.skills_dir.starts_with(&layout.db_dir));
}

#[test]
fn env_override_layout_uses_clean_db_subdir_and_preserves_legacy_env_db_root() {
    let tmp = TempDirGuard::new("env");
    let ov = tmp.0.join("custom-root");
    let ov_s = ov.to_string_lossy().into_owned();
    let layout = resolve_layout(Some(&ov_s), None).unwrap_or_else(|| panic!("env layout"));
    assert_eq!(layout.app_base, ov);
    assert_eq!(layout.db_dir, ov.join("db"));
    assert_eq!(layout.engines_dir, ov.join("engines"));
    assert_eq!(layout.logs_dir, ov.join("logs"));

    // Legacy env layout wrote TessariKV files directly at override root (`CURRENT` present).
    write_file(&ov.join("CURRENT"), "MANIFEST-0001\n");
    let legacy = resolve_layout(Some(&ov_s), None).unwrap_or_else(|| panic!("legacy env layout"));
    assert_eq!(
        legacy.db_dir, ov,
        "existing override DB location must not move"
    );
    assert!(ov.join("CURRENT").exists(), "CURRENT marker untouched");

    // Whitespace-only override falls back to HOME default layout.
    let fallback = resolve_layout(Some("   "), Some(Path::new(HOME_FIXTURE)))
        .unwrap_or_else(|| panic!("fallback layout"));
    assert_eq!(fallback.app_base, PathBuf::from(BASE_FIXTURE));
}

#[test]
fn main_rs_composition_uses_layout_engines_dir_and_never_joins_engines_under_db_root() {
    let src = include_str!("main.rs");
    assert!(
        src.contains("data_layout::resolve_layout") || src.contains("resolve_layout("),
        "main.rs must resolve DataLayout via data_layout::resolve_layout"
    );
    assert!(
        src.contains("layout.engines_dir") && src.contains("layout.app_base"),
        "main.rs must pass layout.engines_dir and layout.app_base skill folders to StorageStore"
    );
    assert!(
        !src.contains("root.join(tessari_chat_constants::ENGINES_DIR)"),
        "main.rs must not join ENGINES_DIR onto the database directory"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relocate_moves_legacy_dirs_out_of_real_db_and_rebinds_rows_across_reopen() {
    let tmp = TempDirGuard::new("reloc");
    let layout = standard_layout(tmp.0.clone());
    let bin_new = layout.engines_dir.join("llama.cpp/b13694");
    {
        let storage = Storage::open_tessarikv(&layout.db_dir)
            .await
            .unwrap_or_else(|e| panic!("open db: {e}"));
        let bin_old = layout.db_dir.join("engines/llama.cpp/b13694");
        let tq_old = layout.db_dir.join("engines/turboquant/b13047");
        write_file(&bin_old.join("bin/llama-server"), "#!/bin/sh\n");
        write_file(&tq_old.join("bin/llama-turboquant"), "#!/bin/sh\n");
        write_file(&layout.db_dir.join("logs/events.log"), "legacy-log-line\n");

        let svc = storage.engines();
        svc.register(
            "llama.cpp".to_string(),
            EngineKind::Language,
            "b13694".to_string(),
            bin_old.to_string_lossy().into_owned(),
            "https://example.invalid/llama".to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("register 1: {e}"));
        svc.register(
            "turboquant".to_string(),
            EngineKind::Language,
            "b13047".to_string(),
            tq_old.to_string_lossy().into_owned(),
            "https://example.invalid/tq".to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("register 2: {e}"));

        let summary = relocate_legacy_db_dirs(&layout, &svc)
            .await
            .unwrap_or_else(|e| panic!("relocate: {e}"));
        assert_eq!(summary.rebound_engine_rows, 2, "{summary:?}");
        assert!(summary.moved_entries >= 2, "{summary:?}");
        assert!(
            bin_new.join("bin/llama-server").is_file(),
            "binary moved to new path"
        );
        assert!(
            !layout.db_dir.join("engines").exists(),
            "db/engines dir removed once empty"
        );
        assert!(
            !layout.db_dir.join("logs").exists(),
            "db/logs dir removed once empty"
        );
        assert_eq!(
            std::fs::read_to_string(layout.logs_dir.join("events.log")).unwrap_or_default(),
            "legacy-log-line\n"
        );
        drop(storage);
    }

    let reopen_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(20));
    let reopened = loop {
        tick.tick().await;
        match Storage::open_tessarikv(&layout.db_dir).await {
            Ok(s) => break s,
            Err(e) => {
                let locked = e.to_string().contains("locked");
                if !locked || tokio::time::Instant::now() >= reopen_deadline {
                    panic!("reopen db failed (locked={locked}): {e}");
                }
            }
        }
    };
    let r1 = reopened
        .engines()
        .get("llama.cpp")
        .await
        .unwrap_or_else(|e| panic!("get 1: {e}"))
        .unwrap_or_else(|| panic!("row 1 exists"));
    assert_eq!(r1.install_path, bin_new.to_string_lossy());
    assert_eq!(r1.version, "b13694");
    assert_eq!(r1.source_url, "https://example.invalid/llama");
    let r2 = reopened
        .engines()
        .get("turboquant")
        .await
        .unwrap_or_else(|e| panic!("get 2: {e}"))
        .unwrap_or_else(|| panic!("row 2 exists"));
    assert_eq!(
        r2.install_path,
        layout
            .engines_dir
            .join("turboquant/b13047")
            .to_string_lossy()
    );

    // Clean-db invariant: `db/` holds only TessariKV files, zero subdirectories.
    for entry in std::fs::read_dir(&layout.db_dir).unwrap_or_else(|e| panic!("read db: {e}")) {
        let e = entry.unwrap_or_else(|err| panic!("dir entry: {err}"));
        assert!(
            e.path().is_file(),
            "non-file entry left inside db/: {}",
            e.path().display()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relocation_never_overwrites_destination_and_is_idempotent() {
    let tmp = TempDirGuard::new("collide");
    let layout = standard_layout(tmp.0.clone());
    std::fs::create_dir_all(&layout.db_dir).unwrap_or_else(|e| panic!("db: {e}"));
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("mem storage: {e}"));
    let svc = storage.engines();

    write_file(
        &layout.engines_dir.join("llama.cpp/b13694/sentinel.txt"),
        "KEEP_DEST",
    );
    write_file(
        &layout.db_dir.join("engines/llama.cpp/b13694/sentinel.txt"),
        "LEGACY_LOSES",
    );
    let moved_version = layout.db_dir.join("engines/prism/p1");
    write_file(&moved_version.join("bin/prism"), "PRISM_BIN");

    let old_collide = layout.db_dir.join("engines/llama.cpp/b13694");
    svc.register(
        "llama.cpp".to_string(),
        EngineKind::Language,
        "b13694".to_string(),
        old_collide.to_string_lossy().into_owned(),
        "src1".to_string(),
    )
    .await
    .unwrap_or_else(|e| panic!("reg collide: {e}"));
    svc.register(
        "prism".to_string(),
        EngineKind::Language,
        "p1".to_string(),
        moved_version.to_string_lossy().into_owned(),
        "src2".to_string(),
    )
    .await
    .unwrap_or_else(|e| panic!("reg prism: {e}"));

    let s1 = relocate_legacy_db_dirs(&layout, &svc)
        .await
        .unwrap_or_else(|e| panic!("reloc 1: {e}"));
    assert_eq!(
        s1.rebound_engine_rows, 1,
        "only fully moved row rebinds: {s1:?}"
    );
    assert_eq!(
        std::fs::read_to_string(layout.engines_dir.join("llama.cpp/b13694/sentinel.txt"))
            .unwrap_or_default(),
        "KEEP_DEST",
        "existing destination file must never be overwritten"
    );
    assert!(
        layout.engines_dir.join("prism/p1/bin/prism").is_file(),
        "non-conflicting sibling tree moves"
    );

    let collide_row = svc
        .get("llama.cpp")
        .await
        .unwrap_or_else(|e| panic!("get c: {e}"));
    assert_eq!(
        collide_row.map(|r| r.install_path),
        Some(old_collide.to_string_lossy().into_owned()),
        "unmoved colliding row keeps its still-existing path"
    );
    assert!(old_collide.exists());

    let s2 = relocate_legacy_db_dirs(&layout, &svc)
        .await
        .unwrap_or_else(|e| panic!("reloc 2: {e}"));
    assert_eq!(s2, crate::data_layout::RelocationSummary::default());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relocate_is_noop_when_legacy_and_target_dirs_coincide() {
    let tmp = TempDirGuard::new("same");
    let base = tmp.0.clone();
    write_file(&base.join("engines/keep/marker"), "SAFE");
    // Construct layout where db_dir == app_base (legacy env override) so paths coincide.
    let mut layout: DataLayout = standard_layout(base.clone());
    layout.db_dir = base.clone();
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("mem: {e}"));
    let s = relocate_legacy_db_dirs(&layout, &storage.engines())
        .await
        .unwrap_or_else(|e| panic!("reloc same: {e}"));
    assert_eq!(s.moved_entries, 0);
    assert_eq!(
        std::fs::read_to_string(base.join("engines/keep/marker")).unwrap_or_default(),
        "SAFE"
    );
}
