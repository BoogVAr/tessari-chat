//! Offline folder copy, external link, remove-keep-files and marketplace tests.

use std::path::Path;
use std::process::Command;

use tessari_chat_storage::plugins::PluginOrigin;
use tessari_chat_storage::Storage;

use crate::cloud_engine_test_support::{make_store, TempDirGuard};
use crate::plugin_install::{
    install_folder_copy, register_external_plugin, remove_plugin, scan_plugins_home,
    set_plugin_enabled,
};
use crate::plugin_marketplace::{add_marketplace, install_marketplace_entry, update_marketplace};
use tessari_chat_ui::views::ChatStore;

static NEXT_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn tmp_root(tag: &str) -> TempDirGuard {
    let seq = NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "tessari-pg2p-inst-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap_or_else(|e| panic!("mkdir tmp: {e}"));
    TempDirGuard(p)
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("mkdir: {e}"));
    }
    std::fs::write(path, content).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

fn make_skill_plugin(dir: &Path, plugin_name: &str, skill_name: &str) {
    write_file(
        &dir.join(".claude-plugin").join("plugin.json"),
        &format!("{{\"name\":\"{plugin_name}\",\"version\":\"1.0.0\"}}"),
    );
    write_file(
        &dir.join("skills").join(skill_name).join("SKILL.md"),
        &format!(
            "---\nname: {skill_name}\ndescription: {skill_name} skill\n---\nbody of {skill_name}\n"
        ),
    );
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-c")
        .arg("user.name=Fixture")
        .arg("-c")
        .arg("user.email=fixture@example.com")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("spawn git: {e}"));
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn pg2p_folder_copy_external_link_and_remove_keep_files() {
    let guard = tmp_root("copy-ext");
    let root = &guard.0;
    let plugins_root = root.join("home-plugins");
    let src_copy = root.join("external-source-copy");
    make_skill_plugin(&src_copy, "copied-plug", "s-copy");
    let ext_dir = root.join("linked-external");
    make_skill_plugin(&ext_dir, "linked-plug", "s-link");

    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage: {e}"));
    let svc = storage.plugins();
    let settings = storage.settings();

    let ov1 = install_folder_copy(&svc, &settings, &plugins_root, &src_copy.to_string_lossy())
        .await
        .unwrap_or_else(|e| panic!("install folder copy: {e}"));
    assert_eq!(ov1.plugins.len(), 1);
    let copy_row = &ov1.plugins[0];
    assert_eq!(copy_row.origin, PluginOrigin::ManagedFolder.as_str());
    let managed_dir = Path::new(&copy_row.plugin_dir);
    assert!(
        managed_dir.starts_with(
            plugins_root
                .canonicalize()
                .unwrap_or_else(|e| panic!("canon: {e}"))
                .as_path()
        ) || managed_dir.starts_with(&plugins_root)
    );
    assert!(
        managed_dir.join("skills/s-copy/SKILL.md").is_file(),
        "copy exists in home plugins folder"
    );
    assert!(
        src_copy.join("SKILL.md").is_file() || src_copy.join("skills/s-copy/SKILL.md").is_file(),
        "source untouched"
    );

    let ov2 = register_external_plugin(&svc, &settings, &plugins_root, &ext_dir.to_string_lossy())
        .await
        .unwrap_or_else(|e| panic!("link external: {e}"));
    assert_eq!(ov2.plugins.len(), 2);
    let ext_row = ov2
        .plugins
        .iter()
        .find(|r| r.name == "linked-plug")
        .unwrap_or_else(|| panic!("linked row present"));
    assert_eq!(
        Path::new(&ext_row.plugin_dir),
        ext_dir
            .canonicalize()
            .unwrap_or_else(|e| panic!("canon ext: {e}"))
    );
    assert_eq!(ext_row.origin, PluginOrigin::External.as_str());
    assert!(
        !ext_row.is_git,
        "external folder never gets git pull writer"
    );

    // Remove external: files kept on disk, row hidden.
    let after_rm_ext = remove_plugin(&svc, &settings, &plugins_root, &ext_row.id)
        .await
        .unwrap_or_else(|e| panic!("remove external: {e}"));
    assert_eq!(
        after_rm_ext.plugins.len(),
        1,
        "removed external hidden from active list"
    );
    assert!(
        ext_dir.join("skills/s-link/SKILL.md").is_file(),
        "Remove NEVER deletes external folder files"
    );

    // Re-link external explicitly -> unarchives.
    let relink =
        register_external_plugin(&svc, &settings, &plugins_root, &ext_dir.to_string_lossy())
            .await
            .unwrap_or_else(|e| panic!("relink external: {e}"));
    assert_eq!(
        relink.plugins.len(),
        2,
        "explicit link unarchives previously removed external plugin"
    );

    // Remove managed copy too -> home loose folder remains on disk and scan does NOT resurrect it.
    remove_plugin(&svc, &settings, &plugins_root, &copy_row.id)
        .await
        .unwrap_or_else(|e| panic!("remove copy: {e}"));
    remove_plugin(
        &svc,
        &settings,
        &plugins_root,
        &relink
            .plugins
            .iter()
            .find(|r| r.name == "linked-plug")
            .map(|r| r.id.clone())
            .unwrap_or_default(),
    )
    .await
    .unwrap_or_else(|e| panic!("remove linked: {e}"));
    assert!(
        managed_dir.join("SKILL.md").is_file() || managed_dir.join("skills").is_dir(),
        "managed copy folder kept on disk after Remove"
    );
    scan_plugins_home(&svc, &plugins_root)
        .await
        .unwrap_or_else(|e| panic!("scan: {e}"));
    let after_scan = build_overview_checked(&svc, &settings, &plugins_root).await;
    assert!(
        after_scan.plugins.iter().all(|r| r.name != "copied-plug"),
        "folder dropped/left in home plugins dir is NOT auto-revived after Remove (archived preserved)"
    );

    // Drop a brand-new folder directly into home plugins dir -> scan discovers it (install method #1 drop).
    let dropped = plugins_root.join("dropped-directly");
    make_skill_plugin(&dropped, "dropped-plug", "s-drop");
    scan_plugins_home(&svc, &plugins_root)
        .await
        .unwrap_or_else(|e| panic!("scan dropped: {e}"));
    let ov_scan = build_overview_checked(&svc, &settings, &plugins_root).await;
    assert!(
        ov_scan
            .plugins
            .iter()
            .any(|r| r.name == "dropped-plug" && r.enabled),
        "dropping plugin folder into home plugins folder + scan registers it enabled"
    );

    // Enable/disable persisted state reflected in overview.
    let dp = ov_scan
        .plugins
        .iter()
        .find(|r| r.name == "dropped-plug")
        .map(|r| r.id.clone())
        .unwrap_or_default();
    let ov_t = set_plugin_enabled(&svc, &settings, &plugins_root, &dp, false)
        .await
        .unwrap_or_else(|e| panic!("disable dropped: {e}"));
    assert!(!ov_t
        .plugins
        .iter()
        .find(|r| r.id == dp)
        .map(|r| r.enabled)
        .unwrap_or(true));
    assert!(
        ov_t.commands.iter().all(|c| c.plugin_id != dp),
        "disabled plugin commands absent from active overview commands"
    );
}

