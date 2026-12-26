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

/// Shared cancellation flag; the stream's Drop cancels the download and wakes
/// any task blocked awaiting the next network chunk.
#[derive(Debug, Clone)]
pub struct DownloadCancel(std::sync::Arc<CancelInner>);

#[derive(Debug)]
struct CancelInner {
    flag: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
}

impl Default for DownloadCancel {
    fn default() -> Self {
        Self(std::sync::Arc::new(CancelInner {
            flag: std::sync::atomic::AtomicBool::new(false),
            notify: tokio::sync::Notify::new(),
        }))
    }
}

impl DownloadCancel {
    fn cancel(&self) {
        self.0
            .flag
            .store(true, std::sync::atomic::Ordering::Release);
        self.0.notify.notify_waiters();
    }

    fn cancelled(&self) -> bool {
        self.0.flag.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn notified(&self) -> impl std::future::Future<Output = ()> + '_ {
        self.0.notify.notified()
    }
}

/// Download event stream. Dropping it cancels the underlying download; a
/// partial part file is left behind and resumes on the next attempt.
pub struct DownloadStream {
    receiver: futures::channel::mpsc::UnboundedReceiver<Result<DownloadProgress, String>>,
    cancel: DownloadCancel,
}

impl futures::Stream for DownloadStream {
    type Item = Result<DownloadProgress, String>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.receiver).poll_next(cx)
    }
}

impl Drop for DownloadStream {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Searches public HF models.
pub fn models_search_url(author: Option<&str>, query: &str, limit: usize) -> String {
    let mut url = format!("{HF_API}/models?sort=downloads&direction=-1&limit={limit}");
    if let Some(author) = author.map(str::trim).filter(|a| !a.is_empty()) {
        url.push_str(&format!("&author={}", urlencoding(author)));
    }
    let query = query.trim();
    if !query.is_empty() {
        url.push_str(&format!("&search={}", urlencoding(query)));
    }
    url
}

pub async fn search_models_filtered(
    author: Option<&str>,
    query: &str,
    limit: usize,
) -> Result<Vec<HfModel>, String> {
    let url = models_search_url(author, query, limit);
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

pub async fn search_models(query: &str, limit: usize) -> Result<Vec<HfModel>, String> {
    search_models_filtered(None, query, limit).await
}

/// Downloads one file from a repo into `dest_dir`, streaming progress events.
///
/// Resolves `https://huggingface.co/<repo>/resolve/main/<filename>`.
/// Large files are fetched in parallel segments to saturate the link; every
/// segment resumes after an interruption (Range + per-segment part files),
/// so an abort never means starting over.
pub fn download_file(repo: &str, filename: &str, dest_dir: std::path::PathBuf) -> DownloadStream {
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
    let cancel = DownloadCancel::default();
    tokio::spawn(download_inner(url, dest, sender, cancel.clone()));
    DownloadStream { receiver, cancel }
}

/// Creates the destination directory (and any missing parents) before the
/// first write — a fresh models dir must not fail with "no such file".
async fn ensure_parent_dir(dest: &std::path::Path) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| format!("no parent directory for {}", dest.display()))?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|error| format!("create {}: {error}", parent.display()))
}

#[path = "hf_transfer.rs"]
mod hf_transfer;

/// Internal sentinel: the user cancelled; the stream ends without an error
/// event and without a `Finished` event.
const CANCELLED: &str = "download cancelled";

async fn download_inner(
    url: String,
    dest: std::path::PathBuf,
    sender: futures::channel::mpsc::UnboundedSender<Result<DownloadProgress, String>>,
    cancel: DownloadCancel,
) {
    match run_download(&url, &dest, &sender, &cancel).await {
        // Quiet end: the receiver is gone (cancel), no error event is sent.
        Err(error) if error == CANCELLED => {}
        Err(error) => {
            let _ = sender.unbounded_send(Err(error));
        }
        Ok(()) => {}
    }
}

async fn run_download(
    url: &str,
    dest: &std::path::Path,
    sender: &futures::channel::mpsc::UnboundedSender<Result<DownloadProgress, String>>,
    cancel: &DownloadCancel,
) -> Result<(), String> {
    hf_transfer::run_download_transfer(url, dest, sender, cancel).await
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
    fn models_search_url_filters_author_and_handles_blank_query() {
        let all = models_search_url(None, "", 25);
        assert!(
            all.starts_with("https://huggingface.co/api/models?"),
            "{all}"
        );
        assert!(
            !all.contains("author="),
            "All tab must not filter author: {all}"
        );
        assert!(
            !all.contains("search="),
            "blank query omits search param: {all}"
        );
        assert!(all.contains("limit=25"), "{all}");

        let tessari = models_search_url(Some("tessari-ai"), "", 25);
        assert!(tessari.contains("author=tessari-ai"), "{tessari}");
        assert!(!tessari.contains("search="), "{tessari}");

        let q = models_search_url(Some("tessari-ai"), "my model", 10);
        assert!(q.contains("author=tessari-ai"), "{q}");
        assert!(q.contains("search=my%20model"), "{q}");
        assert!(q.contains("limit=10"), "{q}");
    }

    #[test]
    fn urlencodes_query() {
        assert_eq!(urlencoding("qwen 2.5"), "qwen%202.5");
        assert_eq!(urlencoding("a/b"), "a%2Fb");
    }

    #[tokio::test]
    async fn creates_missing_parent_dirs() {
        let root = std::env::temp_dir().join(format!("hf-test-{}", std::process::id()));
        let dest = root.join("nested/deeper/model.gguf");
        ensure_parent_dir(&dest).await.unwrap();
        assert!(root.join("nested/deeper").is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn cancel_flag_flips() {
        let cancel = DownloadCancel::default();
        assert!(!cancel.cancelled());
        cancel.cancel();
        assert!(cancel.cancelled());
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

#[cfg(test)]
#[path = "hf_transfer_tests.rs"]
mod hf_transfer_tests;
