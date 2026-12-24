//! B5 `load_workspace_dependencies` tests against real host Python environment.

use std::path::Path;

use super::{execute_tool, is_read_only, tool_specs};

#[test]
fn ws_deps_schema_flags_and_real_python_environment_json() {
    let spec = tool_specs()
        .into_iter()
        .find(|s| s.name == "load_workspace_dependencies")
        .expect("load_workspace_dependencies offered");
    assert_eq!(
        spec.parameters_json,
        "{\"type\":\"object\",\"properties\":{}}"
    );
    assert_eq!(
        spec.description,
        "Get absolute paths to bundled Python and library directories, plus bundled Python distribution versions. Node.js and pnpm paths are included when the payload provides them. Python includes numpy, pandas, python-docx, python-pptx, openpyxl, Pillow, lxml, and XlsxWriter. Use these libraries for Office files unless the user or workspace instructions select another environment. When Node.js and pnpm paths are returned, run pnpm with that Node executable and pnpm script path. This does not change PATH or package-manager settings."
    );
    assert!(is_read_only("load_workspace_dependencies"));

    let ws = std::env::temp_dir();
    let out = execute_tool(
        "load_workspace_dependencies",
        "{}",
        Some(ws.to_str().expect("utf8 tmp")),
    )
    .expect("workspace dependencies ok");
    assert!(
        out.contains("\n  \"python\": ") && out.contains("\n  \"pythonPackages\": "),
        "2-space JSON.stringify style output: {out}"
    );
    let value: serde_json::Value = serde_json::from_str(&out).expect("valid json output");
    let py = value["python"].as_str().expect("python string");
    assert!(Path::new(py).is_file(), "python binary exists: {py}");
    let pkgs = value["pythonPackages"]
        .as_str()
        .expect("pythonPackages string");
    assert!(Path::new(pkgs).is_dir(), "site-packages dir exists: {pkgs}");
    assert!(
        pkgs.ends_with("site-packages"),
        "pythonPackages points to site-packages: {pkgs}"
    );
    let dist = value["pythonDistributions"]
        .as_object()
        .expect("pythonDistributions object");
    assert!(!dist.is_empty(), "real dist-info distributions listed");
    for (name, ver) in dist {
        assert!(!name.is_empty() && ver.as_str().is_some_and(|s| !s.is_empty()));
    }
    if Path::new("/Applications/Strata.app/Contents/Resources/control/python/bin/python3").is_file()
    {
        assert_eq!(
            py,
            "/Applications/Strata.app/Contents/Resources/control/python/bin/python3"
        );
        assert!(
            dist.get("numpy").is_some(),
            "Strata numpy distribution recorded"
        );
    }
}
