//! W4 plugin MCP lifecycle and per-item toggle reopen persistence tests.

use tessari_chat_storage::Storage;
use tessari_chat_ui::views::ChatStore;

use super::plugin_w4_test_support::{
    make_full_plugin, make_store, open_disk_retry, write_file, TestDir,
};
use crate::mcp_manager_fixtures::PyDir;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg3_plugin_mcp_connects_and_disconnects_per_plugin_review_and_item() {
    let t = TestDir::new("mcp");
    let py = PyDir::new();
    let d = py.draft_stdio("basic", true);
    let py_cmd = d.command.clone().unwrap_or_default();
    let py_args = d.args.clone();

    let storage = Storage::open_tessarikv(&t.0.join("db"))
        .await
        .unwrap_or_else(|e| panic!("open storage: {e}"));
    let mut user_draft = py.draft_stdio("basic", false);
    user_draft.name = "user-owned-mcp".to_string();
    storage
        .mcp_servers()
        .create(user_draft)
        .await
        .unwrap_or_else(|e| panic!("seed user mcp row: {e}"));

    let plug = t.0.join("external-pack");
    make_full_plugin(&plug, Some((&py_cmd, py_args)));
    let store = make_store(&t.0, &storage);
    let mgr = store.mcp_manager();

    let ov = store
        .register_external_plugin(plug.to_string_lossy().to_string())
        .await
        .unwrap_or_else(|e| panic!("link plugin: {e}"));
    let pid = ov.plugins[0].id.clone();

    let snap1 = mgr.connected_tools_snapshot().await;
    assert!(
        snap1
            .iter()
            .any(|s| s.server_name == "pack:srv" && s.tools.len() == 3),
        "active plugin MCP server <plugin>:<server> auto-connected with tools, got {snap1:?}"
    );
    let offer_on = crate::mcp_tools::build_mcp_tool_offer(
        &snap1,
        &[],
        tessari_chat_ui::ComposerMode::Auto,
        "",
        &crate::mcp_tool_prefs::McpToolPrefs::default(),
    );
    assert!(
        !offer_on.specs.is_empty() && offer_on.specs.iter().all(|s| s.name.contains("pack_srv")),
        "active plugin MCP tools enter chat tool offer under mcp__pack_srv__ namespace"
    );
    let wire = crate::mcp_tools::namespace_mcp_tool("pack:srv", "t0").unwrap_or_default();
    assert!(
        wire.starts_with("mcp__pack_srv__")
            && wire
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "wire MCP tool name sanitized while server name stays namespaced: {wire}"
    );

    store
        .set_plugin_mcp_item_enabled(pid.clone(), "srv".to_string(), false)
        .await
        .unwrap_or_else(|e| panic!("disable mcp item: {e}"));
    let snap2 = mgr.connected_tools_snapshot().await;
    assert!(
        snap2.iter().all(|s| s.server_name != "pack:srv"),
        "disabled MCP item disconnected"
    );
    let names2: Vec<String> = storage
        .mcp_servers()
        .list()
        .await
        .unwrap_or_else(|e| panic!("mcp list: {e}"))
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert!(
        !names2.iter().any(|n| n == "pack:srv"),
        "plugin MCP row removed on item disable"
    );
    assert!(
        names2.iter().any(|n| n == "user-owned-mcp"),
        "user-owned MCP row never touched"
    );

    store
        .set_plugin_mcp_item_enabled(pid.clone(), "srv".to_string(), true)
        .await
        .unwrap_or_else(|e| panic!("re-enable mcp item: {e}"));
    let snap3 = mgr.connected_tools_snapshot().await;
    assert!(
        snap3.iter().any(|s| s.server_name == "pack:srv"),
        "re-enabled item reconnects"
    );

    store
        .set_plugin_enabled(pid.clone(), false)
        .await
        .unwrap_or_else(|e| panic!("disable plugin: {e}"));
    let snap4 = mgr.connected_tools_snapshot().await;
    assert!(
        snap4.iter().all(|s| s.server_name != "pack:srv"),
        "plugin disable closes MCP session and drops tools"
    );
    let offer_off = crate::mcp_tools::build_mcp_tool_offer(
        &snap4,
        &[],
        tessari_chat_ui::ComposerMode::Auto,
        "",
        &crate::mcp_tool_prefs::McpToolPrefs::default(),
    );
    assert!(
        offer_off.specs.iter().all(|s| !s.name.contains("pack_srv")),
        "no plugin MCP tool offered in chat after plugin disable"
    );

    store
        .set_plugin_enabled(pid.clone(), true)
        .await
        .unwrap_or_else(|e| panic!("enable plugin: {e}"));
    assert!(mgr
        .connected_tools_snapshot()
        .await
        .iter()
        .any(|s| s.server_name == "pack:srv"));

    storage
        .plugins()
        .set_pending_fingerprint(&pid, "changed-fingerprint", true)
        .await
        .unwrap_or_else(|e| panic!("set pending review: {e}"));
    store
        .sync_plugins_and_skills()
        .await
        .unwrap_or_else(|e| panic!("sync plugins and skills: {e}"));
    let snap5 = mgr.connected_tools_snapshot().await;
    assert!(
        snap5.iter().all(|s| s.server_name != "pack:srv"),
        "pending capability review pauses plugin MCP auto-connect and removes live tools"
    );

    let _ = mgr.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg3_per_item_hook_toggles_persist_across_storage_reopen() {
    let t = TestDir::new("reopen");
    let db_dir = t.0.join("db");
    let (pid, rule_key, cmd_key) = {
        let storage = Storage::open_tessarikv(&db_dir)
            .await
            .unwrap_or_else(|e| panic!("open storage: {e}"));
        let store = make_store(&t.0, &storage);
        let plug = t.0.join("external-pack");
        make_full_plugin(&plug, None);
        let ov = store
            .register_external_plugin(plug.to_string_lossy().to_string())
            .await
            .unwrap_or_else(|e| panic!("link: {e}"));
        let item = &ov.plugins[0];
        assert!(
            !item.hook_rule_items.is_empty(),
            "declarative rules listed in overview"
        );
        assert!(
            !item.command_hook_items.is_empty(),
            "command hooks listed in overview"
        );
        let pid = item.id.clone();
        let rk = item.hook_rule_items[0].key.clone();
        let ck = item.command_hook_items[0].key.clone();

        let ov1 = store
            .set_plugin_hook_item_enabled(pid.clone(), rk.clone(), false)
            .await
            .unwrap_or_else(|e| panic!("set hook item disabled: {e}"));
        let hi = ov1.plugins[0]
            .hook_rule_items
            .iter()
            .find(|h| h.key == rk)
            .unwrap_or_else(|| panic!("rule still present"));
        assert!(!hi.enabled, "toggled declarative rule disabled in overview");

        let ov2 = store
            .set_plugin_command_item_enabled(pid.clone(), ck.clone(), false)
            .await
            .unwrap_or_else(|e| panic!("set command hook item disabled: {e}"));
        assert!(
            ov2.plugins[0]
                .command_hook_items
                .iter()
                .any(|h| h.key == ck && !h.enabled),
            "toggled command hook item disabled in overview"
        );
        (pid, rk, ck)
    };

    let storage2 = open_disk_retry(&db_dir).await;
    let store2 = make_store(&t.0, &storage2);
    let ov = store2
        .load_plugin_overview()
        .await
        .unwrap_or_else(|e| panic!("load overview after reopen: {e}"));
    let p = ov
        .plugins
        .iter()
        .find(|p| p.id == pid)
        .unwrap_or_else(|| panic!("plugin survives reopen"));
    assert!(
        p.hook_rule_items
            .iter()
            .any(|h| h.key == rule_key && !h.enabled),
        "rule disabled flag persisted"
    );
    assert!(
        p.command_hook_items
            .iter()
            .any(|h| h.key == cmd_key && !h.enabled),
        "command hook disabled flag persisted"
    );

    let ov_on = store2
        .set_plugin_hook_item_enabled(pid, rule_key, true)
        .await
        .unwrap_or_else(|e| panic!("re-enable hook item: {e}"));
    assert!(ov_on.plugins[0].hook_rule_items.iter().all(|h| h.enabled));
}

fn run_git_ok(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-c")
        .arg("user.name=Fixture")
        .arg("-c")
        .arg("user.email=fixture@example.com")
        .arg("-c")
        .arg("core.hooksPath=/dev/null")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap_or_else(|e| panic!("run git: {e}"));
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pg2_marketplace_git_subdir_and_url_sources_install_offline_contained() {
    let t = TestDir::new("mkt-subdir");
    let origin = t.0.join("origin-sub");
    std::fs::create_dir_all(&origin).unwrap_or_else(|e| panic!("mkdir: {e}"));
    run_git_ok(&origin, &["init", "-q"]);
    write_file(
        &origin.join("plugins/sub/.claude-plugin/plugin.json"),
        r#"{"name":"sub-plug","version":"1.0.0"}"#,
    );
    write_file(
        &origin.join("plugins/sub/skills/s1/SKILL.md"),
        "---\nname: s1\ndescription: sub skill\n---\nSUB SKILL\n",
    );
    write_file(
        &origin.join("plugins/other/.claude-plugin/plugin.json"),
        r#"{"name":"decoy-plug"}"#,
    );
    run_git_ok(&origin, &["add", "."]);
    run_git_ok(&origin, &["commit", "-q", "-m", "init"]);
    let sub_repo_url = format!("file://{}", origin.display());

    let origin_root = t.0.join("origin-root-plug");
    std::fs::create_dir_all(&origin_root).unwrap_or_else(|e| panic!("mkdir: {e}"));
    run_git_ok(&origin_root, &["init", "-q"]);
    write_file(
        &origin_root.join(".claude-plugin/plugin.json"),
        r#"{"name":"url-plug","version":"2.0.0"}"#,
    );
    run_git_ok(&origin_root, &["add", "."]);
    run_git_ok(&origin_root, &["commit", "-q", "-m", "init"]);
    let plain_repo_url = format!("file://{}", origin_root.display());

    let mkt = t.0.join("local-mkt");
    write_file(
        &mkt.join(".claude-plugin/marketplace.json"),
        &serde_json::json!({
            "name": "sub-market",
            "plugins": [
                {"name": "sub-entry", "source": {"source": "git-subdir", "url": sub_repo_url, "path": "plugins/sub"}},
                {"name": "url-entry", "source": {"source": "url", "url": plain_repo_url}},
                {"name": "bad-sub", "source": {"source": "git-subdir", "url": sub_repo_url, "path": "../escape"}}
            ]
        })
        .to_string(),
    );

    let storage = Storage::open_tessarikv(&t.0.join("db"))
        .await
        .unwrap_or_else(|e| panic!("open storage: {e}"));
    let store = make_store(&t.0, &storage);
    let mkt_ov = store
        .add_marketplace(mkt.to_string_lossy().to_string())
        .await
        .unwrap_or_else(|e| panic!("add local marketplace: {e}"));
    let mitem = mkt_ov
        .marketplaces
        .iter()
        .find(|m| m.name == "sub-market")
        .unwrap_or_else(|| panic!("market added: {:?}", mkt_ov.marketplaces));
    let by_name = |n: &str| {
        mitem
            .entries
            .iter()
            .find(|e| e.name == n)
            .unwrap_or_else(|| panic!("entry {n} listed"))
    };
    assert!(by_name("sub-entry").supported, "git-subdir entry supported");
    assert!(by_name("url-entry").supported, "url git entry supported");
    assert!(
        !by_name("bad-sub").supported,
        "escaping git-subdir path unsupported"
    );

    let ov_sub = store
        .install_marketplace_entry("sub-market".to_string(), "sub-entry".to_string())
        .await
        .unwrap_or_else(|e| panic!("install git-subdir entry: {e}"));
    let sub_p = ov_sub
        .plugins
        .iter()
        .find(|p| p.name == "sub-plug")
        .unwrap_or_else(|| panic!("sub-plug installed: {:?}", ov_sub.plugins));
    assert!(sub_p.is_git && sub_p.origin == "marketplace");
    let norm_dir = sub_p.plugin_dir.replace('\\', "/");
    assert!(
        norm_dir.ends_with("/sub-entry/plugins/sub"),
        "plugin_dir is contained subdir inside clone root: {}",
        sub_p.plugin_dir
    );
    assert!(
        ov_sub.plugins.iter().all(|p| p.name != "decoy-plug"),
        "sibling plugin outside subdir is NOT installed"
    );

    let ov_url = store
        .install_marketplace_entry("sub-market".to_string(), "url-entry".to_string())
        .await
        .unwrap_or_else(|e| panic!("install url entry: {e}"));
    assert!(ov_url
        .plugins
        .iter()
        .any(|p| p.name == "url-plug" && p.is_git));

    let scanned = store
        .scan_plugins()
        .await
        .unwrap_or_else(|e| panic!("scan after subdir install: {e}"));
    assert_eq!(
        scanned.plugins.len(),
        2,
        "loose home scan must not re-add container root of subdir plugin: {:?}",
        scanned
            .plugins
            .iter()
            .map(|p| (&p.name, &p.plugin_dir))
            .collect::<Vec<_>>()
    );

    assert!(
        store
            .install_marketplace_entry("sub-market".to_string(), "bad-sub".to_string())
            .await
            .is_err(),
        "unsupported escaping git-subdir refused on install"
    );
    let _ = store.mcp_manager().shutdown().await;
}
