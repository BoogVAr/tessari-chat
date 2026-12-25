//! `SH1` validation, dedupe and real TessariKV reopen tests for `SshHostService`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tessari_chat_types::{validate_port_u32, SshConfigCandidate, SshHostDraft};

use crate::Storage;

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "tessari-sh1-store-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn manual_draft(name: &str) -> SshHostDraft {
    SshHostDraft {
        name: name.to_string(),
        hostname: "10.2.3.4".to_string(),
        port: 22,
        username: "ubuntu".to_string(),
        identity_file: None,
        added_from_config: false,
    }
}

#[tokio::test]
async fn sh1_ssh_host_service_validates_dedupes_and_never_touches_files() {
    let storage = Storage::in_memory()
        .await
        .unwrap_or_else(|e| panic!("storage: {e}"));
    let svc = storage.ssh_hosts();
    let first = svc
        .add_host(manual_draft("Dev1"))
        .await
        .unwrap_or_else(|e| panic!("valid add failed: {e}"));
    assert_eq!(first.port, 22);
    assert!(!first.added_from_config);
    assert_eq!(svc.list().await.unwrap_or_default().len(), 1);

    let mut bad_hosts = Vec::new();
    for bad in [
        "-oProxyCommand=x",
        "-h",
        "host name",
        "host;id",
        "host$(id)",
        "",
    ] {
        let mut d = manual_draft("ok-name");
        d.hostname = bad.to_string();
        bad_hosts.push(d);
    }
    let mut bad_user = manual_draft("ok-name2");
    bad_user.username = "-u".to_string();
    bad_hosts.push(bad_user);
    let mut bad_key = manual_draft("ok-name3");
    bad_key.identity_file = Some("-oProxyCommand=x".to_string());
    bad_hosts.push(bad_key);
    for d in bad_hosts {
        assert!(svc.add_host(d).await.is_err(), "hostile draft accepted");
    }
    assert!(validate_port_u32(0).is_err() && validate_port_u32(70000).is_err());
    assert_eq!(
        svc.list().await.unwrap_or_default().len(),
        1,
        "invalid adds wrote 0 rows"
    );

    let dup_manual = svc.add_host(manual_draft("dev1")).await;
    assert!(
        dup_manual.is_err(),
        "duplicate alias (case-insensitive) refused"
    );
    assert_eq!(svc.list().await.unwrap_or_default().len(), 1);

    let cand = SshConfigCandidate {
        alias: "cfg1".to_string(),
        hostname: "cfg.example.com".to_string(),
        port: 2222,
        username: "dev".to_string(),
        identity_file: Some("~/.ssh/id_cfg".to_string()),
    };
    let imported = svc
        .import_candidate(&cand)
        .await
        .unwrap_or_else(|e| panic!("import candidate: {e}"));
    assert!(imported.added_from_config);
    assert_eq!(imported.ssh_destination(), "dev@cfg.example.com");
    assert!(
        svc.import_candidate(&cand).await.is_err(),
        "re-import duplicate alias refused"
    );
    assert_eq!(svc.list().await.unwrap_or_default().len(), 2);

    let by_name = svc.find_by_name("DEV1").await.unwrap_or_default();
    assert!(by_name.is_some() && by_name.map(|h| h.id) == Some(first.id.clone()));
    let by_id = svc.get(&first.id).await.unwrap_or_default();
    assert!(by_id.is_some());

    let mirror = PathBuf::from(&std::env::temp_dir())
        .join(format!("tessari-sh1-mirror-{}", std::process::id()));
    std::fs::create_dir_all(&mirror).unwrap_or_else(|e| panic!("mkdir mirror: {e}"));
    let keep = mirror.join("keep.txt");
    std::fs::write(&keep, b"untouched\n").unwrap_or_else(|e| panic!("write keep: {e}"));
    svc.delete_host(&first.id)
        .await
        .unwrap_or_else(|e| panic!("delete: {e}"));
    svc.delete_host("nonexistent-id")
        .await
        .unwrap_or_else(|e| panic!("delete absent ok: {e}"));
    assert!(svc.get(&first.id).await.unwrap_or_default().is_none());
    assert_eq!(svc.list().await.unwrap_or_default().len(), 1);
    assert_eq!(std::fs::read(&keep).unwrap_or_default(), b"untouched\n");
    let _ = std::fs::remove_dir_all(&mirror);
}

#[tokio::test]
async fn sh1_ssh_host_persists_across_real_tessarikv_reopen() {
    let tmp = TempDir::new("reopen");
    let dir = tmp.0.join("db");
    let first_id;
    {
        let storage = Storage::open_tessarikv(&dir)
            .await
            .unwrap_or_else(|e| panic!("open1: {e}"));
        let svc = storage.ssh_hosts();
        let mut d = manual_draft("Manual1");
        d.hostname = "10.1.2.3".to_string();
        d.port = 2222;
        d.identity_file = Some("~/.ssh/id_test".to_string());
        let saved = svc
            .add_host(d)
            .await
            .unwrap_or_else(|e| panic!("add manual: {e}"));
        first_id = saved.id.clone();
        let json_s = serde_json::to_string(&saved).unwrap_or_default();
        assert!(!json_s.contains("password") && !json_s.contains("PRIVATE KEY"));
    }
    {
        let storage = open_disk_retry(&dir).await;
        let svc = storage.ssh_hosts();
        let got = svc
            .get(&first_id)
            .await
            .unwrap_or_default()
            .unwrap_or_else(|| panic!("host missing after reopen"));
        assert_eq!(got.hostname, "10.1.2.3");
        assert_eq!(got.port, 2222);
        assert_eq!(got.username, "ubuntu");
        assert_eq!(got.identity_file.as_deref(), Some("~/.ssh/id_test"));
        assert_eq!(svc.list().await.unwrap_or_default().len(), 1);
    }
}