async fn build_overview_checked(
    svc: &tessari_chat_storage::plugins::PluginsService,
    settings: &tessari_chat_storage::settings::SettingsService,
    root: &Path,
) -> tessari_chat_ui::plugin_state::PluginOverviewData {
    crate::plugin_overview::build_overview(svc, settings, root, None)
        .await
        .unwrap_or_else(|e| panic!("overview: {e}"))
}

#[tokio::test]
async fn pg2p_marketplace_local_and_git_entry_install_offline() {
    let guard = tmp_root("market");
    let root = &guard.0;
    let plugins_root = root.join("home-plugins");
    let mkt_dir = root.join("local-market");
    make_skill_plugin(&mkt_dir.join("packs/p1"), "pack-one", "alpha");
    make_skill_plugin(&mkt_dir.join("packs/bare"), "pack-bare", "beta");
    write_file(
        &mkt_dir.join(".claude-plugin").join("marketplace.json"),
        r#"{
            "name": "local-mkt",
            "owner": {"name": "tester"},
            "metadata": {"pluginRoot": "./packs"},
            "plugins": [
                {"name": "p1", "source": "./packs/p1", "description": "First pack"},
                {"name": "bare", "source": "bare"},
                {"name": "esc", "source": "./packs/../../outside"},
                {"name": "npm-e", "source": {"source": "npm", "package": "left-pad"}}
            ]
        }"#,
    );
    write_file(
        &root.join("outside/SKILL.md"),
        "---\nname: outside\n---\nno",
    );

    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage: {e}"));
    let svc = storage.plugins();
    let settings = storage.settings();

    let ov1 = add_marketplace(&svc, &settings, &plugins_root, &mkt_dir.to_string_lossy())
        .await
        .unwrap_or_else(|e| panic!("add local marketplace: {e}"));
    assert_eq!(ov1.marketplaces.len(), 1);
    let m = &ov1.marketplaces[0];
    assert_eq!(m.name, "local-mkt");
    assert_eq!(m.entries.len(), 4);
    let e_p1 = m
        .entries
        .iter()
        .find(|e| e.name == "p1")
        .unwrap_or_else(|| panic!("p1 entry"));
    let e_bare = m
        .entries
        .iter()
        .find(|e| e.name == "bare")
        .unwrap_or_else(|| panic!("bare entry"));
    let e_esc = m
        .entries
        .iter()
        .find(|e| e.name == "esc")
        .unwrap_or_else(|| panic!("esc entry"));
    let e_npm = m
        .entries
        .iter()
        .find(|e| e.name == "npm-e")
        .unwrap_or_else(|| panic!("npm entry"));
    assert!(
        e_p1.supported && e_bare.supported,
        "contained relative and pluginRoot bare sources supported"
    );
    assert!(
        !e_esc.supported && !e_npm.supported,
        "escaping relative and npm source marked unsupported"
    );

    let ov2 = install_marketplace_entry(&svc, &settings, &plugins_root, "local-mkt", "p1")
        .await
        .unwrap_or_else(|e| panic!("install p1 from marketplace: {e}"));
    assert!(
        ov2.plugins
            .iter()
            .any(|p| p.name == "pack-one" && p.origin == PluginOrigin::Marketplace.as_str()),
        "marketplace entry installed as copy in home plugins"
    );
    assert!(ov2
        .plugins
        .iter()
        .any(|p| p.skills_preview.contains(&"pack-one:alpha".to_string())));

    // Unsupported npm entry install refused with its unsupported reason.
    match install_marketplace_entry(&svc, &settings, &plugins_root, "local-mkt", "npm-e").await {
        Err(err) => assert!(
            err.contains("npm") || err.contains("unsupported"),
            "refusal reason names unsupported source: {err}"
        ),
        Ok(_) => panic!("unsupported npm entry must NEVER install"),
    }
    match install_marketplace_entry(&svc, &settings, &plugins_root, "local-mkt", "esc").await {
        Err(_) => {}
        Ok(_) => panic!("escaping relative source must be refused on install too"),
    }

    // Git marketplace via file:// bare repo -> add clones locally, install + update work offline.
    let git_mkt_src = root.join("git-mkt-src");
    make_skill_plugin(&git_mkt_src.join("sub/gplug"), "git-mkt-plug", "gskill");
    write_file(
        &git_mkt_src.join("marketplace.json"),
        r#"{"name":"git-mkt","owner":{"name":"t"},"plugins":[{"name":"g1","source":"./sub/gplug"}]}"#,
    );
    git(&git_mkt_src, &["init", "-q"]);
    git(&git_mkt_src, &["add", "."]);
    git(&git_mkt_src, &["commit", "-q", "-m", "v1"]);
    let bare_repo = root.join("git-mkt.git");
    git(
        root,
        &[
            "clone",
            "--bare",
            "-q",
            &git_mkt_src.to_string_lossy(),
            &bare_repo.to_string_lossy(),
        ],
    );
    let git_mkt_url = format!("file://{}", bare_repo.display());
    let ov_g = add_marketplace(&svc, &settings, &plugins_root, &git_mkt_url)
        .await
        .unwrap_or_else(|e| panic!("add git marketplace: {e}"));
    assert_eq!(ov_g.marketplaces.len(), 2);
    assert!(
        ov_g.marketplaces
            .iter()
            .any(|m| m.name == "git-mkt" && m.is_git),
        "git marketplace cloned with is_git=true"
    );
    let ov_gi = install_marketplace_entry(&svc, &settings, &plugins_root, "git-mkt", "g1")
        .await
        .unwrap_or_else(|e| panic!("install from git marketplace: {e}"));
    assert!(
        ov_gi.plugins.iter().any(|p| p.name == "git-mkt-plug"),
        "git marketplace relative plugin installed"
    );
    let ov_gu = update_marketplace(&svc, &settings, &plugins_root, "git-mkt")
        .await
        .unwrap_or_else(|e| panic!("update git marketplace: {e}"));
    assert_eq!(
        ov_gu.marketplaces.len(),
        2,
        "git marketplace update succeeds offline"
    );
}

