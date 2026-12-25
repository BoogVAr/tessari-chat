//! Composition root of tessari-chat.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::AppContext;
use tessari_chat_types::EngineId;
use tessari_chat_ui::views::RootView;

use tessari_chat_app::{tokio_runtime, Error, Result, StorageStore};

/// Commands the tray menu/thread send to the app.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy)]
enum TrayCommand {
    /// Bring the (possibly hidden) window back.
    Show,
    /// Terminate the app (the on_app_quit hook shuts the engine down).
    Quit,
}

/// Installs the status-bar tray icon (Show / Quit menu) for the process
/// lifetime. The tray thread only sends [`TrayCommand`]s over a channel; an
/// `App::spawn` task on the main thread applies them, so no `Rc`-bound GPUI
/// handle ever crosses a thread boundary. The tray thread blocks on the
/// menu channel — that is its only job, no runtime worker is occupied.
#[cfg(target_os = "macos")]
fn setup_tray(sender: futures::channel::mpsc::UnboundedSender<TrayCommand>) {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};

    // Menu-bar template icon, like the other status items: a BLACK glyph on
    // a TRANSPARENT background, registered as a template so macOS tints it
    // (and inverts on selection) exactly like the system icons. The glyph is
    // a chat bubble outline with three dots, drawn pixel by pixel.
    let size = 32_usize;
    let mut rgba = vec![0_u8; size * size * 4];
    let in_rect = |x: usize, y: usize, x0: usize, y0: usize, x1: usize, y1: usize| {
        (x0..x1).contains(&x) && (y0..y1).contains(&y)
    };
    // Rounded bubble body: rectangle minus the corner squares, 2 px outline.
    let in_bubble_body = |x: usize, y: usize| {
        in_rect(x, y, 4, 5, 27, 22)
            && !in_rect(x, y, 4, 5, 8, 8)
            && !in_rect(x, y, 23, 5, 27, 8)
            && !in_rect(x, y, 4, 18, 8, 22)
            && !in_rect(x, y, 23, 18, 27, 22)
    };
    let in_outline = |x: usize, y: usize| {
        in_bubble_body(x, y) && {
            // Outline = body pixels with at least one 4-neighbour outside.
            !in_bubble_body(x.saturating_sub(1).min(size - 1), y)
                || !in_bubble_body((x + 1).min(size - 1), y)
                || !in_bubble_body(x, y.saturating_sub(1).min(size - 1))
                || !in_bubble_body(x, (y + 1).min(size - 1))
        }
    };
    // Bubble tail: small filled triangle under the left of the body.
    let in_tail = |x: usize, y: usize| {
        (22..27).contains(&y) && x + 27 > y + 8 && x < y.saturating_sub(15) + 10
    };
    // Three dots inside the bubble.
    let in_dot = |x: usize, y: usize| {
        [(10_usize, 13_usize), (16, 13), (22, 13)]
            .iter()
            .any(|&(cx, cy)| {
                // Squared distance without sign casts: |dx|² + |dy|² ≤ 4.
                let dx = x.abs_diff(cx);
                let dy = y.abs_diff(cy);
                dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy)) <= 4
            })
    };
    for y in 0..size {
        for x in 0..size {
            if !in_outline(x, y) && !in_tail(x, y) && !in_dot(x, y) {
                continue;
            }
            let offset = (y * size + x) * 4;
            rgba[offset] = 0x00; // black; alpha carries the shape
            rgba[offset + 1] = 0x00;
            rgba[offset + 2] = 0x00;
            rgba[offset + 3] = 0xff;
        }
    }
    let icon = match Icon::from_rgba(rgba, 32, 32) {
        Ok(icon) => icon,
        Err(error) => {
            eprintln!("tray icon build failed: {error}");
            return;
        }
    };
    let menu = Menu::new();
    let show = MenuItem::with_id("tray-show", "Show tessari-chat", true, None);
    let quit = MenuItem::with_id("tray-quit", "Quit tessari-chat", true, None);
    if menu
        .append_items(&[&show, &PredefinedMenuItem::separator(), &quit])
        .is_err()
    {
        eprintln!("tray menu build failed");
        return;
    }
    let tray = match TrayIconBuilder::new()
        .with_tooltip("tessari-chat")
        // Template icon: macOS tints it like every other status-bar item
        // (and inverts it while the menu is open).
        .with_icon_templated(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_menu_on_right_click(true)
        .build()
    {
        Ok(tray) => tray,
        Err(error) => {
            eprintln!("tray install failed: {error}");
            return;
        }
    };
    // Keep the tray alive for the whole process.
    Box::leak(Box::new(tray));

    std::thread::Builder::new()
        .name("tray-events".to_string())
        .spawn(move || {
            let menu_rx = MenuEvent::receiver();
            let tray_rx = TrayIconEvent::receiver();
            let sender = sender;
            while let Ok(event) = menu_rx.recv() {
                while let Ok(click) = tray_rx.try_recv() {
                    if matches!(
                        click,
                        TrayIconEvent::DoubleClick {
                            button: tray_icon::MouseButton::Left,
                            ..
                        }
                    ) {
                        let _ = sender.unbounded_send(TrayCommand::Show);
                    }
                }
                let command = match event.id.as_ref() {
                    "tray-show" => Some(TrayCommand::Show),
                    "tray-quit" => Some(TrayCommand::Quit),
                    _ => None,
                };
                if let Some(command) = command {
                    let quit = matches!(command, TrayCommand::Quit);
                    let _ = sender.unbounded_send(command);
                    if quit {
                        break;
                    }
                }
            }
        })
        .expect("tray event thread");
}

