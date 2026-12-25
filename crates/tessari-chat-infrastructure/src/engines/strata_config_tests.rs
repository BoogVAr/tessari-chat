//! Unit tests for pure Strata derived-config wrapper (`Q-WRAPPER-DESIGN`).

use std::path::Path;

use serde_json::{json, Value};

use super::super::strata::{StrataDrafting, StrataEngine, StrataOptions};
use super::{
    base_context_tokens, derive_run_config, has_non_default_overrides, is_qwen4_config,
    merge_user_args,
};

fn qwen4_base() -> Value {
    json!({
        "arch": "qwen4exp_q4_lite",
        "exe": "component:strata-q4-lite",
        "drafting": "auto",
        "qwen4_mtp": "/opt/models/qwen4/mtp/rt",
        "qwen4_mtp_mode": "auto",
        "qwen4_mtp_spec": 2,
        "tokenizer": "/opt/models/qwen4/tokenizer.json",
        "vision": {"exe": "/opt/reader", "mmproj": "/opt/models/mmproj.gguf"},
        "env": {"STRATA_KEEP": "7"},
        "log": "/original/user/server.log",
        "args": [
            "--pack", "/opt/models/pack",
            "--native", "/opt/models/Compact.gguf",
            "--mmap-experts",
            "--expert-cache", "64",
            "--spec", "2",
            "--max-context", "262144",
            "--vision"
        ],
        "user_args": ["--vram-reserve-mib", "0"]
    })
}

fn glimmer_base() -> Value {
    json!({
        "arch": "muse-glimmer",
        "drafting": "off",
        "args": ["--model", "/opt/g.gguf", "--ctx", "131072", "--kv", "auto", "--parallel", "1"]
    })
}

fn flag_values(args: &[String], flag: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if a == flag && i + 1 < args.len() {
            out.push(args[i + 1].clone());
        }
    }
    out
}

#[test]
fn derive_preserves_args_sidecars_and_applies_user_args_overrides() {
    let base = qwen4_base();
    let before = serde_json::to_string(&base).expect("serialize base");
    let mut env = std::collections::BTreeMap::new();
    env.insert("STRATA_KV_GROW".to_string(), "1".to_string());
    let opts = StrataOptions {
        kv: Some("q4_0".to_string()),
        drafting: StrataDrafting::Mtp,
        draft_tokens: Some(4),
        disable_drafting: false,
        expert_cache: Some(96),
        kv_resident: Some(20480),
        prompt_cache: Some(4),
        conversation_cache_mib: Some(512),
        env,
    };
    let out = derive_run_config(&base, &opts, 65536, Path::new("/tmp/run-50001.log"))
        .expect("valid derive");
    assert_eq!(
        serde_json::to_string(&base).expect("base again"),
        before,
        "input base mutated"
    );

    assert_eq!(out["args"], base["args"], "base args must be kept verbatim");
    assert_eq!(out["qwen4_mtp"], base["qwen4_mtp"]);
    assert_eq!(out["vision"], base["vision"]);
    assert_eq!(out["tokenizer"], base["tokenizer"]);
    assert_eq!(out["log"], "/tmp/run-50001.log");

    let ua: Vec<String> = out["user_args"]
        .as_array()
        .expect("user_args array")
        .iter()
        .map(|v| v.as_str().expect("string user_arg").to_string())
        .collect();
    assert_eq!(flag_values(&ua, "--kv"), vec!["q4_0"]);
    assert_eq!(flag_values(&ua, "--max-context"), vec!["65536"]);
    assert_eq!(flag_values(&ua, "--spec"), vec!["4"]);
    assert_eq!(flag_values(&ua, "--expert-cache"), vec!["96"]);
    assert_eq!(flag_values(&ua, "--kv-resident"), vec!["20480"]);
    assert_eq!(flag_values(&ua, "--prompt-cache"), vec!["4"]);
    assert_eq!(flag_values(&ua, "--conversation-cache-mib"), vec!["512"]);
    assert_eq!(
        flag_values(&ua, "--vram-reserve-mib"),
        vec!["0"],
        "existing user_args preserved"
    );

    assert_eq!(out["drafting"], "mtp");
    assert_eq!(out["qwen4_mtp_mode"], "on");
    assert_eq!(out["mtp"], true);
    assert_eq!(out["env"]["STRATA_KEEP"], "7");
    assert_eq!(out["env"]["STRATA_KV_GROW"], "1");
}

#[test]
fn derive_uses_ctx_flag_for_glimmer_and_skips_qwen4_keys() {
    let base = glimmer_base();
    let opts = StrataOptions {
        kv: Some("int8".to_string()),
        draft_tokens: Some(3),
        ..StrataOptions::default()
    };
    let out =
        derive_run_config(&base, &opts, 32768, Path::new("/tmp/g.log")).expect("derive glimmer");
    let ua: Vec<String> = out["user_args"]
        .as_array()
        .expect("user_args")
        .iter()
        .map(|v| v.as_str().expect("str").to_string())
        .collect();
    assert_eq!(flag_values(&ua, "--ctx"), vec!["32768"]);
    assert!(
        flag_values(&ua, "--max-context").is_empty(),
        "must not add --max-context to --ctx family"
    );
    assert_eq!(flag_values(&ua, "--kv"), vec!["int8"]);
    assert!(
        out.get("qwen4_mtp_mode").is_none(),
        "non-Qwen4 must not gain qwen4_mtp_mode"
    );
    assert_eq!(out["drafting"], "mtp");
}