#[tokio::test]
async fn pg2p_store_trait_bridge_install_toggle_overview() {
    let (base_store, storage, guard) = make_store().await;
    let plugins_root = guard.0.join("store-plugins");
    let store = base_store
        .with_plugins_service(storage.plugins())
        .with_plugins_root(plugins_root.clone());
    let src = guard.0.join("bridge-src");
    make_skill_plugin(&src, "bridge-plug", "bskill");

    let store_ref: &dyn ChatStore = &store;
    let ov1 = store_ref
        .install_plugin_folder(src.to_string_lossy().into_owned())
        .await
        .unwrap_or_else(|e| panic!("trait install_plugin_folder: {e}"));
    assert_eq!(
        ov1.plugins.len(),
        1,
        "StorageStore ChatStore bridge install returns real overview"
    );
    let id = ov1.plugins[0].id.clone();

    let ov2 = store_ref
        .set_plugin_enabled(id.clone(), false)
        .await
        .unwrap_or_else(|e| panic!("trait set_plugin_enabled: {e}"));
    assert!(
        !ov2.plugins[0].enabled,
        "trait disable reflects in overview"
    );
    let listed = store_ref
        .load_plugins()
        .await
        .unwrap_or_else(|e| panic!("trait load_plugins: {e}"));
    assert_eq!(listed.len(), 1);
    assert!(
        !listed[0].enabled,
        "trait load_plugins returns disabled persisted row"
    );

    let ov3 = store_ref
        .remove_plugin(id)
        .await
        .unwrap_or_else(|e| panic!("trait remove_plugin: {e}"));
    assert!(
        ov3.plugins.is_empty(),
        "trait remove_plugin archives row out of overview"
    );
}
