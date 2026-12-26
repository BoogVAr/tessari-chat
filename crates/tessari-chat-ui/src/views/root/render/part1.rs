//! Render slice of `RootView` (pure code motion from `views/root.rs`).

use super::*;

/// Top-bar download icon; visible while downloads are running or queued.
pub(crate) fn download_badge(
    state: &AppState,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> Option<gpui::AnyElement> {
    let t = theme.colors;
    let active = state
        .downloads
        .iter()
        .filter(|download| !download.done)
        .count();
    if active == 0 {
        return None;
    }
    let el = div()
        .id("downloads-toggle")
        .debug_selector(|| "downloads-toggle".to_string())
        .role(gpui::Role::Button)
        .cursor_pointer()
        .rounded(px(theme.radius_interactive))
        .px_2()
        .py_1()
        .text_xs()
        .text_color(if active > 0 {
            t.accent
        } else {
            t.text_secondary
        })
        .child(format!("↓ {active}"))
        .on_click(cx.listener(|this, _event, _window, cx| {
            this.dispatch(Message::ToggleDownloadsWindow, cx);
        }))
        .into_any_element();
    Some(el)
}

/// The downloads queue window: file, progress bar, percent, size, speed.
pub(crate) fn downloads_window(
    this: &RootView,
    theme: &crate::theme::Theme,
    cx: &mut Context<RootView>,
) -> impl IntoElement {
    let t = theme.colors;
    let now = now_millis();
    let rows = this.state.downloads.iter().map(|download| {
        let ratio = download.ratio().unwrap_or(0.0);
        let percent = format!("{:.0}%", ratio * 100.0);
        let size = match download.total {
            Some(total) => format!(
                "{:.2} / {:.2} GB",
                download.downloaded as f64 / 1_073_741_824.0,
                total as f64 / 1_073_741_824.0
            ),
            None => format!("{:.2} GB", download.downloaded as f64 / 1_073_741_824.0),
        };
        let speed = format!("{:.1} MB/s", download.bytes_per_second(now) / 1_048_576.0);
        h_flex()
            .w_full()
            .items_center()
            .gap(px(theme.space_3))
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .text_color(t.text_primary)
                    .child(format!("{} · {}", download.file_name, download.engine)),
            )
            .child(
                h_flex()
                    .w(px(160.0))
                    .h(px(6.0))
                    .rounded(px(3.0))
                    .bg(t.surface_hover)
                    .child(
                        div()
                            .w(px(160.0 * ratio as f32))
                            .h(px(6.0))
                            .rounded(px(3.0))
                            .bg(t.accent),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.text_secondary)
                    .child(if download.done {
                        "Downloaded".to_string()
                    } else {
                        format!("{percent} · {size} · {speed}")
                    }),
            )
            .child(if download.done {
                div().into_any_element()
            } else {
                let key = download.key.clone();
                Button::new(format!("cancel-{}", download.key))
                    .ghost()
                    .label("Cancel")
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.cancel_download(&key, cx);
                    }))
                    .into_any_element()
            })
    });
    let empty = this.state.downloads.is_empty();
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.surface_base.opacity(0.6))
        .child(
            v_flex()
                .w(px(560.0))
                .max_h(px(420.0))
                .rounded(px(theme.radius_card))
                .border_1()
                .border_color(t.border)
                .bg(t.surface_raised)
                .p_4()
                .gap(px(theme.space_3))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_primary)
                                .child("Downloads"),
                        )
                        .child(
                            Button::new("close-downloads")
                                .ghost()
                                .label("Close")
                                .on_click(cx.listener(|this, _event, _window, cx| {
                                    this.dispatch(Message::ToggleDownloadsWindow, cx);
                                })),
                        ),
                )
                .child(if empty {
                    div()
                        .text_sm()
                        .text_color(t.text_secondary)
                        .child("No downloads yet.")
                        .into_any_element()
                } else {
                    v_flex()
                        .gap(px(theme.space_3))
                        .children(rows)
                        .into_any_element()
                }),
        )
}