#[test]
fn merge_user_args_groups_preserve_multi_value_and_replace_whole_groups() {
    let base: Vec<String> = [
        "--kv",
        "int8",
        "--control-vector-layer-range",
        "4",
        "44",
        "--mmap-experts",
        "--kv",
        "q4_0",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let over: Vec<String> = ["--kv", "fp16", "--spec", "4"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let merged = merge_user_args(&base, &over);
    assert_eq!(
        merged,
        vec![
            "--control-vector-layer-range", "4", "44", "--mmap-experts",
            "--kv", "fp16", "--spec", "4"
        ],
        "all groups of --kv removed (values not orphaned), multi-value group kept, kept before overrides"
    );
}

#[test]
fn derive_drafting_off_and_no_override_default_distinction() {
    let base = qwen4_base();
    let off_opts = StrataOptions {
        disable_drafting: true,
        draft_tokens: Some(4),
        ..StrataOptions::default()
    };
    let off =
        derive_run_config(&base, &off_opts, 262144, Path::new("/tmp/off.log")).expect("off derive");
    assert_eq!(off["mtp"], false);
    assert_eq!(off["drafting"], "off");
    assert_eq!(off["qwen4_mtp_mode"], "off");
    let off_ua: Vec<String> = off["user_args"]
        .as_array()
        .expect("ua")
        .iter()
        .filter_map(|v| v.as_str())
        .map(str::to_string)
        .collect();
    assert!(
        flag_values(&off_ua, "--spec").is_empty(),
        "disable_drafting must not add --spec"
    );

    let keep = derive_run_config(
        &base,
        &StrataOptions::default(),
        262144,
        Path::new("/tmp/keep.log"),
    )
    .expect("default derive");
    assert_eq!(keep["drafting"], base["drafting"]);
    assert_eq!(keep.get("mtp"), base.get("mtp"));
    let keep_ua: Vec<String> = keep["user_args"]
        .as_array()
        .expect("ua")
        .iter()
        .filter_map(|v| v.as_str())
        .map(str::to_string)
        .collect();
    assert!(
        flag_values(&keep_ua, "--spec").is_empty(),
        "default derive adds no --spec"
    );
}

#[test]
fn validation_rejects_unsupported_kv_kv_resident_and_env_keys() {
    for good in ["fp16", "int8", "q4_0", "k8v4", "auto"] {
        assert!(
            derive_run_config(
                &qwen4_base(),
                &StrataOptions {
                    kv: Some(good.to_string()),
                    ..StrataOptions::default()
                },
                8192,
                Path::new("/tmp/l.log")
            )
            .is_ok(),
            "KV {good} should be accepted"
        );
    }
    for bad in ["fp8", "int4", "bogus", ""] {
        let err = derive_run_config(
            &qwen4_base(),
            &StrataOptions {
                kv: Some(bad.to_string()),
                ..StrataOptions::default()
            },
            8192,
            Path::new("/tmp/l.log"),
        );
        assert!(
            matches!(err, Err(tessari_chat_core::Error::Validation(_))),
            "KV {bad:?} must be refused"
        );
    }
    assert!(matches!(
        derive_run_config(
            &qwen4_base(),
            &StrataOptions {
                kv_resident: Some(128),
                ..StrataOptions::default()
            },
            8192,
            Path::new("/tmp/l.log")
        ),
        Err(tessari_chat_core::Error::Validation(_))
    ));
    assert!(derive_run_config(
        &qwen4_base(),
        &StrataOptions {
            kv_resident: Some(0),
            ..StrataOptions::default()
        },
        8192,
        Path::new("/tmp/l.log")
    )
    .is_ok());

    let mut env = std::collections::BTreeMap::new();
    env.insert("lower-case-key".to_string(), "1".to_string());
    assert!(matches!(
        derive_run_config(
            &qwen4_base(),
            &StrataOptions {
                env,
                ..StrataOptions::default()
            },
            8192,
            Path::new("/tmp/l.log")
        ),
        Err(tessari_chat_core::Error::Validation(_))
    ));

    // Public constructor StrataOptions::validate path shares the KV whitelist and kv_resident bounds.
    let mk = |o: StrataOptions| {
        StrataEngine::new(
            tessari_chat_types::EngineId::new("strata"),
            "/usr/bin/strata",
            "m",
            47932,
            8192,
            o,
        )
    };
    assert!(mk(StrataOptions {
        kv: Some("fp8".to_string()),
        ..StrataOptions::default()
    })
    .is_err());
    assert!(mk(StrataOptions {
        kv_resident: Some(100),
        ..StrataOptions::default()
    })
    .is_err());
    assert!(mk(StrataOptions {
        kv: Some("k8v4".to_string()),
        kv_resident: Some(20480),
        ..StrataOptions::default()
    })
    .is_ok());
}

#[test]
fn qwen4_detection_and_context_and_override_detection_helpers() {
    assert!(is_qwen4_config(&qwen4_base()));
    assert!(!is_qwen4_config(&glimmer_base()));
    assert_eq!(base_context_tokens(&qwen4_base()), Some(262144));
    assert_eq!(base_context_tokens(&glimmer_base()), Some(131072));
    assert_eq!(base_context_tokens(&json!({"args": []})), None);

    let base_ctx = base_context_tokens(&qwen4_base());
    assert!(!has_non_default_overrides(
        &StrataOptions::default(),
        262144,
        base_ctx
    ));
    assert!(has_non_default_overrides(
        &StrataOptions::default(),
        65536,
        base_ctx
    ));
    assert!(has_non_default_overrides(
        &StrataOptions {
            kv: Some("q4_0".to_string()),
            ..StrataOptions::default()
        },
        262144,
        base_ctx
    ));
}
