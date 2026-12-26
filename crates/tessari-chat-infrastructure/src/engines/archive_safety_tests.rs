//! Regression tests for engine archive symlink safety and download bounds.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::install::{download_file, extract_build_bin_tar};

fn temp_root(tag: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("g15-arch-{tag}-{}-{nonce}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp root");
    dir
}

fn write_tar_entries(path: &Path, entries: &[(&str, Option<&str>, &[u8])]) {
    let file = std::fs::File::create(path).expect("create tar file");
    let enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(enc);
    for (name, link, data) in entries {
        let mut header = tar::Header::new_gnu();
        {
            let raw = header.as_mut_bytes();
            raw.fill(0);
            let nb = name.as_bytes();
            assert!(nb.len() <= 100);
            raw[..nb.len()].copy_from_slice(nb);
            if let Some(target) = link {
                let tb = target.as_bytes();
                assert!(tb.len() <= 100);
                raw[157..157 + tb.len()].copy_from_slice(tb);
            }
        }
        let body: &[u8] = if link.is_some() { &[] } else { data };
        header.set_size(u64::try_from(body.len()).expect("test body len fits u64"));
        header.set_mode(0o644);
        header.set_entry_type(if link.is_some() {
            tar::EntryType::Symlink
        } else {
            tar::EntryType::Regular
        });
        header.set_cksum();
        builder.append(&header, body).expect("append entry");
    }
    let mut enc = builder.into_inner().expect("into gzip writer");
    std::io::Write::flush(&mut enc).expect("flush gzip");
}

