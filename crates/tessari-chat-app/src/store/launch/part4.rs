//! Store launch units (pure code-motion split from store.rs).

use super::*;

impl StorageStore {
    pub(crate) async fn context_window_impl(&self) -> Option<u64> {
        let active = self.active.read().await;
        active
            .engine
            .as_ref()
            .and_then(|engine| engine.context_window())
    }

    pub(crate) async fn discover_models_impl(
        &self,
    ) -> std::result::Result<Vec<ModelListItem>, String> {
        // Settings of models that no longer exist on disk are dropped here
        // (periodic prune, cheap: one list plus per-row existence checks).
        let _ = self.services.model_settings.prune_missing().await;
        // Weights that belong to a Strata run config. The disk scan would
        // list them as standalone GGUF models next to the `strata://`
        // entries (the same model twice, under two names) — the run config
        // IS the model, like in the Strata app, so the raw files are hidden.
        let managed = tessari_chat_infrastructure::engines::strata_models::managed_model_dirs();
        let loaded_settings = self.load_app_settings().await;
        let scan_root = self.effective_models_root(&loaded_settings.models_dir);
        let scan_discovery = self.discovery.with_models_root_path(scan_root);
        let mut items: Vec<ModelListItem> = scan_discovery
            .scan()
            .into_iter()
            .filter(|model| {
                // Sidecars of a Strata model set (drafter, mmproj, PLE,
                // MTP/vision packs, `.done` markers) are not models.
                !tessari_chat_infrastructure::engines::strata_models::is_strata_sidecar(
                    model
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default(),
                ) && !managed.iter().any(|dir| model.path.starts_with(dir))
            })
            .map(|model| ModelListItem {
                name: model.name,
                path: model.path.to_string_lossy().into_owned(),
                size_bytes: model.size_bytes,
                source: model.source.as_str(),
                publisher: model.publisher,
                engine: match route_load(&model.path) {
                    Ok(LoadRoute::LlamaCpp) => "llama.cpp",
                    Ok(LoadRoute::Mlx) => "MLX",
                    Ok(LoadRoute::Strata) => "Strata",
                    Err(_) => "unknown",
                },
            })
            .collect();
        // Installed Strata models: `strata models list` names ONE entry per
        // model (the run config) — the same view the Strata app shows,
        // launched with all its sidecars and tuning via `strata launch`.
        // The subprocess needs the tokio reactor; `discover_models` runs on
        // the GPUI executor, so the call is bridged onto the shared runtime
        // (an unbridged `tokio::process` here panicked with "no reactor
        // running" and aborted the app at startup).
        if let Some(binary) = tessari_chat_infrastructure::engines::resolve_strata() {
            let disk_map = bridge(async {
                Ok::<_, String>(
                    tessari_chat_infrastructure::engines::strata_python::fetch_strata_installed_disk_bytes()
                        .await,
                )
            })
            .await
            .unwrap_or_default();
            let listing = bridge(async move {
                let output = tokio::process::Command::new(&binary)
                    .args(["models", "list"])
                    .output()
                    .await
                    .map_err(|error| error.to_string())?;
                if !output.status.success() {
                    return Err(format!("strata models list exited with {}", output.status));
                }
                Ok::<_, String>(String::from_utf8_lossy(&output.stdout).into_owned())
            })
            .await;
            if let Ok(stdout) = listing {
                for model in
                    tessari_chat_infrastructure::engines::strata_models::parse_models_list(&stdout)
                {
                    let size_bytes = disk_map
                        .get(&model.name)
                        .copied()
                        .filter(|bytes| *bytes > 0)
                        .unwrap_or_else(|| {
                            tessari_chat_infrastructure::engines::strata_models::install_config(
                                &model.name,
                            )
                            .and_then(|path| std::fs::read_to_string(path).ok())
                            .map(|text| {
                                tessari_chat_infrastructure::engines::strata_catalog::fallback_config_size_bytes(
                                    &text,
                                )
                            })
                            .unwrap_or(0)
                        });
                    items.push(ModelListItem {
                        name: model.name.clone(),
                        path: format!("strata://{}", model.size),
                        size_bytes,
                        source: "strata",
                        publisher: None,
                        engine: "Strata",
                    });
                }
            }
        }
        // Name first; for equal names the run-config entry leads so the
        // dedup below keeps it and drops the raw-weights row.
        items.sort_by(|a, b| {
            a.name.cmp(&b.name).then_with(|| {
                b.path
                    .starts_with("strata://")
                    .cmp(&a.path.starts_with("strata://"))
            })
        });
        // A Strata model and its on-disk weights can share a display name;
        // the run-config entry wins, the raw file row drops.
        items.dedup_by(|a, b| {
            a.name == b.name && (a.path.starts_with("strata://") || b.path.starts_with("strata://"))
        });
        items.dedup_by(|a, b| a.path == b.path);
        Ok(items)
    }

