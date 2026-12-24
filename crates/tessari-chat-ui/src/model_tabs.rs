//! Shared model tabs (`All`, `Tessari.AI`, `Strata`) and byte-size labels.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelTab {
    #[default]
    All,
    TessariAi,
    Strata,
}

impl ModelTab {
    pub const ALL: [Self; 3] = [Self::All, Self::TessariAi, Self::Strata];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::TessariAi => "Tessari.AI",
            Self::Strata => "Strata",
        }
    }
}

/// Matches one Library item against its selected tab.
pub fn library_tab_matches(
    tab: ModelTab,
    source: &str,
    engine: &str,
    publisher: Option<&str>,
    path: &str,
) -> bool {
    match tab {
        ModelTab::All => true,
        ModelTab::TessariAi => {
            source == "tessari"
                || publisher.is_some_and(|p| p.to_ascii_lowercase().contains("tessari-ai"))
        }
        ModelTab::Strata => {
            source == "strata" || engine == "Strata" || path.starts_with("strata://")
        }
    }
}

/// Decimal byte size (`B` / `KB` / `MB` / `GB`, 1 GB = 1e9 B to match Strata/HF labels).
pub fn format_byte_size(bytes: u64) -> String {
    if bytes < 1_000 {
        format!("{bytes} B")
    } else if bytes < 1_000_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else if bytes < 1_000_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    }
}

/// One row of the official Strata catalog shown in the `Strata` tab.
#[derive(Debug, Clone, PartialEq)]
pub struct StrataCatalogRow {
    pub family: String,
    pub family_title: String,
    pub model: String,
    pub catalog_id: String,
    pub about: String,
    pub download_bytes: u64,
    pub ram_needed_gb: Option<f64>,
    pub on_this_pc: String,
    pub installed: bool,
}

/// Filters Strata catalog rows by case-insensitive query across family, title, model and about.
pub fn filter_strata_rows(items: &[StrataCatalogRow], query: &str) -> Vec<StrataCatalogRow> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .filter(|item| {
            item.family.to_ascii_lowercase().contains(&needle)
                || item.family_title.to_ascii_lowercase().contains(&needle)
                || item.model.to_ascii_lowercase().contains(&needle)
                || item.about.to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

/// Size label for downloads/models where 0 means unknown rather than a real zero-byte file.
pub fn download_size_label(bytes: u64) -> String {
    if bytes == 0 {
        "size unknown".to_string()
    } else {
        format_byte_size(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_have_exact_labels_and_order() {
        assert_eq!(
            ModelTab::ALL.map(ModelTab::label),
            ["All", "Tessari.AI", "Strata"]
        );
        assert_eq!(ModelTab::default(), ModelTab::All);
    }

    #[test]
    fn library_tab_matching_separates_tessari_strata_and_keeps_all() {
        assert!(library_tab_matches(
            ModelTab::All,
            "strata",
            "Strata",
            None,
            "strata://a"
        ));
        assert!(library_tab_matches(
            ModelTab::All,
            "folder",
            "llama.cpp",
            None,
            "/x/m.gguf"
        ));

        assert!(library_tab_matches(
            ModelTab::TessariAi,
            "tessari",
            "llama.cpp",
            None,
            "/root/models/tessari.ai/m1/a.gguf"
        ));
        assert!(library_tab_matches(
            ModelTab::TessariAi,
            "lm-studio",
            "llama.cpp",
            Some("Tessari-AI"),
            "/root/.lmstudio/m1/a.gguf"
        ));
        assert!(!library_tab_matches(
            ModelTab::TessariAi,
            "lm-studio",
            "llama.cpp",
            Some("Qwen"),
            "/root/.lmstudio/q.gguf"
        ));
        assert!(!library_tab_matches(
            ModelTab::TessariAi,
            "strata",
            "Strata",
            None,
            "strata://compact"
        ));

        assert!(library_tab_matches(
            ModelTab::Strata,
            "strata",
            "Strata",
            None,
            "strata://x"
        ));
        assert!(library_tab_matches(
            ModelTab::Strata,
            "folder",
            "Strata",
            None,
            "/opt/work/llms/strata/models/x/a.strata"
        ));
        assert!(!library_tab_matches(
            ModelTab::Strata,
            "tessari",
            "llama.cpp",
            None,
            "/root/models/tessari.ai/m/a.gguf"
        ));
    }

    #[test]
    fn byte_size_formatting_never_shows_zero_gb_for_real_sizes() {
        assert_eq!(format_byte_size(512), "512 B");
        assert_eq!(format_byte_size(2_000), "2.0 KB");
        assert_eq!(format_byte_size(17_846_456_268), "17.85 GB");
        assert_eq!(format_byte_size(42_500_000), "42.5 MB");
        assert_eq!(download_size_label(0), "size unknown");
        assert_eq!(download_size_label(28_051_256_304), "28.05 GB");
    }

    #[test]
    fn strata_rows_filter_matches_family_model_and_about() {
        let rows = vec![
            StrataCatalogRow {
                family: "qwen4-35b-a3b".to_string(),
                family_title: "Qwen4-35B-A3B".to_string(),
                model: "Compact".to_string(),
                catalog_id: "qwen4-35b-a3b-compact".to_string(),
                about: "smallest build".to_string(),
                download_bytes: 28_051_256_304,
                ram_needed_gb: Some(27.0),
                on_this_pc: "fits".to_string(),
                installed: true,
            },
            StrataCatalogRow {
                family: "glimmer".to_string(),
                family_title: "Muse Glimmer".to_string(),
                model: "GSQ-RCO-IQ3_S".to_string(),
                catalog_id: "glimmer-gsq-rco-iq3_s".to_string(),
                about: "balanced".to_string(),
                download_bytes: 17_100_000_000,
                ram_needed_gb: None,
                on_this_pc: "fits".to_string(),
                installed: false,
            },
        ];
        assert_eq!(filter_strata_rows(&rows, "compact").len(), 1);
        assert_eq!(filter_strata_rows(&rows, "GLIMMER").len(), 1);
        assert_eq!(filter_strata_rows(&rows, "smallest").len(), 1);
        assert_eq!(filter_strata_rows(&rows, "  ").len(), 2);
        assert_eq!(filter_strata_rows(&rows, "no-such-thing").len(), 0);
    }
}