#[cfg(unix)]
#[test]
fn tar_symlink_target_escape_refused_and_victim_untouched() {
    let root = temp_root("tar-sym-escape");
    let victim = root.join("victim.txt");
    std::fs::write(&victim, b"ORIGINAL").expect("write victim");
    let bin_dir = root.join("install/bin");
    std::fs::create_dir_all(&bin_dir).expect("create bin dir");
    let archive = root.join("evil.tar.gz");
    // Entry 1 creates bin_dir/libevil.dylib -> ../../victim.txt; entry 2 writes libevil.dylib.
    write_tar_entries(
        &archive,
        &[
            ("bin/libevil.dylib", Some("../../victim.txt"), b""),
            ("libevil.dylib", None, b"PWNED"),
        ],
    );

    let res = extract_build_bin_tar(&archive, &bin_dir);
    assert!(
        res.is_err(),
        "F-003 regression: symlink target escaping bin dir must be refused, got {res:?}"
    );
    assert_eq!(
        std::fs::read(&victim).expect("read victim after"),
        b"ORIGINAL",
        "F-003 regression: external victim must not be overwritten through archive symlink"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn regular_file_entry_never_follows_preexisting_symlink_at_dest() {
    let root = temp_root("tar-pre-sym");
    let victim = root.join("preexisting_target.txt");
    std::fs::write(&victim, b"KEEP").expect("write victim");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create bin dir");
    std::os::unix::fs::symlink(&victim, bin_dir.join("liblink.dylib"))
        .expect("pre-existing symlink");
    let archive = root.join("plain.tar.gz");
    write_tar_entries(&archive, &[("bin/liblink.dylib", None, b"REPLACED")]);

    let res = extract_build_bin_tar(&archive, &bin_dir);
    assert!(
        res.is_ok(),
        "plain file entry should succeed via unlink-before-create: {res:?}"
    );
    assert_eq!(
        std::fs::read(&victim).expect("read victim"),
        b"KEEP",
        "F-003 regression: regular entry write must not follow pre-existing symlink"
    );
    let dest = bin_dir.join("liblink.dylib");
    let lm = std::fs::symlink_metadata(&dest).expect("lstat dest");
    assert!(
        lm.file_type().is_file() && !lm.file_type().is_symlink(),
        "dest replaced by regular file"
    );
    assert_eq!(std::fs::read(&dest).expect("read dest"), b"REPLACED");
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn relative_same_dir_symlink_chain_preserved() {
    let root = temp_root("tar-sym-ok");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create bin dir");
    let archive = root.join("ok.tar.gz");
    write_tar_entries(
        &archive,
        &[
            ("libcommon.dylib", Some("libcommon.1.dylib"), b""),
            ("libcommon.1.dylib", None, b"LIBDATA"),
        ],
    );

    let written =
        extract_build_bin_tar(&archive, &bin_dir).expect("safe relative symlink extracts");
    assert_eq!(
        written.len(),
        1,
        "only regular file counted in written list"
    );
    assert_eq!(
        std::fs::read_link(bin_dir.join("libcommon.dylib")).expect("read link"),
        PathBuf::from("libcommon.1.dylib")
    );
    assert_eq!(
        std::fs::read(bin_dir.join("libcommon.dylib")).expect("follow chain"),
        b"LIBDATA"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn download_file_caps_http_error_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let server = tokio::spawn(async move {
        if let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
        {
            let mut buf = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match sock.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            let body = vec![b'E'; 65536];
            let head = format!("HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = sock.write_all(head.as_bytes()).await;
            let _ = sock.write_all(&body).await;
            let _ = sock.shutdown().await;
        }
    });

    let root = temp_root("err-body");
    let dest = root.join("dl.bin");
    let url = format!("http://{addr}/engine.tar.gz");
    let res = tokio::time::timeout(Duration::from_secs(5), download_file(&url, &dest))
        .await
        .expect("download returns before outer timeout");
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
    let _ = std::fs::remove_dir_all(&root);

    match res {
        Err(crate::Error::Http(msg)) => {
            assert!(
                msg.contains("500"),
                "error message names HTTP status: {msg}"
            );
            assert!(
                msg.len() < 20000,
                "F-010 regression: error body must be capped well under 64 KiB, got len {}",
                msg.len()
            );
        }
        other => panic!("expected Error::Http on 500 response, got {other:?}"),
    }
}

#[tokio::test]
async fn download_file_times_out_on_stalled_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let server = tokio::spawn(async move {
        if let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
        {
            let mut buf = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match sock.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            let _ = sock
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort",
                )
                .await;
            tokio::time::timeout(Duration::from_secs(5), futures::future::pending::<()>())
                .await
                .ok();
        }
    });

    let root = temp_root("dl-stall");
    let dest = root.join("dl.bin");
    let url = format!("http://{addr}/engine.tar.gz");
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        super::install::download_file_with_timeouts(&url, &dest, Duration::from_millis(150)),
    )
    .await;
    server.abort();
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
    let _ = std::fs::remove_dir_all(&root);

    let inner = res.expect("stalled download returns before outer 5s timeout");
    match inner {
        Err(crate::Error::Http(msg)) => {
            assert!(
                msg.contains("stalled") || msg.contains("idle timeout"),
                "timeout error names cause: {msg}"
            );
        }
        other => panic!("expected idle timeout Http error, got {other:?}"),
    }
}

#[test]
fn contained_relative_and_single_segment_rules_hold() {
    use super::install::{contained_relative, safe_single_segment};
    use std::path::Path;
    assert_eq!(
        contained_relative(Path::new("./a/b.txt")),
        Some(Path::new("a/b.txt").to_path_buf())
    );
    assert_eq!(
        contained_relative(Path::new("./")),
        Some(Path::new("").to_path_buf())
    );
    assert!(contained_relative(Path::new("../a")).is_none());
    assert!(contained_relative(Path::new("a/../../b")).is_none());
    assert!(contained_relative(Path::new("/abs/path")).is_none());
    assert!(safe_single_segment("b12345"));
    assert!(!safe_single_segment(".."));
    assert!(!safe_single_segment("a/b"));
    assert!(!safe_single_segment(""));
    assert!(!safe_single_segment(".hidden"));
}

#[tokio::test]
async fn manifest_install_refuses_traversal_tag_and_asset_name_before_network() {
    use super::manifest::{install_manifest_engine, ManifestRelease};
    let root = temp_root("man-seg");
    let base = ManifestRelease {
        tag: "../../escape-tag".to_string(),
        asset_url: "http://127.0.0.1:1/never.bin".to_string(),
        asset_name: "engine.bin".to_string(),
        sha256: None,
        executable: "server".to_string(),
        whole_archive: false,
        strict_checksum: false,
    };
    let res = install_manifest_engine("engine", &base, &root).await;
    let err = res.expect_err("traversal tag refused");
    assert!(
        err.to_string().contains("unsafe release tag"),
        "specific segment guard fired: {err}"
    );

    let mut r2 = base.clone();
    r2.tag = "good-tag".to_string();
    r2.asset_name = "../escape.bin".to_string();
    let res2 = install_manifest_engine("engine", &r2, &root).await;
    let err2 = res2.expect_err("traversal asset_name refused");
    assert!(
        err2.to_string().contains("unsafe release tag"),
        "specific asset guard fired: {err2}"
    );
    assert!(!root.join("escape-tag").exists());
    let _ = std::fs::remove_dir_all(&root);
}
