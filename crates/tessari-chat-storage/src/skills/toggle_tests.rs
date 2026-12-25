//! S2 tests for persisted per-skill `enabled` toggle (default true, stable id).

use std::sync::atomic::{AtomicU64, Ordering};

use super::{ScannedSkill, SkillEntity, SkillSource, SkillsService};
use crate::Storage;

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

fn ok<T, E: std::fmt::Display>(res: Result<T, E>) -> T {
    res.unwrap_or_else(|e| panic!("unexpected error: {e}"))
}

fn scanned(name: &str, path: &str) -> ScannedSkill {
    ScannedSkill {
        name: name.to_string(),
        description: format!("desc {name}"),
        path: path.to_string(),
    }
}

async fn in_mem_service() -> SkillsService {
    let storage = ok(Storage::in_memory().await);
    // Keep the storage alive inside a leaked Arc-free holder via service clone:
    // SkillsService holds Arc<dyn SkillRepository> over Arc<Db>, so service lives on.
    storage.skills()
}

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "tessari-skill-toggle-{tag}-{}-{seq}",
        std::process::id()
    ))
}

async fn open_disk_retry(dir: &std::path::Path) -> Storage {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(20));
    loop {
        tick.tick().await;
        match Storage::open_tessarikv(dir).await {
            Ok(s) => return s,
            Err(e) => {
                let locked = e.to_string().contains("locked");
                assert!(locked, "non-lock reopen failure: {e}");
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for locked store to reopen"
                );
            }
        }
    }
}

#[tokio::test]
async fn skill_toggle_default_true_for_scanned_and_custom_skills() {
    let svc = in_mem_service().await;
    ok(svc
        .sync_source(SkillSource::System, vec![scanned("alpha", "/sys/alpha")])
        .await);
    ok(svc
        .sync_source(SkillSource::Installed, vec![scanned("beta", "/inst/beta")])
        .await);
    ok(svc
        .register_custom("gamma".into(), "c".into(), "/custom/gamma".into())
        .await);

    let all = ok(svc.list().await);
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|r| r.enabled), "all skills default enabled");
    let enabled = ok(svc.list_enabled().await);
    assert_eq!(enabled.len(), 3);
}

#[tokio::test]
async fn skill_toggle_set_enabled_isolates_same_name_different_scope() {
    let svc = in_mem_service().await;
    ok(svc
        .sync_source(SkillSource::System, vec![scanned("alpha", "/sys/alpha")])
        .await);
    ok(svc
        .sync_source(
            SkillSource::Installed,
            vec![scanned("alpha", "/inst/alpha")],
        )
        .await);
    ok(svc
        .sync_source(
            SkillSource::Installed,
            vec![
                scanned("alpha", "/inst/alpha"),
                scanned("other", "/inst/other"),
            ],
        )
        .await);
    // Also custom skill with the same display name.
    ok(svc
        .register_custom("alpha".into(), "c".into(), "/custom/alpha".into())
        .await);

    let all = ok(svc.list().await);
    let inst_id = all
        .iter()
        .find(|r| r.source == SkillSource::Installed && r.path == "/inst/alpha")
        .map(|r| r.id.clone())
        .unwrap_or_else(|| panic!("installed alpha row missing"));
    assert_ne!(inst_id, "installed:/inst/alpha/other");

    let updated = ok(svc.set_enabled(&inst_id, false).await);
    assert!(!updated.enabled);
    assert_eq!(updated.id, inst_id);

    let after = ok(svc.list().await);
    assert_eq!(after.len(), 4, "disabling never deletes the registry row");
    let enabled = ok(svc.list_enabled().await);
    assert_eq!(enabled.len(), 3);
    assert!(!enabled.iter().any(|r| r.id == inst_id));
    assert!(
        enabled
            .iter()
            .any(|r| r.source == SkillSource::System && r.name == "alpha" && r.enabled),
        "system alpha with identical name stays enabled"
    );
    assert!(enabled
        .iter()
        .any(|r| r.source == SkillSource::Custom && r.name == "alpha"));

    let re_enabled = ok(svc.set_enabled(&inst_id, true).await);
    assert!(re_enabled.enabled);
    assert_eq!(ok(svc.list_enabled().await).len(), 4);
}

#[tokio::test]
async fn skill_toggle_unknown_id_refused_without_creating_row() {
    let svc = in_mem_service().await;
    let err = svc.set_enabled("installed:/does/not/exist", false).await;
    assert!(err.is_err(), "unknown skill id must be refused");
    assert_eq!(
        ok(svc.list().await).len(),
        0,
        "refusal must not insert rows"
    );
}

