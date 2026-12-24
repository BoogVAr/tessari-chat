//! Strata vision capability check (`server_parts/http_api.py` `vision_policy` + `vision` section).

use std::path::Path;

use serde_json::Value;

pub(crate) fn install_config_supports_images(install_config: Option<&Path>) -> bool {
    install_config
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|value| config_supports_images(&value))
}

/// `ui_vision_enabled: false` strips image input whatever the section/args say;
/// otherwise a non-empty `vision` object section enables image input.
pub(crate) fn config_supports_images(value: &Value) -> bool {
    if value.get("ui_vision_enabled").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    value
        .get("vision")
        .and_then(Value::as_object)
        .is_some_and(|obj| !obj.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::strata::{StrataEngine, StrataOptions};
    use tessari_chat_core::engines::Engine;

    #[test]
    fn vision_capability_matches_strata_vision_policy() {
        let on = serde_json::json!({
            "ui_vision_enabled": true,
            "vision": {"mmproj": "/m/mmproj.gguf", "exe": "/bin/vision"},
            "args": ["--vision"]
        });
        assert!(config_supports_images(&on));

        let absent_flag = serde_json::json!({"vision": {"mmproj": "/m/mmproj.gguf"}});
        assert!(config_supports_images(&absent_flag));

        // glimmer real run config shape: UI toggle true, but no vision encoder section.
        let null_section = serde_json::json!({"ui_vision_enabled": true, "vision": null});
        assert!(!config_supports_images(&null_section));
        assert!(!config_supports_images(&serde_json::json!({"vision": {}})));

        // vision_policy: explicit ui_vision_enabled=false strips images whatever args/section say.
        let off = serde_json::json!({
            "ui_vision_enabled": false,
            "vision": {"mmproj": "/m/mmproj.gguf"},
            "args": ["--vision"]
        });
        assert!(!config_supports_images(&off));

        // Engine adapter honours install_config path (and defaults false when unset).
        let dir = std::env::temp_dir().join(format!("strata-vision-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let cfg_path = dir.join("run.json");
        std::fs::write(&cfg_path, on.to_string()).expect("write run config");
        let eng = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata-vision-test"),
            "/usr/bin/strata",
            "/models/pack.strata",
            47993,
            8192,
            StrataOptions::default(),
        )
        .expect("engine new");
        assert!(!eng.supports_images(), "no install_config means images off");

        assert!(
            install_config_supports_images(Some(&cfg_path)),
            "install_config with active vision section enables supports_images"
        );
        assert!(
            eng.with_install_config(&cfg_path).supports_images(),
            "StrataEngine Engine::supports_images override delegates to vision config"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
