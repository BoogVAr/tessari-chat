//! HuggingFace model search and download (public endpoints, no auth for public models).

use futures::{Stream, StreamExt};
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
}

/// Downloads progress event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadProgress {
    /// Downloaded bytes so far (total unknown for chunked responses).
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
pub fn download_file(
    repo: &str,
    filename: &str,
    dest_dir: std::path::PathBuf,
) -> impl futures::Stream<Item = Result<DownloadProgress, String>> + 'static {
    let url = format!("{}/{}/resolve/main/{}", HF_RESOLVE, repo, filename);
    let file_name = std::path::Path::new(filename)
        .file_name()
        .map(|name| name.to_owned())
        .unwrap_or_else(|| "model.bin".into());
    let dest = dest_dir.join(file_name);

    enum State {
        Start,
        Streaming(
            std::pin::Pin<
                Box<dyn futures::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send>,
            >,
            std::fs::File,
            u64,
        ),
        Failed,
    }

    futures::stream::unfold((State::Start, url), move |(state, url)| {
        let dest = dest.clone();
        async move {
            match state {
                State::Start => {
                    let result = async {
                        let response = reqwest::Client::new()
                            .get(&url)
                            .send()
                            .await
                            .and_then(|response| response.error_for_status())
                            .map_err(|error| error.to_string())?;
                        let file =
                            std::fs::File::create(&dest).map_err(|error| error.to_string())?;
                        Ok((response.bytes_stream(), file))
                    }
                    .await;
                    match result {
                        Ok((stream, file)) => Some((
                            Ok(DownloadProgress::Bytes(0)),
                            (State::Streaming(Box::pin(stream), file, 0), url),
                        )),
                        Err(error) => Some((Err(error), (State::Failed, url))),
                    }
                }
                State::Streaming(mut stream, mut file, mut received) => {
                    use std::io::Write;
                    match stream.next().await {
                        Some(Ok(chunk)) => match file.write_all(&chunk) {
                            Ok(()) => {
                                received = received.saturating_add(chunk.len() as u64);
                                Some((
                                    Ok(DownloadProgress::Bytes(received)),
                                    (State::Streaming(stream, file, received), String::new()),
                                ))
                            }
                            Err(error) => {
                                Some((Err(error.to_string()), (State::Failed, String::new())))
                            }
                        },
                        Some(Err(error)) => {
                            Some((Err(error.to_string()), (State::Failed, String::new())))
                        }
                        None => Some((
                            Ok(DownloadProgress::Finished(dest)),
                            (State::Failed, String::new()),
                        )),
                    }
                }
                State::Failed => None,
            }
        }
    })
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
