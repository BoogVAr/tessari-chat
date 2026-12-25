//! Unit tests for S3 store-side skill enable gates (used by skill_markdown and stream_reply).

use std::path::{Path, PathBuf};

use tessari_chat_storage::skills::{SkillRecord, SkillSource};

use crate::store::{enabled_skill_entries_only, skill_markdown_gate};

fn rec(id: &str, name: &str, path: &str, enabled: bool) -> SkillRecord {
    SkillRecord {
        id: id.to_string(),
        name: name.to_string(),
        description: format!("desc {name}"),
        source: SkillSource::Installed,
        path: path.to_string(),
        enabled,
    }
}

#[test]
fn skill_gate_refuses_disabled_row_with_exact_notice() {
    assert_eq!(
        skill_markdown_gate("off-alpha", false),
        Err("Skill 'off-alpha' is disabled in Settings".to_string())
    );
    assert_eq!(skill_markdown_gate("on-alpha", true), Ok(()));
}

#[test]
fn skill_gate_entry_filter_removes_disabled_folders_keeps_enabled_same_name() {
    let records = vec![
        rec("installed:/inst/alpha", "alpha", "/inst/alpha", false),
        rec("system:/sys/alpha", "alpha", "/sys/alpha", true),
        rec("custom:/cust/g", "gamma", "/cust/g", false),
    ];
    let entries = vec![
        tessari_chat_infrastructure::tools::SkillEntry {
            name: "alpha".to_string(),
            description: "disabled folder".to_string(),
            folder: PathBuf::from("/inst/alpha"),
        },
        tessari_chat_infrastructure::tools::SkillEntry {
            name: "alpha".to_string(),
            description: "enabled folder".to_string(),
            folder: PathBuf::from("/sys/alpha"),
        },
        tessari_chat_infrastructure::tools::SkillEntry {
            name: "gamma".to_string(),
            description: "custom disabled".to_string(),
            folder: Path::new("/cust/g").to_path_buf(),
        },
    ];
    let kept = enabled_skill_entries_only(&records, entries);
    assert_eq!(kept.len(), 1, "only entry from enabled folder survives");
    assert_eq!(kept[0].folder, PathBuf::from("/sys/alpha"));
}

struct NoopSkillEngine;

impl tessari_chat_core::engines::Engine for NoopSkillEngine {
    fn stream_chat(
        &self,
        _request: tessari_chat_core::engines::ChatRequest,
    ) -> futures::stream::BoxStream<
        '_,
        tessari_chat_core::Result<tessari_chat_core::engines::EngineEvent>,
    > {
        Box::pin(futures::stream::iter(vec![Ok(
            tessari_chat_core::engines::EngineEvent::Done,
        )]))
    }
    fn context_window(&self) -> Option<u64> {
        Some(4096)
    }
}

fn ok<T, E: std::fmt::Display>(r: Result<T, E>) -> T {
    r.unwrap_or_else(|e| panic!("unexpected error: {e}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_store_store_markdown_refuses_disabled_end_to_end() {
    use tessari_chat_types::EngineId;
    use tessari_chat_ui::views::ChatStore;

    let base = std::env::temp_dir().join(format!("skill-md-gate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let skills_root = base.join("skills");
    for (dir_name, marker) in [
        ("off-skill", "OFF_BODY_NEVER_LEAK"),
        ("on-skill", "ON_BODY_OK"),
    ] {
        let d = skills_root.join(dir_name);
        ok(std::fs::create_dir_all(&d));
        ok(std::fs::write(
            d.join("SKILL.md"),
            format!("---\nname: {dir_name}\ndescription: test skill\n---\n\n{marker}\n"),
        ));
    }

    let storage = ok(tessari_chat_storage::Storage::in_memory().await);
    let services = crate::store::StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let store = crate::store::StorageStore::new(
        services,
        base.join("engines"),
        vec![("installed", skills_root.clone())],
        std::sync::Arc::new(NoopSkillEngine),
        EngineId::new("fake"),
        "fake".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    );
    let items = ok(store.refresh_skills().await);
    assert_eq!(items.len(), 2);
    assert!(
        items.iter().all(|s| s.enabled),
        "refreshed skills default enabled"
    );

    let off_item = items
        .iter()
        .find(|s| s.name == "off-skill")
        .unwrap_or_else(|| panic!("off-skill row missing"));
    ok(storage.skills().set_enabled(&off_item.id, false).await);

    let mapped = ok(store.load_skills().await);
    let off_mapped = mapped
        .iter()
        .find(|s| s.name == "off-skill")
        .unwrap_or_else(|| panic!("off item missing"));
    assert!(
        !off_mapped.enabled,
        "load_skills maps persisted enabled=false"
    );

    let err = store.skill_markdown("off-skill".to_string()).await;
    assert_eq!(
        err,
        Err("Skill 'off-skill' is disabled in Settings".to_string())
    );

    let ok_md = ok(store.skill_markdown("on-skill".to_string()).await);
    assert!(ok_md.1.contains("ON_BODY_OK"), "enabled skill body loads");
    assert!(!ok_md.1.contains("OFF_BODY_NEVER_LEAK"));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn skill_to_item_maps_load_error_for_missing_md() {
    let row = rec(
        "installed:/no-such-dir-xyz/alpha",
        "alpha",
        "/no-such-dir-xyz/alpha",
        false,
    );
    let item = crate::store::to_skill_item(row);
    assert!(!item.enabled, "enabled=false mapped");
    assert!(
        item.load_error.is_some(),
        "missing SKILL.md on disk produces load_error"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skill_store_store_set_skill_enabled_persists_and_returns_list() {
    use tessari_chat_types::EngineId;
    use tessari_chat_ui::views::ChatStore;

    let base = std::env::temp_dir().join(format!("skill-set-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let skills_root = base.join("skills");
    let d = skills_root.join("one");
    ok(std::fs::create_dir_all(&d));
    ok(std::fs::write(
        d.join("SKILL.md"),
        "---\nname: one\ndescription: first\n---\n\nbody\n",
    ));

    let storage = ok(tessari_chat_storage::Storage::in_memory().await);
    let services = crate::store::StorageServices {
        chats: storage.chats(),
        skills: storage.skills(),
        engines: storage.engines(),
        model_settings: storage.model_settings(),
        settings: storage.settings(),
        mcp_servers: storage.mcp_servers(),
        cloud_providers: storage.cloud_providers(),
    };
    let store = crate::store::StorageStore::new(
        services,
        base.join("engines"),
        vec![("installed", skills_root.clone())],
        std::sync::Arc::new(NoopSkillEngine),
        EngineId::new("fake"),
        "fake".to_string(),
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default(),
    );
    let items = ok(store.refresh_skills().await);
    let id = items
        .first()
        .unwrap_or_else(|| panic!("expected 1 item"))
        .id
        .clone();
    assert!(
        items[0].enabled && items[0].load_error.is_none(),
        "readable skill starts enabled without load error"
    );

    let after_off = ok(ChatStore::set_skill_enabled(&store, id.clone(), false).await);
    assert_eq!(after_off.len(), 1);
    assert!(
        !after_off[0].enabled,
        "returned list reflects disabled state"
    );
    let db_rows = ok(storage.skills().list().await);
    assert!(!db_rows[0].enabled, "DB row persisted disabled");

    let after_on = ok(ChatStore::set_skill_enabled(&store, id, true).await);
    assert!(
        after_on[0].enabled,
        "returned list reflects re-enabled state"
    );
    assert!(
        ok(storage.skills().list().await)[0].enabled,
        "DB row persisted re-enabled"
    );

    let _ = std::fs::remove_dir_all(&base);
}
