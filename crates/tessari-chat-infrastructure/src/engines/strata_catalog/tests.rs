use super::*;

fn sample_json() -> &'static str {
    r#"{
      "models": [
        {"family":"qwen4-35b-a3b","family_title":"Qwen Qwen4-35B-A3B","model":"Compact","about":"smallest build for limited memory","download_bytes":28051256304,"ram_needed_gb":27.0,"on_this_pc":"fits","installed":true},
        {"family":"qwen4-35b-a3b","family_title":"Qwen Qwen4-35B-A3B","model":"Balanced","about":"middle build","download_bytes":37658309616,"ram_needed_gb":37.0,"on_this_pc":"may run slower","installed":false},
        {"family":"glimmer","family_title":"Meta Muse-Glimmer 1.5 30B","model":"GSQ-RCO-IQ3_S","about":"balanced size","download_bytes":17100000000,"ram_needed_gb":null,"on_this_pc":"fits","installed":false}
      ]
    }"#
}

#[test]
fn catalog_parses_exact_bytes_and_preserves_order() {
    let items = parse_strata_catalog(sample_json()).expect("valid catalog json");
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].model, "Compact");
    assert_eq!(items[0].family, "qwen4-35b-a3b");
    assert_eq!(items[0].family_title, "Qwen Qwen4-35B-A3B");
    assert_eq!(items[0].download_bytes, 28_051_256_304);
    assert_eq!(items[0].ram_needed_gb, Some(27.0));
    assert_eq!(items[0].on_this_pc, "fits");
    assert!(items[0].installed);
    assert_eq!(items[2].ram_needed_gb, None);
    assert!(parse_strata_catalog("not json").is_err());
}

#[test]
fn catalog_search_matches_family_title_model_and_about_case_insensitively() {
    let items = parse_strata_catalog(sample_json()).expect("valid");
    assert_eq!(filter_strata_catalog(&items, "").len(), 3);
    assert_eq!(filter_strata_catalog(&items, "   ").len(), 3);
    let compact = filter_strata_catalog(&items, "compact");
    assert_eq!(compact.len(), 1);
    assert_eq!(compact[0].model, "Compact");
    assert_eq!(filter_strata_catalog(&items, "GLIMMER").len(), 1);
    assert_eq!(filter_strata_catalog(&items, "middle build").len(), 1);
    assert_eq!(filter_strata_catalog(&items, "nonexistent-xyz").len(), 0);
}

#[test]
fn installed_disk_bytes_map_parses_and_skips_zero_entries() {
    let json = r#"{"models":[{"model":"qwen4-35b-a3b-compact","disk_bytes":17846456268},{"model":"glimmer-gsq-rco-iq3_s","disk_bytes":17143326240},{"model":"incomplete","disk_bytes":0}]}"#;
    let map = parse_strata_installed_disk_bytes(json);
    assert_eq!(map.get("qwen4-35b-a3b-compact"), Some(&17_846_456_268));
    assert_eq!(map.get("glimmer-gsq-rco-iq3_s"), Some(&17_143_326_240));
    assert_eq!(map.get("incomplete"), None);
    assert!(parse_strata_installed_disk_bytes("{}").is_empty());
}

#[test]
fn safe_model_folder_name_blocks_traversal_and_separators() {
    assert_eq!(
        safe_model_folder_name("qwen4-35b-a3b-compact"),
        "qwen4-35b-a3b-compact"
    );
    assert_eq!(safe_model_folder_name("My Model: v2"), "My-Model--v2");
    let bad = safe_model_folder_name("../a/b");
    assert!(!bad.contains('/') && !bad.contains('\\'));
    assert!(!bad.starts_with('.'));
    assert!(!bad.contains(".."));
    assert_eq!(safe_model_folder_name(""), "model");
}

#[test]
fn fallback_config_size_deduplicates_files_and_sums_pack_dir() {
    let root = std::env::temp_dir().join(format!("w-mt-size-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let model_dir = root.join("models/qwen4-35b-a3b");
    let pack_dir = root.join("packs/p");
    std::fs::create_dir_all(&model_dir).expect("mkdir model");
    std::fs::create_dir_all(&pack_dir).expect("mkdir pack");
    let weight = model_dir.join("w.strata");
    std::fs::write(&weight, [0u8; 100]).expect("write weight");
    std::fs::write(pack_dir.join("pack.bin"), [0u8; 50]).expect("write pack");
    std::fs::write(pack_dir.join("notes.txt"), [0u8; 30]).expect("write note");
    let config = serde_json::json!({
        "args": [
            "--native", weight.to_string_lossy(),
            "--pack", pack_dir.to_string_lossy(),
            "--extra-copy-of-weights", weight.to_string_lossy(),
            "--label", "Compact"
        ]
    })
    .to_string();
    let total = fallback_config_size_bytes(&config);
    // Only model/weight/pack binaries counted (pack.bin included once or twice? dedup once = 100 + 50 + 30 notes?).
    // Exact expected: weight 100 once + pack_dir regular files (50 + 30) = 180.
    assert_eq!(
        total, 180,
        "weight counted once despite 2 args entries, pack dir files summed once"
    );
    let _ = std::fs::remove_dir_all(&root);
}
