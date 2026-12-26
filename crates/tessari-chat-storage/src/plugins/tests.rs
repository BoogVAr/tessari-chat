//! PG1 / PG2 / PG8 storage tests for `PluginsService` (unit + TessariKV reopen).

use std::path::Path;
use std::time::Duration;

use super::{NewPlugin, PluginOrigin};
use crate::{Error, Storage};

async fn open_disk_retry(dir: &Path) -> Storage {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    loop {
        tick.tick().await;
        match Storage::open_tessarikv(dir).await {
            Ok(s) => return s,
            Err(e) => {
                assert!(e.to_string().contains("locked"), "non-lock open error: {e}");
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "locked store reopen timeout"
                );
            }
        }
    }
}

fn new_input(name: &str, dir: &str, origin: PluginOrigin) -> NewPlugin {
    NewPlugin {
        description: format!("desc of {name}"),
        ..NewPlugin::new(name, dir, origin)
    }
}

#[tokio::test]
async fn pg1_plugins_register_toggle_archive_and_reopen_persist() {
    let db_path = std::env::temp_dir().join(format!("tessari-pg1-reopen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&db_path);
    let s1 = open_disk_retry(&db_path).await;
    let alpha = s1
        .plugins()
        .upsert(new_input(
            "alpha-plug",
            "/tmp/pg1/alpha",
            PluginOrigin::External,
        ))
        .await
        .unwrap_or_else(|e| panic!("register alpha: {e}"));
    let beta = s1
        .plugins()
        .upsert(new_input("beta-plug", "/tmp/pg1/beta", PluginOrigin::Git))
        .await
        .unwrap_or_else(|e| panic!("register beta: {e}"));

    let listed = s1
        .plugins()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list: {e}"));
    assert_eq!(listed.len(), 2, "both registered plugins appear in list");
    assert_eq!(listed[0].name, "alpha-plug", "list sorted by name");

    s1.plugins()
        .set_enabled(&alpha.id, false)
        .await
        .unwrap_or_else(|e| panic!("disable alpha: {e}"));
    s1.plugins()
        .set_trust(&beta.id, true)
        .await
        .unwrap_or_else(|e| panic!("trust beta: {e}"));
    drop(s1);

    let s2 = open_disk_retry(&db_path).await;
    let alpha2 = s2
        .plugins()
        .get(&alpha.id)
        .await
        .unwrap_or_else(|e| panic!("get alpha after reopen: {e}"))
        .unwrap_or_else(|| panic!("alpha row exists after reopen"));
    assert!(
        !alpha2.enabled,
        "set_enabled(false) persisted across TessariKV reopen"
    );
    let beta2 = s2
        .plugins()
        .get(&beta.id)
        .await
        .unwrap_or_else(|e| panic!("get beta after reopen: {e}"))
        .unwrap_or_else(|| panic!("beta row exists after reopen"));
    assert!(
        beta2.trust_command_hooks,
        "trust flag persisted across reopen"
    );

    s2.plugins()
        .archive(&beta.id)
        .await
        .unwrap_or_else(|e| panic!("archive beta: {e}"));
    let active2 = s2
        .plugins()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list after archive: {e}"));
    assert_eq!(active2.len(), 1, "archived plugin hidden from active list");
    assert_eq!(active2[0].id, alpha.id);
    drop(s2);

    let s3 = open_disk_retry(&db_path).await;
    let all3 = s3
        .plugins()
        .list_all()
        .await
        .unwrap_or_else(|e| panic!("list_all after reopen: {e}"));
    assert_eq!(all3.len(), 2, "archived row survives reopen in list_all");
    assert!(active3_is_only_alpha(&s3).await);
    let unarchived = s3
        .plugins()
        .upsert(new_input("beta-plug", "/tmp/pg1/beta", PluginOrigin::Git))
        .await
        .unwrap_or_else(|e| panic!("re-register unarchives: {e}"));
    assert!(!unarchived.archived, "explicit upsert unarchives plugin");
    drop(s3);
    let _ = std::fs::remove_dir_all(&db_path);
}

async fn active3_is_only_alpha(s: &Storage) -> bool {
    let rows = s
        .plugins()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list: {e}"));
    rows.len() == 1 && rows[0].name == "alpha-plug"
}

#[tokio::test]
async fn pg1_plugins_item_disabled_lists_idempotent_sorted_and_persist() {
    let db_path =
        std::env::temp_dir().join(format!("tessari-pg1-itemlists-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&db_path);
    let s1 = open_disk_retry(&db_path).await;
    let row = s1
        .plugins()
        .upsert(new_input(
            "toggle-plug",
            "/tmp/pg1/toggles",
            PluginOrigin::ManagedFolder,
        ))
        .await
        .unwrap_or_else(|e| panic!("register toggle-plug: {e}"));

    s1.plugins()
        .set_hook_disabled(&row.id, "rule-b", true)
        .await
        .unwrap_or_else(|e| panic!("disable rule-b: {e}"));
    s1.plugins()
        .set_hook_disabled(&row.id, "rule-a", true)
        .await
        .unwrap_or_else(|e| panic!("disable rule-a: {e}"));
    let updated = s1
        .plugins()
        .set_hook_disabled(&row.id, "rule-b", true)
        .await
        .unwrap_or_else(|e| panic!("repeat disable rule-b: {e}"));
    assert_eq!(
        updated.disabled_hook_ids,
        vec!["rule-a".to_string(), "rule-b".to_string()],
        "hook disable list is sorted and deduplicated"
    );
    let updated = s1
        .plugins()
        .set_hook_disabled(&row.id, "rule-b", false)
        .await
        .unwrap_or_else(|e| panic!("enable rule-b: {e}"));
    assert_eq!(updated.disabled_hook_ids, vec!["rule-a".to_string()]);

    s1.plugins()
        .set_command_hook_disabled(&row.id, "PreToolUse#0", true)
        .await
        .unwrap_or_else(|e| panic!("disable command hook: {e}"));
    s1.plugins()
        .set_mcp_disabled(&row.id, "local-mcp", true)
        .await
        .unwrap_or_else(|e| panic!("disable mcp server: {e}"));
    drop(s1);

    let s2 = open_disk_retry(&db_path).await;
    let reloaded = s2
        .plugins()
        .get(&row.id)
        .await
        .unwrap_or_else(|e| panic!("get toggles after reopen: {e}"))
        .unwrap_or_else(|| panic!("toggles row exists after reopen"));
    assert_eq!(reloaded.disabled_hook_ids, vec!["rule-a".to_string()]);
    assert_eq!(
        reloaded.disabled_command_hook_keys,
        vec!["PreToolUse#0".to_string()]
    );
    assert_eq!(reloaded.disabled_mcp_keys, vec!["local-mcp".to_string()]);

    match s2.plugins().set_enabled("missing-id", true).await {
        Err(Error::NotFound(_)) => {}
        other => panic!("expected NotFound for unknown plugin id, got {other:?}"),
    }
    drop(s2);
    let _ = std::fs::remove_dir_all(&db_path);
}

#[tokio::test]
async fn pg1_plugins_scan_upsert_preserves_user_enabled_and_archive_state() {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("in-memory storage: {e}"));
    let svc = storage.plugins();
    let initial = svc
        .scan_upsert(new_input(
            "scan-plug",
            "/tmp/pg1/scan",
            PluginOrigin::ManagedFolder,
        ))
        .await
        .unwrap_or_else(|e| panic!("initial scan upsert: {e}"));
    assert!(initial.enabled && !initial.archived);

    svc.set_enabled(&initial.id, false)
        .await
        .unwrap_or_else(|e| panic!("user disables plugin: {e}"));
    let mut updated_input = new_input("scan-plug", "/tmp/pg1/scan", PluginOrigin::ManagedFolder);
    updated_input.description = "updated by scan".to_string();
    let after_scan = svc
        .scan_upsert(updated_input)
        .await
        .unwrap_or_else(|e| panic!("second scan upsert: {e}"));
    assert!(
        !after_scan.enabled,
        "scan upsert must NOT re-enable a user-disabled plugin"
    );
    assert_eq!(after_scan.description, "updated by scan");

    svc.archive(&initial.id)
        .await
        .unwrap_or_else(|e| panic!("archive scanned plugin: {e}"));
    let after_removed_scan = svc
        .scan_upsert(new_input(
            "scan-plug",
            "/tmp/pg1/scan",
            PluginOrigin::ManagedFolder,
        ))
        .await
        .unwrap_or_else(|e| panic!("scan after archive: {e}"));
    assert!(
        after_removed_scan.archived,
        "folder scan must NOT unarchive a removed plugin still on disk"
    );
    let active = svc.list().await.unwrap_or_else(|e| panic!("list: {e}"));
    assert!(active.is_empty(), "archived plugin absent from active list");
}
