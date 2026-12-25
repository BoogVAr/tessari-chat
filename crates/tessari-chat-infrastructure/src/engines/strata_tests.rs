//! Unit tests for `StrataEngine` options, launch args and runtime helpers.

use super::*;
use tessari_chat_core::engines::Engine;

#[test]
fn rejects_empty_model_path() {
    let result = StrataEngine::new(
        tessari_chat_types::EngineId::new("strata"),
        "/usr/bin/strata",
        " ",
        47931,
        8192,
        StrataOptions::default(),
    );
    assert!(matches!(
        result,
        Err(tessari_chat_core::Error::Validation(_))
    ));
}

#[test]
fn validates_option_ranges() {
    for tokens in [0, 8] {
        let result = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "/models/pack.strata",
            47931,
            8192,
            StrataOptions {
                kv: Some("q4_0".to_string()),
                drafting: StrataDrafting::Mtp,
                draft_tokens: Some(tokens),
                ..StrataOptions::default()
            },
        );
        assert!(matches!(
            result,
            Err(tessari_chat_core::Error::Validation(_))
        ));
    }
    let empty_kv = StrataEngine::new(
        tessari_chat_types::EngineId::new("strata"),
        "/usr/bin/strata",
        "/models/pack.strata",
        47931,
        8192,
        StrataOptions {
            kv: Some(" ".to_string()),
            drafting: StrataDrafting::Mtp,
            draft_tokens: None,
            ..StrataOptions::default()
        },
    );
    assert!(matches!(
        empty_kv,
        Err(tessari_chat_core::Error::Validation(_))
    ));
}

#[test]
fn launch_args_carry_accelerator_flags() {
    let engine = StrataEngine::new(
        tessari_chat_types::EngineId::new("strata"),
        "/usr/bin/strata",
        "/models/pack.strata",
        47931,
        32768,
        StrataOptions {
            kv: Some("q4_0".to_string()),
            drafting: StrataDrafting::Dflash2,
            draft_tokens: Some(4),
            ..StrataOptions::default()
        },
    )
    .unwrap();
    let args = engine.launch_args();
    let joined = args.join(" ");
    assert!(joined.contains("--model-path /models/pack.strata"));
    assert!(joined.contains("--context 32768"));
    assert!(joined.contains("--kv q4_0"));
    assert!(joined.contains("--drafting dflash2 --draft-tokens 4"));
    assert!(joined.contains("--no-api-key"));

    let plain = StrataEngine::new(
        tessari_chat_types::EngineId::new("strata"),
        "/usr/bin/strata",
        "/models/pack.strata",
        47931,
        8192,
        StrataOptions::default(),
    )
    .unwrap();
    let plain = plain.launch_args().join(" ");
    assert!(!plain.contains("--kv"));
    assert!(!plain.contains("--drafting"));
}

#[test]
fn context_window_comes_from_launch_flag() {
    let engine = StrataEngine::new(
        tessari_chat_types::EngineId::new("strata"),
        "/usr/bin/strata",
        "/models/pack.strata",
        47931,
        32768,
        StrataOptions::default(),
    )
    .unwrap();
    assert_eq!(engine.context_window(), Some(32768));
    assert!(!engine.attached.load(Ordering::Acquire));
}

#[test]
fn runtime_paths_live_under_configured_runtime_dir_and_attach_flag_initially_false() {
    let dir = std::env::temp_dir().join(format!("strata-rt-unit-{}", std::process::id()));
    let engine = StrataEngine::new(
        tessari_chat_types::EngineId::new("strata"),
        "/usr/bin/strata",
        "/models/pack.strata",
        48099,
        32768,
        StrataOptions::default(),
    )
    .expect("engine")
    .with_runtime_dir(dir.clone())
    .with_install_config(dir.join("orig.json"));
    let (cfg_path, log_path) = engine.runtime_paths();
    assert_eq!(cfg_path, dir.join("run-48099.json"));
    assert_eq!(log_path, dir.join("run-48099.log"));
    assert!(cfg_path.starts_with(&dir) && log_path.starts_with(&dir));
    assert!(!engine.is_attached());
}

#[test]
fn attach_override_guard_flags_explicit_overrides_but_allows_default_match() {
    let cfg_path = std::env::temp_dir().join("nonexistent-strata-base.json");
    let mk = |opts: StrataOptions, install: bool, ctx: u64| {
        let e = StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "/models/pack.strata",
            48123,
            ctx,
            opts,
        )
        .expect("engine");
        if install {
            e.with_install_config(&cfg_path)
        } else {
            e
        }
    };
    assert!(
        !mk(StrataOptions::default(), true, 262144).attach_would_discard_overrides(Some(262144))
    );
    assert!(mk(StrataOptions::default(), true, 65536).attach_would_discard_overrides(Some(262144)));
    let kv_opts = StrataOptions {
        kv: Some("q4_0".to_string()),
        ..StrataOptions::default()
    };
    assert!(mk(kv_opts, true, 262144).attach_would_discard_overrides(Some(262144)));
    assert!(!mk(StrataOptions::default(), false, 8192).attach_would_discard_overrides(None));
}
