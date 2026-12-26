//! Engines slice of `RootView` (pure code motion from `views/root.rs`).

use super::*;

/// Engine that will run a downloaded file (by extension).
pub(crate) fn engine_for_file(file: &str) -> String {
    if file.ends_with(".gguf") {
        "llama.cpp".to_string()
    } else if file.ends_with(".safetensors") {
        "MLX".to_string()
    } else {
        "unknown".to_string()
    }
}
impl RootView {
    /// Starts downloading one catalog file into the app's models directory.
    pub(crate) fn download_catalog_file(
        &mut self,
        repo: String,
        file: String,
        cx: &mut Context<Self>,
    ) {
        let file_name = std::path::Path::new(&file)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| file.clone());
        let key = format!("{repo}/{file}");
        let engine = engine_for_file(&file);
        self.dispatch(
            Message::DownloadStarted {
                key: key.clone(),
                file_name,
                engine,
            },
            cx,
        );
        let is_tessari_ai = self.state.catalog_tab == crate::model_tabs::ModelTab::TessariAi;
        let store = self.store.clone();
        let task_key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut stream = if is_tessari_ai {
                store.download_tessari_ai_model(&repo, file)
            } else {
                store.download_model(&repo, file)
            };
            use futures::StreamExt;
            while let Some(event) = stream.next().await {
                let message = match event {
                    Ok(DownloadEvent::Total { total }) => Message::DownloadTotal {
                        key: task_key.clone(),
                        total,
                    },
                    Ok(DownloadEvent::Progress { downloaded }) => Message::DownloadProgress {
                        key: task_key.clone(),
                        downloaded,
                    },
                    Ok(DownloadEvent::Finished) => Message::DownloadFinished {
                        key: task_key.clone(),
                    },
                    Err(error) => Message::Error(error),
                };
                let done = matches!(
                    message,
                    Message::DownloadFinished { .. } | Message::Error(_)
                );
                let _ = this.update(&mut *cx, |this, cx| this.dispatch(message, cx));
                if done {
                    break;
                }
            }
            // The new file must show up in the Downloaded list.
            let _ = this.update(&mut *cx, |this, cx| this.reload_models(cx));
            // The task finished on its own; drop the handle from the map.
            let _ = this.update(&mut *cx, |this, _cx| {
                this.download_tasks.remove(&task_key);
            });
        });
        self.download_tasks.insert(key, task);
    }

    /// Cancels a running download: dropping the forwarding task drops the
    /// store stream, which aborts the download; the row leaves the list.
    pub(crate) fn cancel_download(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(task) = self.download_tasks.remove(key) {
            drop(task);
        }
        self.dispatch(
            Message::DownloadCancelled {
                key: key.to_string(),
            },
            cx,
        );
    }
}
