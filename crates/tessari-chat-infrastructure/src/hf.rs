//! HuggingFace model search and download (public endpoints, no auth for public models).

use serde::Deserialize;

const HF_API: &str = "https://huggingface.co/api";
const HF_RESOLVE: &str = "https://huggingface.co";

/// One model entry from the HF search API.
#[derive(Debug, Clone, Deserialize)]
pub struct HfModel {
    /// Repo id, e.g. `mlx-community/Qwen2.5-7B-Instruct-4bit`.
    pub id: String,
    /// Download count when reported.
    #[serde(default)]
    pub downloads: u64,
    /// Likes when reported.
    #[serde(default)]
    pub likes: u64,
    /// Last-modified timestamp (ISO) when reported.
    #[serde(default)]
    pub last_modified: Option<String>,
}

/// One GGUF file inside a model repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HfFile {
    /// File name relative to the repo root.
    pub name: String,
    /// Size in bytes when reported.
    pub size_bytes: u64,
}

#[derive(Debug, Deserialize)]
struct RepoInfo {
    #[serde(default)]
    siblings: Vec<RepoSibling>,
}

#[derive(Debug, Deserialize)]
struct RepoSibling {
    #[serde(rename = "rfilename")]
    name: String,
    /// Present only with ?blobs=true.
    #[serde(default)]
    size: Option<u64>,
}

/// Lists the downloadable weight files of a repo: GGUF quant variants and
/// MLX safetensors shards.
pub async fn list_model_files(repo: &str) -> Result<Vec<HfFile>, String> {
    // The repo id is a PATH here (`org/name`), so only illegal path bytes are
    // escaped — encoding the slash (org%2Fname) makes the API answer 400.
    let safe_repo: String = repo
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '~'))
        .collect();
    let url = format!("{}/models/{safe_repo}?blobs=true", HF_API);
    let info = reqwest::Client::new()
        .get(&url)
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.to_string())?
        .json::<RepoInfo>()
        .await
        .map_err(|error| error.to_string())?;
    Ok(info
        .siblings
        .into_iter()
        .filter(|sibling| sibling.name.ends_with(".gguf") || sibling.name.ends_with(".safetensors"))
        .map(|sibling| HfFile {
            name: sibling.name,
            size_bytes: sibling.size.unwrap_or(0),
        })
        .collect())
}

/// Downloads progress event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadProgress {
    /// Total bytes expected (from the Content-Length header), if known.
    Total(u64),
    /// Downloaded bytes so far.
    Bytes(u64),
    /// The file landed at this path.
    Finished(std::path::PathBuf),
}

/// Searches public HF models.
pub async fn search_models(query: &str, limit: usize) -> Result<Vec<HfModel>, String> {
    let url = format!(
        "{}/models?search={}&sort=downloads&direction=-1&limit={}",
        HF_API,
        urlencoding(query),
        limit
    );
    let response = reqwest::Client::new()
        .get(&url)
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.to_string())?;
    response
        .json::<Vec<HfModel>>()
        .await
        .map_err(|error| error.to_string())
}

/// Downloads one file from a repo into `dest_dir`, streaming progress events.
///
/// Resolves `https://huggingface.co/<repo>/resolve/main/<filename>`.
/// Large files are fetched in parallel segments to saturate the link; every
/// segment resumes after an interruption (Range + per-segment part files),
/// so an abort never means starting over.
pub fn download_file(
    repo: &str,
    filename: &str,
    dest_dir: std::path::PathBuf,
) -> futures::stream::BoxStream<'static, Result<DownloadProgress, String>> {
    let url = format!(
        "{}/{}/resolve/main/{}",
        HF_RESOLVE,
        repo,
        urlencoding(filename)
    );
    let file_name = std::path::Path::new(filename)
        .file_name()
        .map(|name| name.to_owned())
        .unwrap_or_else(|| "model.bin".into());
    let dest = dest_dir.join(file_name);
    let (sender, receiver) = futures::channel::mpsc::unbounded();
    tokio::spawn(download_inner(url, dest, sender));
    Box::pin(receiver)
}

/// Minimum file size that gets the segmented path.
const SEGMENT_THRESHOLD: u64 = 64 * 1024 * 1024;
/// Segment count target for large files.
const SEGMENTS: u64 = 6;
/// Attempts per segment before the download fails (resume makes retries cheap).
const SEGMENT_ATTEMPTS: u32 = 8;

async fn download_inner(
    url: String,
    dest: std::path::PathBuf,
    sender: futures::channel::mpsc::UnboundedSender<Result<DownloadProgress, String>>,
) {
    let result = run_download(&url, &dest, &sender).await;
    if let Err(error) = result {
        let _ = sender.unbounded_send(Err(error));
    }
}

async fn run_download(
    url: &str,
    dest: &std::path::Path,
    sender: &futures::channel::mpsc::UnboundedSender<Result<DownloadProgress, String>>,
) -> Result<(), String> {
    let total = probe_total(url).await?;
    let _ = sender.unbounded_send(Ok(DownloadProgress::Total(total)));

    if total >= SEGMENT_THRESHOLD {
        download_segmented(url, dest, total, sender).await
    } else {
        let received = download_segment(url, dest, 0, None).await?;
        let _ = sender.unbounded_send(Ok(DownloadProgress::Bytes(received)));
        let _ = sender.unbounded_send(Ok(DownloadProgress::Finished(dest.to_path_buf())));
        Ok(())
    }
}

