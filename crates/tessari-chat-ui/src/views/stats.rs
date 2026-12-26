//! Header stats: live throughput and context occupancy figures (top row).

use gpui::{
    div, px, AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled,
};
use gpui_component::h_flex;

use crate::app::AppState;
use crate::theme::Theme;

pub(super) fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// Live header figures (strata-style top row): throughput and context occupancy.
pub(super) fn top_bar_stats(state: &AppState, theme: &Theme) -> AnyElement {
    let t = theme.colors;
    let mut row = h_flex().gap(px(theme.space_2)).items_center();
    let tok_per_second = state
        .streaming
        .as_ref()
        .map(|reply| reply.tokens_per_second(now_millis()))
        .or(state.last_tok_per_second);
    if let Some(tok_per_second) = tok_per_second {
        row = row.child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .font_weight(FontWeight::MEDIUM)
                .child(format!("{tok_per_second:.1} tok/s")),
        );
    }
    if let (Some(window), Some((used, _estimated))) = (
        state.context_window.filter(|window| *window > 0),
        state.context_occupancy(),
    ) {
        // Display-only ratio for the capacity bar: precision beyond f32 is meaningless here.
        let fraction = (used as f32 / window as f32).clamp(0.0, 1.0);
        row = row.child(
            h_flex()
                .id("top-bar-context-meter")
                .debug_selector(|| "top-bar-context-meter".to_string())
                .gap(px(2.0))
                .items_center()
                .child(div().text_xs().text_color(t.text_secondary).child(format!(
                    "{} / {}",
                    format_count(used),
                    format_count(window)
                )))
                .child(
                    div()
                        .w(px(60.0))
                        .h(px(4.0))
                        .rounded(px(2.0))
                        .bg(t.border)
                        .child(
                            div()
                                .id("top-bar-context-bar-fill")
                                .debug_selector(|| "top-bar-context-bar-fill".to_string())
                                .h(px(4.0))
                                .w(px(fraction * 60.0))
                                .rounded(px(2.0))
                                .bg(t.accent),
                        ),
                ),
        );
    }
    row.into_any_element()
}

/// Human-readable count for header figures (12345 -> "12.3K").
pub(super) fn format_count(value: u64) -> String {
    if value >= 1000 {
        format!("{:.1}K", value as f64 / 1000.0)
    } else {
        value.to_string()
    }
}

/// Human-readable elapsed time (83000 -> "1m 23s"); sub-minute -> "42s".
pub(super) fn format_elapsed(millis: i64) -> String {
    let seconds = millis.max(0) / 1000;
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::{format_count, format_elapsed};

    #[test]
    fn format_count_scales_thousands() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(28_800), "28.8K");
        assert_eq!(format_count(262_144), "262.1K");
    }

    #[test]
    fn format_elapsed_splits_minutes_and_seconds() {
        assert_eq!(format_elapsed(400), "0s");
        assert_eq!(format_elapsed(83_000), "1m 23s");
        assert_eq!(format_elapsed(163_000), "2m 43s");
    }
}