/// Resolves the data root: env override, else `~/.tessari.ai/tessari-chat`.
fn data_root() -> Result<PathBuf> {
    if let Ok(custom) = std::env::var(tessari_chat_constants::DATA_ROOT_ENV) {
        if !custom.trim().is_empty() {
            return Ok(PathBuf::from(custom));
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or(Error::NoHome)?;
    Ok(home
        .join(tessari_chat_constants::DEFAULT_DATA_ROOT)
        .join(tessari_chat_constants::DB_DIR))
}

/// Parses `openai:<base_url>:<model>[:<context_tokens>]`.
///
/// The base URL may itself contain a port, so only the colon after the
/// authority separates base and model; a numeric trailing segment is the
/// context window in tokens.
fn parse_engine_env(value: &str) -> Option<(String, String, Option<u64>)> {
    let rest = value.strip_prefix("openai:")?;
    if rest.is_empty() {
        return None;
    }
    let (head, context) = match rest.rsplit_once(':') {
        Some((head, tail)) => match tail.parse::<u64>() {
            Ok(tokens) if !head.is_empty() && tokens > 0 => (head, Some(tokens)),
            _ => (rest, None),
        },
        None => (rest, None),
    };
    let scheme_end = head.find("://")?.checked_add(3)?;
    let authority_and_path = &head[scheme_end..];
    let (authority, model) = authority_and_path.rsplit_once(':')?;
    if authority.is_empty() || model.is_empty() {
        return None;
    }
    let base_url = &head[..scheme_end.checked_add(authority.len())?];
    Some((base_url.to_string(), model.to_string(), context))
}

/// Builds the active engine from configuration.
///
/// `TESSARI_CHAT_ENGINE` env var: `openai:<base_url>:<model>` connects any
/// OpenAI-compatible server (strata, atomic-chat, ollama, LM Studio, llama-server).
/// An optional fourth segment sets the context window in tokens:
/// `openai:<base_url>:<model>:<context_tokens>`.
/// Without it, an echo fallback keeps the chat UX end-to-end.
fn configured_engine() -> (
    Arc<dyn tessari_chat_core::engines::Engine>,
    EngineId,
    String,
) {
    let parse = std::env::var("TESSARI_CHAT_ENGINE")
        .ok()
        .and_then(|value| parse_engine_env(&value));
    match parse {
        Some((base_url, model, context)) => {
            match tessari_chat_infrastructure::engines::OpenAiCompatibleEngine::new(
                EngineId::new("primary"),
                base_url.clone(),
                model.clone(),
            ) {
                Ok(engine) => {
                    let engine = match context {
                        Some(tokens) => engine.with_context_window(tokens),
                        None => engine,
                    };
                    (
                        Arc::new(engine) as Arc<dyn tessari_chat_core::engines::Engine>,
                        EngineId::new("primary"),
                        model,
                    )
                }
                Err(error) => {
                    eprintln!("TESSARI_CHAT_ENGINE ignored: {error}");
                    echo_engine()
                }
            }
        }
        None => echo_engine(),
    }
}

fn echo_engine() -> (
    Arc<dyn tessari_chat_core::engines::Engine>,
    EngineId,
    String,
) {
    (
        Arc::new(tessari_chat_infrastructure::engines::EchoEngine::new(
            "No engine configured yet. Set TESSARI_CHAT_ENGINE=openai:<url>:<model> or connect one in Settings.",
        )),
        EngineId::new("echo"),
        "No model".to_string(),
    )
}

fn main() -> Result<()> {
    // Composition order: tracing -> config/data root -> storage -> context -> UI.
    tessari_chat_observability::init();

    // Storage opens before the UI: it needs the tokio runtime, not the display.
    let root = data_root().unwrap_or_else(|_| PathBuf::from("/tmp/tessari-chat-dev"));
    if let Some(parent) = root.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let storage = tokio_runtime()
        .block_on(tessari_chat_storage::Storage::open_tessarikv(&root))
        .unwrap_or_else(|error| {
            eprintln!("storage open failed: {error}; falling back to in-memory");
            tokio_runtime()
                .block_on(tessari_chat_storage::Storage::in_memory())
                .unwrap_or_else(|error| panic!("no storage available: {error}"))
        });
    let (engine, engine_id, engine_label) = configured_engine();
    let skills_dir = root.parent().map(|parent| parent.to_path_buf());
    let skill_dirs: Vec<(&'static str, std::path::PathBuf)> = skills_dir
        .map(|base| {
            let system = base.join("system-skills");
            let _ = std::fs::create_dir_all(&system);
            let installed = base.join(tessari_chat_constants::SKILLS_DIR);
            let _ = std::fs::create_dir_all(&installed);
            vec![("system", system), ("installed", installed)]
        })
        .unwrap_or_default();
    let store = Arc::new(StorageStore::new(
        tessari_chat_app::StorageServices {
            chats: storage.chats(),
            skills: storage.skills(),
            engines: storage.engines(),
            model_settings: storage.model_settings(),
            settings: storage.settings(),
        },
        root.join(tessari_chat_constants::ENGINES_DIR),
        skill_dirs,
        engine.clone(),
        engine_id.clone(),
        engine_label,
        tessari_chat_infrastructure::models_discovery::ModelDiscovery::default()
            .with_folder("/opt/work/llms/strata/models"),
    ));

    {
        let auto_store = store.clone();
        let _autostart_handle = tessari_chat_app::tokio_runtime().spawn(async move {
            if let Err(err) = auto_store.autostart_server().await {
                eprintln!("server auto-start failed: {err}");
            }
        });
    }

    gpui_platform::application().run(move |cx: &mut gpui::App| {
        gpui_component::init(cx);
        // The component library boots its theme in LIGHT mode; the app is
        // dark-primary, and light-theme foregrounds (ghost-button labels,
        // secondary text) render invisible on our dark surfaces until hover
        // inverts them. Switch the component theme to dark at startup.
        gpui_component::Theme::change(gpui_component::theme::ThemeMode::Dark, None, cx);
        // Input caret color: the component theme's default caret is tuned for
        // its own editor background and turns invisible on our dark surfaces
        // (the app is dark-primary; revisit when a light switch ships).
        gpui_component::Theme::update(cx, |theme| {
            theme.colors.caret = gpui::white();
        });
        // Graceful shutdown: unload the active engine (kills the llama.cpp /
        // MLX server child process) before the process exits. The
        // subscription must stay alive for the whole run; dropping it would
        // unregister the quit hook.
        let store_for_quit = store.clone();
        let _quit_subscription = cx.on_app_quit(move |_app| {
            let store = store_for_quit.clone();
            async move {
                // The quit observer runs on the GPUI executor; engine
                // teardown is tokio work, so bridge onto the shared runtime.
                if let Err(error) =
                    tessari_chat_app::bridge(async move { store.shutdown().await }).await
                {
                    eprintln!("engine unload during shutdown failed: {error}");
                }
            }
        });
        let bounds = gpui::Bounds::new(
            gpui::point(gpui::px(120.0), gpui::px(90.0)),
            gpui::size(gpui::px(1280.0), gpui::px(840.0)),
        );
        // Tray: right-click (or the Quit item) closes the app; Show/double
        // click brings it back. The tray thread reports commands over a
        // channel and this main-thread task applies them.
        #[cfg(target_os = "macos")]
        {
            let (tray_tx, mut tray_rx) = futures::channel::mpsc::unbounded::<TrayCommand>();
            setup_tray(tray_tx);
            cx.spawn(async move |app| {
                use futures::StreamExt;
                while let Some(command) = tray_rx.next().await {
                    match command {
                        TrayCommand::Show => {
                            app.update(|cx| cx.activate(true));
                        }
                        TrayCommand::Quit => {
                            app.update(|cx| cx.quit());
                            break;
                        }
                    }
                }
            })
            .detach();
        }
        cx.open_window(
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(gpui::SharedString::from(tessari_chat_constants::APP_NAME)),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                // Close-to-tray: the red button hides the app instead of
                // tearing the window down; Quit lives in the tray menu (and
                // Cmd+Q still terminates normally).
                window.on_window_should_close(cx, |_, cx| {
                    cx.hide();
                    false
                });
                cx.new(|cx| RootView::new(store, window, cx))
            },
        )
        .detach();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_engine_env;

    #[test]
    fn parses_base_and_model() {
        assert_eq!(
            parse_engine_env("openai:http://127.0.0.1:1337/v1:strata-mini"),
            Some((
                "http://127.0.0.1:1337/v1".to_string(),
                "strata-mini".to_string(),
                None
            ))
        );
    }

    #[test]
    fn parses_optional_context_tokens() {
        assert_eq!(
            parse_engine_env("openai:http://127.0.0.1:1337/v1:strata-mini:262144"),
            Some((
                "http://127.0.0.1:1337/v1".to_string(),
                "strata-mini".to_string(),
                Some(262_144)
            ))
        );
    }

    #[test]
    fn rejects_malformed_values() {
        assert!(parse_engine_env("").is_none());
        assert!(parse_engine_env("openai:").is_none());
        assert!(parse_engine_env("openai:http://only-base").is_none());
        assert!(parse_engine_env("echo:something:else").is_none());
    }
}
