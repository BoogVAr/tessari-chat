//! Loopback regression tests for HF download integrity and cancellation.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{run_download, DownloadCancel, DownloadProgress};

fn temp_dest(tag: &str) -> std::path::PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("g15-hf-{tag}-{}-{nonce}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir.join("model.gguf")
}

async fn read_request_head(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match sock.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[tokio::test]
async fn non_segmented_download_replaces_stale_dest_exactly() {
    let body = b"0123456789";
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        while let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
        {
            let head = read_request_head(&mut sock).await;
            if head.contains("bytes=0-0") {
                let resp = b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/10\r\nContent-Length: 1\r\nConnection: close\r\n\r\n0";
                let _ = sock.write_all(resp).await;
            } else if head.contains("Range:") {
                let mut resp = b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-9/10\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
                resp.extend_from_slice(body);
                let _ = sock.write_all(&resp).await;
            } else {
                let mut resp =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
                resp.extend_from_slice(body);
                let _ = sock.write_all(&resp).await;
            }
        }
    });

    let dest = temp_dest("stale");
    std::fs::write(&dest, b"STALE").expect("pre-existing stale dest");
    let url = format!("http://{addr}/repo/resolve/main/model.gguf");
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let cancel = DownloadCancel::default();

    let res = tokio::time::timeout(
        Duration::from_secs(5),
        run_download(&url, &dest, &tx, &cancel),
    )
    .await;
    server.abort();
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
    drop(tx);

    let mut events = Vec::new();
    while let Some(ev) = futures::StreamExt::next(&mut rx).await {
        events.push(ev);
    }
    assert!(
        res.is_ok(),
        "run_download completed before timeout: {res:?}"
    );
    res.expect("inner run_download result")
        .expect("transfer succeeds on loopback");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Ok(DownloadProgress::Finished(_)))),
        "expected Finished event on success, got {events:?}"
    );
    assert_eq!(
        std::fs::read(&dest).expect("read dest"),
        body.to_vec(),
        "F-008 regression: stale dest bytes must never be prepended to new download"
    );
    let _ = std::fs::remove_dir_all(dest.parent().expect("parent"));
}

#[tokio::test]
async fn cancel_interrupts_stalled_stream_without_waiting_for_chunk() {
    use tokio::sync::oneshot;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let (partial_tx, partial_rx) = oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        // Probe request -> 206 headers.
        if let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
        {
            let _ = read_request_head(&mut sock).await;
            let resp = b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/100\r\nContent-Length: 1\r\nConnection: close\r\n\r\n0";
            let _ = sock.write_all(resp).await;
            let _ = sock.shutdown().await;
        }
        // Data request -> send 5 bytes of 100 then stall with socket held open.
        if let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
        {
            let _ = read_request_head(&mut sock).await;
            let head = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhello";
            let _ = sock.write_all(head).await;
            let _ = partial_tx.send(());
            tokio::time::timeout(Duration::from_secs(15), futures::future::pending::<()>())
                .await
                .ok();
        }
    });

    let dest = temp_dest("stall");
    let url = format!("http://{addr}/repo/resolve/main/model.gguf");
    let cancel = DownloadCancel::default();
    let cancel_task = cancel.clone();
    let (tx, _rx) = futures::channel::mpsc::unbounded();
    let dest_task = dest.clone();
    let task = tokio::spawn(async move { run_download(&url, &dest_task, &tx, &cancel_task).await });

    tokio::time::timeout(Duration::from_secs(5), partial_rx)
        .await
        .expect("server sent partial chunk within outer bound")
        .expect("partial oneshot delivered");
    cancel.cancel();

    let joined = tokio::time::timeout(Duration::from_millis(800), task).await;
    server.abort();
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;

    assert!(
        joined.is_ok(),
        "F-008 regression: cancelled stalled download must finish promptly (not hang on stream.next())"
    );
    let res = joined
        .expect("join before timeout")
        .expect("task did not panic");
    assert_eq!(
        res,
        Err("download cancelled".to_string()),
        "cancelled error returned quietly"
    );
    assert!(
        !std::path::Path::new(&dest).exists(),
        "partial stalled download must not be published as dest"
    );
    if let Some(parent) = dest.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[tokio::test]