/// Asks the server for the full size with a `bytes=0-0` probe.
async fn probe_total(url: &str) -> Result<u64, String> {
    let response = reqwest::Client::new()
        .get(url)
        .header("Range", "bytes=0-0")
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.to_string())?;
    let status = response.status();
    let range = response
        .headers()
        .get("content-range")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit('/').next().map(str::to_string));
    match (status == reqwest::StatusCode::PARTIAL_CONTENT, range) {
        (true, Some(size)) => size.parse::<u64>().map_err(|error| error.to_string()),
        // Range unsupported: fall back to whatever the body reports.
        _ => Ok(response.content_length().unwrap_or(0)),
    }
}

/// Downloads one range (or the whole file when `end` is None) into `part_path`,
/// resuming from whatever bytes are already there. Returns bytes written total.
async fn download_segment(
    url: &str,
    part_path: &std::path::Path,
    start: u64,
    end: Option<u64>,
) -> Result<u64, String> {
    let mut attempts = 0_u32;
    loop {
        let resume_from = std::fs::metadata(part_path)
            .map(|meta| meta.len())
            .unwrap_or(0);
        let range_start = start.saturating_add(resume_from);
        if let Some(end) = end {
            if range_start > end {
                return Ok(end.saturating_sub(start).saturating_add(1));
            }
        }
        let mut request = reqwest::Client::new().get(url);
        request = match end {
            Some(end) => request.header("Range", format!("bytes={range_start}-{end}")),
            None => request.header("Range", format!("bytes={range_start}-")),
        };
        let outcome = async {
            let response = request
                .send()
                .await
                .and_then(|response| response.error_for_status())
                .map_err(|error| error.to_string())?;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(part_path)
                .map_err(|error| error.to_string())?;
            use futures::StreamExt;
            use std::io::Write;
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|error| error.to_string())?;
                file.write_all(&chunk).map_err(|error| error.to_string())?;
            }
            file.sync_data().ok();
            Ok(())
        }
        .await;
        match outcome {
            Ok(()) => {
                return std::fs::metadata(part_path)
                    .map(|meta| meta.len())
                    .map_err(|error| error.to_string());
            }
            Err(error) => {
                attempts = attempts.saturating_add(1);
                if attempts >= SEGMENT_ATTEMPTS {
                    return Err(error);
                }
                // Retry: the next attempt resumes after the bytes on disk.
            }
        }
    }
}

/// Parallel segmented download with a progress ticker; stitches parts at the end.
async fn download_segmented(
    url: &str,
    dest: &std::path::Path,
    total: u64,
    sender: &futures::channel::mpsc::UnboundedSender<Result<DownloadProgress, String>>,
) -> Result<(), String> {
    let segment_size = total.div_ceil(SEGMENTS).max(1);
    let mut tasks = Vec::new();
    let mut part_paths = Vec::new();
    for index in 0..SEGMENTS {
        let start = segment_size
            .saturating_mul(index)
            .min(total.saturating_sub(1));
        if start >= total {
            break;
        }
        let end = segment_size
            .saturating_mul(index.saturating_add(1))
            .saturating_sub(1)
            .min(total.saturating_sub(1));
        let part_path = dest.with_extension(format!("part{index}"));
        part_paths.push(part_path.clone());
        let url = url.to_string();
        tasks.push(tokio::spawn(async move {
            download_segment(&url, &part_path, start, Some(end)).await
        }));
    }

    // Progress ticker: every 500 ms report the aggregate bytes on disk.
    let progress_paths = part_paths.clone();
    let progress_sender = sender.clone();
    let progress = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_millis(500));
        loop {
            ticker.tick().await;
            let bytes = progress_paths
                .iter()
                .filter_map(|path| std::fs::metadata(path).ok())
                .map(|meta| meta.len())
                .sum::<u64>();
            if progress_sender
                .unbounded_send(Ok(DownloadProgress::Bytes(bytes)))
                .is_err()
            {
                break;
            }
        }
    });

    for result in futures::future::join_all(tasks).await {
        result
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
    }
    progress.abort();

    // Stitch the parts into the final file.
    {
        let mut out = std::fs::File::create(dest).map_err(|error| error.to_string())?;
        for part_path in &part_paths {
            let mut part = std::fs::File::open(part_path).map_err(|error| error.to_string())?;
            std::io::copy(&mut part, &mut out).map_err(|error| error.to_string())?;
        }
        out.sync_data().ok();
    }
    for part_path in &part_paths {
        let _ = std::fs::remove_file(part_path);
    }
    let _ = sender.unbounded_send(Ok(DownloadProgress::Bytes(total)));
    let _ = sender.unbounded_send(Ok(DownloadProgress::Finished(dest.to_path_buf())));
    Ok(())
}

fn urlencoding(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencodes_query() {
        assert_eq!(urlencoding("qwen 2.5"), "qwen%202.5");
        assert_eq!(urlencoding("a/b"), "a%2Fb");
    }

    #[test]
    fn filename_sanitized_to_basename() {
        let dest = std::path::Path::new("sub/dir/model.gguf")
            .file_name()
            .map(|name| name.to_owned())
            .unwrap();
        assert_eq!(dest, "model.gguf");
    }
}
