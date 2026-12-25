//! Monochrome outline brand marks for cloud providers (`assets/providers/*.svg`).
//! Tinted with semantic `Theme` text tokens (`currentColor`) for dark and light themes.

/// Embedded monochrome SVG bytes for a cloud preset id (`custom` covers custom endpoints).
pub fn provider_icon_bytes(preset_id: &str) -> &'static [u8] {
    match preset_id {
        "openrouter" => include_bytes!("../assets/providers/openrouter.svg"),
        "kimi-subscription" => include_bytes!("../assets/providers/kimi.svg"),
        "moonshot" => include_bytes!("../assets/providers/moonshot.svg"),
        "openai" => include_bytes!("../assets/providers/openai.svg"),
        "anthropic" => include_bytes!("../assets/providers/anthropic.svg"),
        "gemini" => include_bytes!("../assets/providers/gemini.svg"),
        "deepseek" => include_bytes!("../assets/providers/deepseek.svg"),
        "groq" => include_bytes!("../assets/providers/groq.svg"),
        "xai" => include_bytes!("../assets/providers/xai.svg"),
        "mistral" => include_bytes!("../assets/providers/mistral.svg"),
        "qwen" => include_bytes!("../assets/providers/qwen.svg"),
        "minimax" => include_bytes!("../assets/providers/minimax.svg"),
        _ => include_bytes!("../assets/providers/custom.svg"),
    }
}

/// Compact logo edge length in pixels inside preset chips.
pub fn provider_logo_px() -> f32 {
    14.0
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_featured_presets_have_distinct_ascii_monochrome_svgs() {
        let mut seen = std::collections::BTreeSet::new();
        for p in tessari_chat_types::cloud_preset_catalog() {
            let b = super::provider_icon_bytes(p.id);
            assert!(b.is_ascii());
            let s = std::str::from_utf8(b).unwrap_or("");
            assert!(s.contains("viewBox=\"0 0 24 24\"") && s.contains("currentColor"));
            assert!(
                seen.insert(s),
                "icon bytes must differ per preset brand: {}",
                p.id
            );
        }
        assert!(seen.len() >= 12, "at least 12 distinct brand marks");
        assert_eq!(seen.len(), 12);
        assert_eq!(super::provider_logo_px(), 14.0);
    }
}
