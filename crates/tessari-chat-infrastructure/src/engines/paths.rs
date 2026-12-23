//! System binary resolution that does not trust the launch environment.
//!
//! Birth site of the "engine not found" class of failures: a GUI app on
//! macOS is started by LaunchServices with a minimal PATH (`/usr/bin:/bin`),
//! so homebrew (`/opt/homebrew/bin`), pyenv shims (`~/.pyenv/shims`) and
//! `~/.local/bin` installs are invisible to a plain PATH scan even though
//! the tools are fully functional in a shell. Reproduced 2026-12-23:
//! `env -i PATH=/usr/bin:/bin:/sbin python3 -c "import mlx_lm"` fails while
//! the pyenv shim has mlx-lm installed. The resolvers therefore search the
//! standard locations explicitly, after the PATH (which still wins for dev
//! runs from a shell).

use std::path::PathBuf;

/// Resolves the first existing binary among `names`, searching the PATH
/// first and then the standard install locations GUI launches miss.
pub fn system_binary(names: &[&str]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_var).collect::<Vec<_>>());
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".pyenv/shims"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.push(PathBuf::from("/usr/bin"));
    dirs.push(PathBuf::from("/bin"));
    for dir in dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Resolves the Ollama CLI (`ollama` / `ollama.exe`).
pub fn resolve_ollama() -> Option<PathBuf> {
    system_binary(&["ollama", "ollama.exe"])
}

/// The models the local Ollama server currently serves, when it answers.
pub async fn ollama_models() -> Option<Vec<String>> {
    ollama_tags().await.map(|tags| {
        let mut models: Vec<String> = tags.into_iter().map(|tag| tag.name).collect();
        models.sort();
        models
    })
}

/// The chat-capable models (embedding-only entries excluded — connecting
/// one would answer garbage).
pub async fn ollama_chat_models() -> Option<Vec<String>> {
    ollama_tags().await.map(|tags| {
        let mut models: Vec<String> = tags
            .into_iter()
            .filter(|tag| {
                !tag.capabilities
                    .iter()
                    .any(|capability| capability.contains("embed"))
            })
            .map(|tag| tag.name)
            .collect();
        models.sort();
        models
    })
}

#[derive(serde::Deserialize)]
struct Tag {
    name: String,
    #[serde(default)]
    capabilities: Vec<String>,
}

async fn ollama_tags() -> Option<Vec<Tag>> {
    let response = reqwest::Client::new()
        .get("http://127.0.0.1:11434/api/tags")
        .header(reqwest::header::USER_AGENT, "tessari-chat")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    #[derive(serde::Deserialize)]
    struct Tags {
        #[serde(default)]
        models: Vec<Tag>,
    }
    let tags: Tags = response.json().await.ok()?;
    Some(tags.models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_binary_outside_gui_path() {
        // Every machine running this test has /bin/ls; the assertion is
        // that the standard-location search works even under a stripped
        // PATH, which is what a GUI launch looks like.
        let old = std::env::var_os("PATH");
        std::env::set_var("PATH", "/nonexistent");
        let found = system_binary(&["ls"]);
        std::env::remove_var("PATH");
        if let Some(value) = old {
            std::env::set_var("PATH", value);
        }
        assert_eq!(found, Some(PathBuf::from("/bin/ls")));
    }

    #[test]
    fn missing_binary_is_none() {
        assert!(system_binary(&["definitely-not-a-real-binary-xyz"]).is_none());
    }
}
