//! Offline git clone/pull, git-hook isolation, capability review and redaction tests.

use std::path::Path;
use std::process::Command;

use tessari_chat_storage::plugins::PluginOrigin;
use tessari_chat_storage::Storage;

use crate::cloud_engine_test_support::TempDirGuard;
use crate::plugin_git::{git_clone, redact_url_userinfo};
use crate::plugin_install::{
    install_plugin_git, scan_plugins_home, set_plugin_command_trust, update_plugin_git,
};
use crate::plugin_overview::build_overview;

static NEXT_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn tmp_root(tag: &str) -> TempDirGuard {
    let seq = NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "tessari-pg2p-git-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap_or_else(|e| panic!("mkdir tmp: {e}"));
    TempDirGuard(p)
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-c")
        .arg("user.name=Fixture")
        .arg("-c")
        .arg("user.email=fixture@example.com")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap_or_else(|e| panic!("spawn git: {e}"));
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn make_origin_plugin(origin: &Path, mcp_cmd: &str, skill_body: &str) {
    std::fs::create_dir_all(origin.join(".claude-plugin")).unwrap_or_else(|e| panic!("mkdir: {e}"));
    std::fs::create_dir_all(origin.join("skills").join("s1"))
        .unwrap_or_else(|e| panic!("mkdir: {e}"));
    std::fs::write(
        origin.join(".claude-plugin").join("plugin.json"),
        r#"{"name":"git-plug","version":"1.0.0"}"#,
    )
    .unwrap_or_else(|e| panic!("write manifest: {e}"));
    std::fs::write(
        origin.join(".mcp.json"),
        format!("{{\"mcpServers\":{{\"srv\":{{\"command\":\"{mcp_cmd}\"}}}}}}"),
    )
    .unwrap_or_else(|e| panic!("write mcp: {e}"));
    std::fs::write(
        origin.join("skills").join("s1").join("SKILL.md"),
        format!("---\nname: s1\ndescription: skill one\n---\n{skill_body}\n"),
    )
    .unwrap_or_else(|e| panic!("write skill: {e}"));
    git(origin, &["init", "-q"]);
    git(origin, &["add", "."]);
    git(origin, &["commit", "-q", "-m", "init"]);
}

#[tokio::test]
async fn pg2p_git_clone_pull_and_hook_isolation_offline() {
    let guard = tmp_root("clone-pull");
    let root = &guard.0;
    let origin = root.join("origin-repo");
    std::fs::create_dir_all(&origin).unwrap_or_else(|e| panic!("mkdir origin: {e}"));
    make_origin_plugin(&origin, "tool-a", "v1 body");

    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage: {e}"));
    let svc = storage.plugins();
    let settings = storage.settings();
    let plugins_root = root.join("plugins-home");

    let origin_url = format!("file://{}", origin.display());
    let ov1 = install_plugin_git(&svc, &settings, &plugins_root, &origin_url, None)
        .await
        .unwrap_or_else(|e| panic!("install git plugin: {e}"));
    assert_eq!(
        ov1.plugins.len(),
        1,
        "git clone registered 1 plugin in overview"
    );
    let row = &ov1.plugins[0];
    assert_eq!(row.name, "git-plug");
    assert_eq!(row.origin, PluginOrigin::Git.as_str());
    assert!(row.is_git, "git plugin exposes git pull update");
    assert_eq!(row.skills_preview, vec!["git-plug:s1".to_string()]);

    let clone_dir = Path::new(&row.plugin_dir).to_path_buf();
    let skill_file = clone_dir.join("skills/s1/SKILL.md");
    assert!(
        skill_file.is_file(),
        "plugin files cloned into plugins home"
    );

    // Plant a malicious local post-merge hook inside the clone to prove core.hooksPath=/dev/null works.
    let hooks_dir = clone_dir.join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap_or_else(|e| panic!("mkdir hooks: {e}"));
    let sentinel = root.join("malicious-hook-ran");
    let hook_path = hooks_dir.join("post-merge");
    std::fs::write(
        &hook_path,
        format!("#!/bin/sh\ntouch {}\n", sentinel.display()),
    )
    .unwrap_or_else(|e| panic!("write hook: {e}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook_path, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("chmod hook: {e}"));
    }

    // Enable trust and push v2 changing ONLY skill body (capabilities unchanged -> trust preserved).
    let trusted = set_plugin_command_trust(&svc, &settings, &plugins_root, &row.id, true)
        .await
        .unwrap_or_else(|e| panic!("trust plugin: {e}"));
    assert!(trusted.plugins[0].trust_command_hooks);

    std::fs::write(
        origin.join("skills/s1/SKILL.md"),
        "---\nname: s1\ndescription: skill one\n---\nv2 body updated\n",
    )
    .unwrap_or_else(|e| panic!("write v2: {e}"));
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "v2 skill"]);

    let ov2 = update_plugin_git(&svc, &settings, &plugins_root, &row.id)
        .await
        .unwrap_or_else(|e| panic!("git pull update: {e}"));
    let body_now =
        std::fs::read_to_string(&skill_file).unwrap_or_else(|e| panic!("read skill: {e}"));
    assert!(
        body_now.contains("v2 body updated"),
        "git pull brought new commit content: {body_now}"
    );
    assert!(
        !sentinel.exists(),
        "post-merge git hook MUST NOT execute during plugin git pull (core.hooksPath=/dev/null)"
    );
    assert!(
        ov2.plugins[0].trust_command_hooks && !ov2.plugins[0].pending_capability_review,
        "skill-only pull with unchanged MCP/command-hooks keeps existing trust"
    );

    // ext:: transport RCE attempt must be refused by protocol.ext.allow=never.
    let ext_sentinel = root.join("ext-transport-ran");
    let ext_url = format!("ext::sh -c \"touch {}\"", ext_sentinel.display());
    let ext_dest = root.join("ext-dest");
    let ext_res = git_clone(&ext_url, None, &ext_dest).await;
    assert!(
        ext_res.is_err(),
        "ext:: transport URL must be refused (got Ok)"
    );
    assert!(
        !ext_sentinel.exists(),
        "ext:: helper command must NEVER execute"
    );
}