async fn ranged_segment_rejects_200_and_leaves_existing_part_unchanged() {
    use super::hf_transfer::download_segment;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        for _ in 0..12 {
            let Ok(Ok((mut sock, _))) =
                tokio::time::timeout(Duration::from_secs(2), listener.accept()).await
            else {
                break;
            };
            let _ = read_request_head(&mut sock).await;
            let mut resp =
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
            resp.extend_from_slice(b"0123456789");
            let _ = sock.write_all(&resp).await;
            let _ = sock.shutdown().await;
        }
    });
    let dest = temp_dest("seg200");
    let part = dest.with_extension("part0");
    std::fs::write(&part, b"OLD").expect("existing partial part");
    let client = reqwest::Client::builder().build().expect("client");
    let url = format!("http://{addr}/range");
    let res = tokio::time::timeout(
        Duration::from_secs(8),
        download_segment(&client, &url, &part, 0, 9, &DownloadCancel::default()),
    )
    .await;
    server.abort();
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;

    let inner = res.expect("segment attempts complete before outer timeout");
    assert!(
        inner
            .as_ref()
            .err()
            .map(|e| e.contains("expected HTTP 206"))
            .unwrap_or(false),
        "expected strict HTTP 206 refusal, got {inner:?}"
    );
    assert_eq!(
        std::fs::read(&part).expect("part unchanged"),
        b"OLD",
        "200 body never appended to part"
    );
    let _ = std::fs::remove_dir_all(dest.parent().expect("parent"));
}

#[tokio::test]
async fn oversized_part_is_reset_before_resume_and_length_checked() {
    use super::hf_transfer::download_segment;
    let payload = b"0123456789";
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        for _ in 0..4 {
            let Ok(Ok((mut sock, _))) =
                tokio::time::timeout(Duration::from_secs(2), listener.accept()).await
            else {
                break;
            };
            let _ = read_request_head(&mut sock).await;
            let mut resp = b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-9/10\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
            resp.extend_from_slice(payload);
            let _ = sock.write_all(&resp).await;
            let _ = sock.shutdown().await;
        }
    });
    let dest = temp_dest("oversize");
    let part = dest.with_extension("part0");
    std::fs::write(&part, b"OVERSIZED-STALE-CONTENT").expect("oversized stale part");
    let client = reqwest::Client::builder().build().expect("client");
    let url = format!("http://{addr}/range");
    let res = download_segment(&client, &url, &part, 0, 9, &DownloadCancel::default()).await;
    server.abort();
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;

    assert_eq!(res.expect("oversized reset segment succeeds"), 10);
    assert_eq!(std::fs::read(&part).expect("part bytes"), payload.to_vec());
    let _ = std::fs::remove_dir_all(dest.parent().expect("parent"));
}

#[test]
fn stitch_parts_checked_rejects_mismatch_and_accepts_exact_total() {
    use super::hf_transfer::stitch_parts_checked;
    let root = temp_dest("stitch");
    let parent = root.parent().expect("parent").to_path_buf();
    std::fs::create_dir_all(&parent).expect("parent dir");
    let dest = parent.join("model.gguf");
    std::fs::write(&dest, b"ORIGINAL-DEST").expect("existing dest");
    let p0 = parent.join("model.part0");
    let p1 = parent.join("model.part1");
    std::fs::write(&p0, b"abc").expect("part0");
    std::fs::write(&p1, b"defgh").expect("part1");
    let parts = vec![p0.clone(), p1.clone()];

    let bad = stitch_parts_checked(&parts, &dest, 10);
    assert!(
        bad.as_ref()
            .err()
            .map(|e| e.contains("stitched size mismatch"))
            .unwrap_or(false),
        "mismatch named: {bad:?}"
    );
    assert_eq!(std::fs::read(&dest).expect("dest kept"), b"ORIGINAL-DEST");
    assert!(
        p0.exists() && p1.exists(),
        "parts kept for resume on mismatch"
    );

    let ok = stitch_parts_checked(&parts, &dest, 8).expect("exact stitch succeeds");
    assert_eq!(ok, 8);
    assert_eq!(std::fs::read(&dest).expect("dest assembled"), b"abcdefgh");
    assert!(
        !p0.exists() && !p1.exists(),
        "parts removed only after verified commit"
    );
    let _ = std::fs::remove_dir_all(&parent);
}
