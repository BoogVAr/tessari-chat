//! Local model discovery: find models installed by other programs.

use std::path::{Path, PathBuf};

/// Which program's layout a discovered model comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelSource {
    /// LM Studio (`~/.lmstudio/models/<publisher>/<model>/`).
    LmStudio,
    /// Ollama (`~/.ollama/models/blobs/` with manifest names).
    Ollama,
    /// A plain folder of models (e.g. strata's `/opt/work/llms/strata`).
    Folder,
    /// tessari-chat's own models dir.
    Tessari,
}

impl ModelSource {
    /// Stable display name.
    pub fn as_str(&self) -> &'static str {
        match self {
            ModelSource::LmStudio => "lm-studio",
            ModelSource::Ollama => "ollama",
            ModelSource::Folder => "folder",
            ModelSource::Tessari => "tessari",
        }
    }
}

/// A model file found on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredModel {
    /// Display name (derived from the path).
    pub name: String,
    /// Absolute path to the model file.
    pub path: PathBuf,
    /// Which layout it was found under.
    pub source: ModelSource,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Publisher from the GGUF header (`general.author`/`organization`).
    pub publisher: Option<String>,
}

/// Scans known layouts for model files (GGUF, Safetensors).
pub struct ModelDiscovery {
    roots: Vec<(PathBuf, ModelSource)>,
    /// The app's own models directory (downloads land here).
    tessari_root: Option<PathBuf>,
}

impl Default for ModelDiscovery {
    fn default() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut roots = Vec::new();
        let mut tessari_root = None;
        if let Some(home) = home {
            roots.push((home.join(".lmstudio/models"), ModelSource::LmStudio));
            roots.push((home.join(".ollama/models"), ModelSource::Ollama));
            let own = home
                .join(tessari_chat_constants::DEFAULT_DATA_ROOT)
                .join(tessari_chat_constants::DEFAULT_MODELS_DIR);
            tessari_root = Some(own.clone());
            roots.push((own, ModelSource::Tessari));
        }
        Self {
            roots,
            tessari_root,
        }
    }
}

impl ModelDiscovery {
    /// Adds an extra folder to scan (e.g. strata's model directory).
    pub fn with_folder(mut self, path: impl Into<PathBuf>) -> Self {
        self.roots.push((path.into(), ModelSource::Folder));
        self
    }

    /// The app's own models directory, where downloads are saved.
    pub fn tessari_root(&self) -> Option<&std::path::Path> {
        self.tessari_root.as_deref()
    }

    /// Scans every configured root; unreadable roots are skipped.
    pub fn scan(&self) -> Vec<DiscoveredModel> {
        let mut found = Vec::new();
        for (root, source) in &self.roots {
            collect_models(root, *source, &mut found);
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found
    }
}

fn collect_models(dir: &Path, source: ModelSource, out: &mut Vec<DiscoveredModel>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_models(&path, source, out);
        } else if is_model_file(&path) {
            let name = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let publisher = crate::gguf_meta::read_publisher(&path);
            out.push(DiscoveredModel {
                name,
                path,
                source,
                size_bytes,
                publisher,
            });
        }
    }
}

fn is_model_file(path: &Path) -> bool {
    path.extension()
        .map(|ext| {
            let ext = ext.to_string_lossy().to_lowercase();
            ext == "gguf" || ext == "safetensors" || ext == "strata"
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_models_in_lmstudio_layout() {
        let root = std::env::temp_dir().join(format!("tessari-discovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let model_dir = root.join(".lmstudio/models/publisher/Some-Model");
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("model.gguf"), b"gguf").unwrap();
        std::fs::write(model_dir.join("notes.txt"), b"nope").unwrap();

        let discovery = ModelDiscovery::default().with_folder(&root);
        let found = discovery.scan();
        assert!(found
            .iter()
            .any(|model| model.source == ModelSource::Folder && model.name == "model"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ignores_non_model_files() {
        assert!(!is_model_file(Path::new("readme.md")));
        assert!(is_model_file(Path::new("model.GGUF")));
        assert!(is_model_file(Path::new("weights.safetensors")));
        assert!(is_model_file(Path::new("pack.strata")));
    }
}