#[tokio::test]
async fn skill_toggle_resync_and_custom_reregister_preserve_flag() {
    let svc = in_mem_service().await;
    ok(svc
        .sync_source(
            SkillSource::Installed,
            vec![scanned("alpha", "/inst/alpha")],
        )
        .await);
    let row = ok(svc
        .register_custom("mine".into(), "v1".into(), "/opt/mine".into())
        .await);
    let inst_id = format!("installed:{}", "/inst/alpha");
    ok(svc.set_enabled(&inst_id, false).await);
    ok(svc.set_enabled(&row.id, false).await);

    ok(svc
        .sync_source(
            SkillSource::Installed,
            vec![
                scanned("alpha", "/inst/alpha"),
                scanned("fresh", "/inst/fresh"),
            ],
        )
        .await);
    ok(svc
        .register_custom("mine-renamed".into(), "v2".into(), "/opt/mine".into())
        .await);

    let all = ok(svc.list().await);
    let a = all
        .iter()
        .find(|r| r.id == inst_id)
        .unwrap_or_else(|| panic!("alpha gone"));
    assert!(!a.enabled, "resync must preserve disabled state");
    let m = all
        .iter()
        .find(|r| r.id == row.id)
        .unwrap_or_else(|| panic!("custom gone"));
    assert!(!m.enabled, "custom refresh must preserve disabled state");
    assert_eq!(
        m.name, "mine-renamed",
        "metadata refresh still updates name"
    );
    let fresh = all
        .iter()
        .find(|r| r.name == "fresh")
        .unwrap_or_else(|| panic!("fresh missing"));
    assert!(fresh.enabled, "newly discovered skills default enabled");
}

#[test]
fn skill_toggle_legacy_row_without_enabled_decodes_true() {
    let legacy = r#"{"id":"installed:/p","name":"p","description":"d","source":"installed","path":"/p","added_at_millis":10,"updated_at_millis":20}"#;
    let decoded: Result<SkillEntity, _> = serde_json::from_str(legacy);
    let row = ok(decoded);
    assert!(
        row.enabled,
        "legacy rows lacking enabled must decode as enabled"
    );

    let mut disabled_row = row;
    disabled_row.enabled = false;
    let ser = ok(serde_json::to_vec(&disabled_row));
    let round: SkillEntity = ok(serde_json::from_slice(&ser));
    assert!(!round.enabled, "explicit false round-trips");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_toggle_real_tessarikv_reopen_persists_flags() {
    let dir = tmp_dir("reopen");
    let _ = std::fs::remove_dir_all(&dir);
    let disabled_id = "installed:/reopen-skills/off";
    {
        let storage = open_disk_retry(&dir).await;
        let svc = storage.skills();
        ok(svc
            .sync_source(
                SkillSource::System,
                vec![
                    scanned("shared", "/reopen-sys/on"),
                    scanned("off", "/reopen-sys/other"),
                ],
            )
            .await);
        ok(svc
            .sync_source(
                SkillSource::Installed,
                vec![scanned("off", "/reopen-skills/off")],
            )
            .await);
        ok(svc.set_enabled(disabled_id, false).await);
        let custom = ok(svc
            .register_custom("custom-off".into(), "c".into(), "/custom/off-dir".into())
            .await);
        ok(svc.set_enabled(&custom.id, false).await);
        drop(svc);
        drop(storage);
    }
    {
        let storage2 = open_disk_retry(&dir).await;
        let svc2 = storage2.skills();
        let rows = ok(svc2.list().await);
        assert_eq!(rows.len(), 4);
        let off = rows
            .iter()
            .find(|r| r.id == disabled_id)
            .unwrap_or_else(|| panic!("disabled row lost after reopen"));
        assert!(
            !off.enabled,
            "disabled flag persisted across real TessariKV reopen"
        );
        let custom_off = rows
            .iter()
            .find(|r| r.name == "custom-off")
            .unwrap_or_else(|| panic!("custom row lost"));
        assert!(!custom_off.enabled);
        let on_cnt = rows.iter().filter(|r| r.enabled).count();
        assert_eq!(on_cnt, 2, "other rows remain enabled after reopen");
        // Re-enable after reopen and verify immediately persisted to repo.
        ok(svc2.set_enabled(disabled_id, true).await);
        let reread = ok(svc2.list().await);
        assert_eq!(reread.iter().filter(|r| r.enabled).count(), 3);
        drop(svc2);
        drop(storage2);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn skill_toggle_source_guard_ascii_serde_default_and_clean_code() {
    let entity = include_str!("entity.rs");
    let service = include_str!("service.rs");
    let service_prod = service.split("#[cfg(test)]").next().unwrap_or("");
    for src in [entity, service_prod] {
        assert!(src.is_ascii(), "production source must stay pure ASCII");
        assert!(!src.contains(".unwrap("), "no unwrap call in production");
        assert!(!src.contains(".expect("), "no expect call in production");
        assert!(!src.contains("#[allow("), "no allow attribute");
        assert!(!src.contains("as u"), "no narrowing numeric cast");
        assert!(!src.contains("as i"), "no sign cast");
        assert!(!src.contains("block_on"), "no block_on in storage");
        assert!(
            !src.to_lowercase().contains("sleep"),
            "no wall clock delay token"
        );
    }
    assert!(
        entity.contains("serde(default"),
        "enabled field must have serde default"
    );
    assert!(
        service.contains("pub async fn set_enabled"),
        "public set_enabled API"
    );
    assert!(
        service.contains("pub async fn list_enabled"),
        "public list_enabled API"
    );
}