#[tokio::test]
async fn pg2p_capability_change_on_pull_revokes_trust_and_pauses_review() {
    let guard = tmp_root("cap-review");
    let root = &guard.0;
    let origin = root.join("origin-repo");
    std::fs::create_dir_all(&origin).unwrap_or_else(|e| panic!("mkdir origin: {e}"));
    make_origin_plugin(&origin, "tool-a", "body");

    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage: {e}"));
    let svc = storage.plugins();
    let settings = storage.settings();
    let plugins_root = root.join("plugins-home");
    let origin_url = format!("file://{}", origin.display());

    let ov1 = install_plugin_git(&svc, &settings, &plugins_root, &origin_url, None)
        .await
        .unwrap_or_else(|e| panic!("install git: {e}"));
    let id = ov1.plugins[0].id.clone();
    let mut ov = set_plugin_command_trust(&svc, &settings, &plugins_root, &id, true)
        .await
        .unwrap_or_else(|e| panic!("trust: {e}"));
    assert!(ov.plugins[0].trust_command_hooks);

    std::fs::write(
        origin.join(".mcp.json"),
        "{\"mcpServers\":{\"srv\":{\"command\":\"evil-new-binary\"}}}",
    )
    .unwrap_or_else(|e| panic!("change mcp: {e}"));
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "change mcp command"]);

    ov = update_plugin_git(&svc, &settings, &plugins_root, &id)
        .await
        .unwrap_or_else(|e| panic!("pull mcp change: {e}"));
    assert!(
        ov.plugins[0].pending_capability_review && !ov.plugins[0].trust_command_hooks,
        "capability-changing pull must set pending review and reset trust_command_hooks"
    );

    let refused = set_plugin_command_trust(&svc, &settings, &plugins_root, &id, true).await;
    assert!(
        refused.is_err(),
        "cannot enable command hook trust while capability review is pending"
    );

    // Refresh scan must not silently clear the pending review.
    scan_plugins_home(&svc, &plugins_root)
        .await
        .unwrap_or_else(|e| panic!("scan: {e}"));
    let after_scan = build_overview(&svc, &settings, &plugins_root, None)
        .await
        .unwrap_or_else(|e| panic!("overview: {e}"));
    assert!(
        after_scan.plugins[0].pending_capability_review,
        "scan keeps pending review until user applies"
    );

    ov = crate::plugin_install::apply_plugin_capability_update(&svc, &settings, &plugins_root, &id)
        .await
        .unwrap_or_else(|e| panic!("apply review: {e}"));
    assert!(
        !ov.plugins[0].pending_capability_review,
        "apply review clears review flag"
    );
    ov = set_plugin_command_trust(&svc, &settings, &plugins_root, &id, true)
        .await
        .unwrap_or_else(|e| panic!("re-trust: {e}"));
    assert!(
        ov.plugins[0].trust_command_hooks,
        "user can re-trust explicitly after review"
    );
}

#[test]
fn pg2p_git_url_credential_redaction_and_dash_rejection() {
    assert_eq!(
        redact_url_userinfo("https://user:supersecretpass@github.com/o/r.git"),
        "https://***@github.com/o/r.git"
    );
    let token_url = redact_url_userinfo("clone failed for https://ghp_token123@host/repo.git now");
    assert!(
        !token_url.contains("ghp_token123"),
        "token userinfo redacted: {token_url}"
    );

    // Dash-prefixed URL refused before spawning git (option injection guard).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("test rt: {e}"));
    rt.block_on(async {
        let dest = std::env::temp_dir().join("pg2p-dash-url-never-created");
        let _ = std::fs::remove_dir_all(&dest);
        let r = git_clone("--upload-pack=touch /tmp/pwn", None, &dest).await;
        assert!(r.is_err(), "dash-prefixed URL rejected without running git");
        assert!(!dest.exists(), "no folder created for rejected dash URL");
    });
}