    pub(crate) async fn delete_model_impl(&self, path: String) -> std::result::Result<(), String> {
        // A single local file unlink; fast enough to run inline like the
        // other storage-service calls (no engine bridging needed). The saved
        // launch settings go with it.
        std::fs::remove_file(std::path::PathBuf::from(&path)).map_err(|error| error.to_string())?;
        self.services
            .model_settings
            .remove(&path)
            .await
            .map_err(|error| error.to_string())
    }

    pub(crate) async fn unload_model_impl(&self) -> std::result::Result<(), String> {
        // Terminating the sidecar and clearing the slot is engine work:
        // bridged onto the shared runtime like every other engine call.
        let active = self.active.clone();
        bridge(async move {
            // Take the engine out and drop the write guard before awaiting
            // the shutdown (no lock held across the suspension point).
            let engine = {
                let mut slot = active.write().await;
                slot.label = "No model loaded".to_string();
                slot.engine.take()
            };
            if let Some(engine) = engine {
                engine.shutdown().await;
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn ollama_status_impl(
        &self,
    ) -> std::result::Result<(bool, bool, Vec<String>), String> {
        bridge(async move { Ok(ollama_status_inner().await) }).await
    }

    /// Strata presence: (CLI installed, binary path, version line, installed
    /// model count). Probed when the Engines page opens.
    pub(crate) async fn strata_status_impl(
        &self,
    ) -> std::result::Result<(bool, String, String, usize), String> {
        bridge(async move {
            let Some(binary) = tessari_chat_infrastructure::engines::resolve_strata() else {
                return Ok((false, String::new(), String::new(), 0));
            };
            let path = binary.display().to_string();
            let version = tokio::process::Command::new(&binary)
                .arg("--version")
                .output()
                .await
                .ok()
                .filter(|output| output.status.success())
                .map(|output| {
                    let line = String::from_utf8_lossy(&output.stdout);
                    // "strata 0.2.40 (build 0.1.92; python 3.12.15 at
                    // /Applications/...)" — keep the leading "strata X.Y.Z"
                    // and drop the long parenthetical.
                    let short = line.split(" (build").next().unwrap_or_default();
                    short.trim().chars().take(60).collect()
                })
                .unwrap_or_default();
            let models = tokio::process::Command::new(&binary)
                .args(["models", "list"])
                .output()
                .await
                .ok()
                .filter(|output| output.status.success())
                .map(|output| {
                    tessari_chat_infrastructure::engines::strata_models::parse_models_list(
                        &String::from_utf8_lossy(&output.stdout),
                    )
                    .len()
                })
                .unwrap_or(0);
            Ok((true, path, version, models))
        })
        .await
    }

    pub(crate) async fn start_ollama_impl(
        &self,
    ) -> std::result::Result<(bool, Vec<String>), String> {
        let event_log = self.event_log.clone();
        let log_file = self.log_file.clone();
        bridge(async move {
            let result = start_ollama_inner().await;
            if let Err(error) = &result {
                record_event(&event_log, &log_file, "error", &format!("ollama: {error}"));
            }
            result
        })
        .await
    }

    pub(crate) async fn connect_ollama_impl(&self) -> std::result::Result<String, String> {
        let engines = self.services.engines.clone();
        let active = self.active.clone();
        let event_log = self.event_log.clone();
        let log_file = self.log_file.clone();
        bridge(async move { connect_ollama_inner(engines, active, &event_log, &log_file).await })
            .await
    }
}
