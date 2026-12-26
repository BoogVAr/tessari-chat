//! W4 skills and command bridge integration tests on real StorageStore.

use tessari_chat_storage::Storage;
use tessari_chat_ui::views::ChatStore;

use super::plugin_w4_test_support::{make_full_plugin, make_store, write_file, TestDir};
use crate::store::build_turn_skill_entries;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg3_plugin_skills_sync_namespaced_only_and_removed_on_plugin_disable() {
    let t = TestDir::new("skills");
    let storage = Storage::open_tessarikv(&t.0.join("db"))
        .await
        .unwrap_or_else(|e| panic!("open storage: {e}"));
    let store = make_store(&t.0, &storage);

    let plug = t.0.join("external-pack");
    make_full_plugin(&plug, None);

    let custom_dir = t.0.join("custom-beta-dir");
    write_file(
        &custom_dir.join("SKILL.md"),
        "---\nname: custom-beta\ndescription: custom beta\n---\nCUSTOM BETA BODY\n",
    );
    let custom_path = custom_dir.to_string_lossy().to_string();
    store
        .register_custom_skill(custom_path.clone())
        .await
        .unwrap_or_else(|e| panic!("register custom: {e}"));

    let ov = store
        .register_external_plugin(plug.to_string_lossy().to_string())
        .await
        .unwrap_or_else(|e| panic!("link external: {e}"));
    let pid = ov.plugins[0].id.clone();

    let rows = storage
        .skills()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list: {e}"));
    let prow = rows
        .iter()
        .find(|r| r.name == "pack:alpha")
        .unwrap_or_else(|| {
            panic!("plugin skill pack:alpha must be synced into skills registry, got {rows:?}")
        });
    assert_eq!(
        prow.source.as_str(),
        "plugin",
        "plugin skill has plugin source"
    );

    let (md_name, md_text) = store
        .skill_markdown("pack:alpha".to_string())
        .await
        .unwrap_or_else(|e| panic!("skill_markdown namespaced: {e}"));
    assert_eq!(md_name, "pack:alpha");
    assert!(
        md_text.contains("PACK ALPHA BODY"),
        "skill_markdown reads plugin SKILL.md body"
    );
    assert!(
        store.skill_markdown("alpha".to_string()).await.is_err(),
        "bare unprefixed name alpha must NEVER resolve from a plugin folder"
    );

    let (entries, custom_folders) = build_turn_skill_entries(&rows, &[]);
    assert!(
        entries.iter().any(|e| e.name == "pack:alpha"),
        "turn entries include namespaced skill"
    );
    assert!(
        !entries.iter().any(|e| e.name == "alpha"),
        "turn entries never include unprefixed plugin skill duplicate"
    );
    assert!(
        !custom_folders.contains(&plug.join("skills/alpha")),
        "custom_skill_folders must not contain plugin skill folders"
    );
    assert!(
        custom_folders
            .iter()
            .any(|p| p.to_string_lossy() == custom_path),
        "custom folders still include genuine Custom skill folder"
    );

    store
        .set_plugin_enabled(pid.clone(), false)
        .await
        .unwrap_or_else(|e| panic!("disable plugin: {e}"));
    let rows_off = storage
        .skills()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list: {e}"));
    assert!(
        rows_off.iter().all(|r| r.name != "pack:alpha"),
        "disabling plugin drops its skills from SkillsService"
    );
    assert!(store
        .skill_markdown("pack:alpha".to_string())
        .await
        .is_err());

    store
        .set_plugin_enabled(pid.clone(), true)
        .await
        .unwrap_or_else(|e| panic!("enable plugin: {e}"));
    let rows_on = storage
        .skills()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list: {e}"));
    assert!(rows_on.iter().any(|r| r.name == "pack:alpha" && r.enabled));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg3_render_plugin_command_expands_and_rechecks_plugin_enabled() {
    let t = TestDir::new("cmd");
    let storage = Storage::open_tessarikv(&t.0.join("db"))
        .await
        .unwrap_or_else(|e| panic!("open storage: {e}"));
    let store = make_store(&t.0, &storage);
    let plug = t.0.join("external-pack");
    make_full_plugin(&plug, None);

    let ov = store
        .register_external_plugin(plug.to_string_lossy().to_string())
        .await
        .unwrap_or_else(|e| panic!("link: {e}"));
    let pid = ov.plugins[0].id.clone();

    let text = store
        .render_plugin_command("pack:deploy".to_string(), "prod east".to_string())
        .await
        .unwrap_or_else(|e| panic!("render active plugin command: {e}"));
    assert!(
        text.starts_with("Deploy prod/east second=east from "),
        "command expands $ARGUMENTS[0], $ARGUMENTS[1] and 0-based $1 shorthand: {text}"
    );
    let canon_root = plug.canonicalize().unwrap_or_else(|e| panic!("canon: {e}"));
    assert!(text.contains(&canon_root.to_string_lossy().to_string()));
    assert!(
        !text.contains("ARGUMENTS:"),
        "no ARGUMENTS trailer when placeholders consumed args"
    );

    store
        .set_plugin_enabled(pid, false)
        .await
        .unwrap_or_else(|e| panic!("disable: {e}"));
    let err = match store
        .render_plugin_command("pack:deploy".to_string(), "prod".to_string())
        .await
    {
        Ok(v) => panic!("disabled plugin command must refuse, got {v}"),
        Err(e) => e,
    };
    assert!(
        err.contains("disabled"),
        "refusal explicitly names disabled plugin: {err}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg3_skill_and_ref_tools_and_prompt_catalog_use_namespaced_only() {
    let t = TestDir::new("skilltool");
    let storage = Storage::open_tessarikv(&t.0.join("db"))
        .await
        .unwrap_or_else(|e| panic!("open storage: {e}"));
    let store = make_store(&t.0, &storage);
    let plug = t.0.join("external-pack");
    make_full_plugin(&plug, None);
    write_file(
        &plug.join("skills/alpha/references/ref.md"),
        "ALPHA REFERENCE TEXT LINE",
    );

    store
        .register_external_plugin(plug.to_string_lossy().to_string())
        .await
        .unwrap_or_else(|e| panic!("link plugin: {e}"));
    let records = storage
        .skills()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list: {e}"));
    let (raw_entries, custom_folders) = build_turn_skill_entries(&records, &[]);
    let enabled_entries = crate::store::enabled_skill_entries_only(&records, raw_entries);

    let catalog = crate::store::skills_context_note_for_entries(&enabled_entries);
    assert!(catalog.contains("<available_skills>") && catalog.contains("pack:alpha"));

    let out = tessari_chat_infrastructure::tools::execute_skill_tool(
        "skill",
        r#"{"name":"pack:alpha"}"#,
        &enabled_entries,
    )
    .unwrap_or_else(|e| panic!("skill tool namespaced: {e}"));
    assert!(out.contains("PACK ALPHA BODY"));

    let r = tessari_chat_infrastructure::tools::execute_skill_tool(
        "read_skill_ref",
        r#"{"skill":"pack:alpha","file":"references/ref.md"}"#,
        &enabled_entries,
    )
    .unwrap_or_else(|e| panic!("read_skill_ref namespaced: {e}"));
    assert!(r.contains("ALPHA REFERENCE TEXT LINE"));

    assert!(
        tessari_chat_infrastructure::tools::execute_skill_tool(
            "skill",
            r#"{"name":"alpha"}"#,
            &enabled_entries,
        )
        .is_err(),
        "skill tool must NOT resolve bare plugin-local skill name"
    );
    assert!(
        tessari_chat_infrastructure::tools::execute_skill_tool_searching(
            "skill",
            r#"{"name":"alpha"}"#,
            &enabled_entries,
            &[],
            &custom_folders,
            &[],
            &[],
        )
        .is_err(),
        "searching fallback must NOT find plugin skill via custom folders"
    );

    let prow = records
        .iter()
        .find(|r| r.name == "pack:alpha")
        .unwrap_or_else(|| panic!("row present"));
    store
        .set_skill_enabled(prow.id.clone(), false)
        .await
        .unwrap_or_else(|e| panic!("per-skill disable: {e}"));
    let records_off = storage
        .skills()
        .list()
        .await
        .unwrap_or_else(|e| panic!("list: {e}"));
    let (raw_off, _) = build_turn_skill_entries(&records_off, &[]);
    let enabled_off = crate::store::enabled_skill_entries_only(&records_off, raw_off);
    assert!(
        enabled_off.iter().all(|e| e.name != "pack:alpha"),
        "per-skill disabled row excluded from offered entries"
    );
    let catalog_off = crate::store::skills_context_note_for_entries(&enabled_off);
    assert!(
        !catalog_off.contains("pack:alpha"),
        "per-skill disabled skill excluded from prompt catalog"
    );
}
