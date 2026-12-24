//! B5 `str_replace_editor` contract tests through real tool dispatch.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::execute_tool;

static SEQ: AtomicU32 = AtomicU32::new(1);

struct TempWs(PathBuf);

impl TempWs {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let raw = std::env::temp_dir().join(format!("b5-sre-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&raw).expect("create temp workspace");
        Self(raw.canonicalize().expect("canonical temp workspace"))
    }

    fn wd(&self) -> &str {
        self.0.to_str().expect("utf8 workspace path")
    }
}

impl Drop for TempWs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(tool: &str, args: &serde_json::Value, wd: &str) -> Result<String, String> {
    execute_tool(tool, &args.to_string(), Some(wd))
}

#[test]
fn sre_view_file_line_numbers_ranges_and_exact_errors() {
    let ws = TempWs::new("view");
    let file = ws.0.join("note.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\ndelta").expect("write note");
    let path = file.to_str().expect("utf8 path").to_string();

    let full = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":path}),
        ws.wd(),
    )
    .expect("view ok");
    assert_eq!(
        full,
        format!(
            "Here's the content of {path} with line numbers (which has a total of 4 lines):\n     1  alpha\n     2  beta\n     3  gamma\n     4  delta\n"
        )
    );

    let ranged = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":path,"view_range":[2,-1]}),
        ws.wd(),
    )
    .expect("view range ok");
    assert_eq!(
        ranged,
        format!(
            "Here's the content of {path} with line numbers (which has a total of 4 lines) with view_range=[2, -1]:\n     2  beta\n     3  gamma\n     4  delta\n"
        )
    );

    let bad_len = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":path,"view_range":[1]}),
        ws.wd(),
    )
    .expect_err("view_range [1] refused");
    assert_eq!(
        bad_len,
        "Invalid `view_range`. It should be a list of two integers."
    );

    let bad_first = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":path,"view_range":[0,2]}),
        ws.wd(),
    )
    .expect_err("view_range 0 refused");
    assert_eq!(
        bad_first,
        "Invalid `view_range`: [0, 2]. Its first element `0` should be within the range of lines of the file: [1, 4]"
    );

    let bad_second = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":path,"view_range":[1,9]}),
        ws.wd(),
    )
    .expect_err("view_range > N refused");
    assert_eq!(
        bad_second,
        "Invalid `view_range`: [1, 9]. Its second element `9` should be smaller than the number of lines in the file: `4`"
    );

    let inverted = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":path,"view_range":[3,2]}),
        ws.wd(),
    )
    .expect_err("inverted view_range refused");
    assert_eq!(
        inverted,
        "Invalid `view_range`: [3, 2]. Its second element `2` should be larger or equal than its first `3`"
    );

    let rel = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":"note.txt"}),
        ws.wd(),
    )
    .expect_err("relative path refused");
    assert_eq!(
        rel,
        "The path note.txt is not an absolute path, it should start with `/`. Maybe you meant /note.txt?"
    );

    let missing_str = format!("{}/missing.txt", ws.wd());
    let missing = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":missing_str}),
        ws.wd(),
    )
    .expect_err("missing file refused");
    assert_eq!(
        missing,
        format!("The path {missing_str} does not exist. Please provide a valid path.")
    );

    let outside = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":"/etc/hosts"}),
        ws.wd(),
    )
    .expect_err("outside workspace refused");
    assert!(
        outside.contains("path escapes the working directory") || outside.contains("sandbox"),
        "outside path confined by sandbox: {outside}"
    );
}

#[test]
fn sre_view_directory_listing_rules_and_max_output_truncation() {
    let ws = TempWs::new("dir");
    std::fs::create_dir_all(ws.0.join("sub/inner")).expect("mkdir sub");
    std::fs::create_dir_all(ws.0.join("node_modules/pkg")).expect("mkdir nm");
    std::fs::create_dir_all(ws.0.join("__pycache__")).expect("mkdir pycache");
    std::fs::write(ws.0.join(".hidden"), "h").expect("write hidden");
    std::fs::write(ws.0.join("sub/a.txt"), "a").expect("write a");
    std::fs::write(ws.0.join("sub/inner/b.txt"), "b").expect("write deep");
    std::fs::write(ws.0.join("top.rs"), "fn main() {}").expect("write top");

    let dir_path = ws.0.to_str().expect("utf8").to_string();
    let out = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":dir_path}),
        ws.wd(),
    )
    .expect("dir view ok");
    let header = format!(
        "Here're the files and directories up to 2 levels deep in {dir_path}, excluding hidden items, node_modules, and Python cache directories:\n"
    );
    assert!(out.starts_with(&header), "directory header exact: {out}");
    assert!(out.contains(&format!("d\t{dir_path}")), "root row present");
    assert!(
        out.contains(&format!("f\t{}/sub/a.txt", ws.wd())),
        "depth-2 file listed"
    );
    assert!(
        out.contains(&format!("d\t{}/sub", ws.wd())),
        "depth-1 dir listed"
    );
    assert!(!out.contains(".hidden"), "dot files excluded");
    let rows: Vec<&str> = out.lines().filter(|l| l.contains('\t')).collect();
    assert!(
        !rows.iter().any(|r| r.contains("node_modules")),
        "node_modules rows excluded"
    );
    assert!(
        !rows.iter().any(|r| r.contains("__pycache__")),
        "__pycache__ rows excluded"
    );
    assert!(!out.contains("b.txt"), "depth-3 content not descended into");

    let vr_err = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":dir_path,"view_range":[1,2]}),
        ws.wd(),
    )
    .expect_err("view_range on dir refused");
    assert_eq!(
        vr_err,
        "The `view_range` parameter is not allowed when `path` points to a directory."
    );

    let big = ws.0.join("big.txt");
    std::fs::write(&big, "x".repeat(17_500)).expect("write big");
    let big_out = run(
        "str_replace_editor",
        &serde_json::json!({"command":"view","path":big}),
        ws.wd(),
    )
    .expect("big view ok");
    assert!(
        big_out.ends_with("<response clipped><NOTE>To save on context only part of this file has been shown to you. You should retry this tool after you have searched inside the file with `grep -n` in order to find the line numbers of what you are looking for.</NOTE>"),
        "truncation marker appended exactly: tail={}",
        &big_out[big_out.len().saturating_sub(60)..]
    );
    assert!(big_out.chars().count() < 16_300, "clipped output bounded");
}

#[test]
fn sre_create_replace_insert_exact_order_and_messages() {
    let ws = TempWs::new("crud");
    let target = ws.0.join("code.py");
    let p = target.to_str().expect("utf8").to_string();

    let created = run(
        "str_replace_editor",
        &serde_json::json!({"command":"create","path":p,"file_text":"aa\nbb\naa"}),
        ws.wd(),
    )
    .expect("create ok");
    assert_eq!(created, format!("New file created successfully at: {p}"));

    let dup = run(
        "str_replace_editor",
        &serde_json::json!({"command":"create","path":p,"file_text":"other"}),
        ws.wd(),
    )
    .expect_err("create existing refused");
    assert_eq!(
        dup,
        format!("File already exists at: {p}. Cannot overwrite files using command `create`.")
    );

    let no_text = run(
        "str_replace_editor",
        &serde_json::json!({"command":"create","path":format!("{}/nope.py", ws.wd())}),
        ws.wd(),
    )
    .expect_err("create without file_text refused");
    assert_eq!(
        no_text,
        "Parameter `file_text` is required for command: create"
    );

    let null_new = run(
        "str_replace_editor",
        &serde_json::json!({"command":"str_replace","path":p,"old_str":"aa","new_str":null}),
        ws.wd(),
    )
    .expect_err("new_str null refused on str_replace");
    assert_eq!(
        null_new,
        "Parameter `new_str` must be omitted or contain a string for command: str_replace"
    );

    let multi = run(
        "str_replace_editor",
        &serde_json::json!({"command":"str_replace","path":p,"old_str":"aa","new_str":"zz"}),
        ws.wd(),
    )
    .expect_err("ambiguous replace refused");
    assert_eq!(
        multi,
        "No replacement was performed. Multiple occurrences of old_str `aa` in lines [1, 3]. Please ensure it is unique"
    );

    let missing_old = run(
        "str_replace_editor",
        &serde_json::json!({"command":"str_replace","path":p,"old_str":"nope","new_str":"x"}),
        ws.wd(),
    )
    .expect_err("unmatched old_str refused");
    assert_eq!(
        missing_old,
        format!("No replacement was performed, old_str `nope` did not appear verbatim in {p}.")
    );

    let replaced = run(
        "str_replace_editor",
        &serde_json::json!({"command":"str_replace","path":p,"old_str":"bb","new_str":"cc\ndd"}),
        ws.wd(),
    )
    .expect("unique replace ok");
    assert_eq!(
        replaced,
        format!("The file {p} has been edited successfully.")
    );
    assert_eq!(
        std::fs::read_to_string(&target).expect("read after replace"),
        "aa\ncc\ndd\naa"
    );

    let deleted = run(
        "str_replace_editor",
        &serde_json::json!({"command":"str_replace","path":p,"old_str":"cc\ndd\n"}),
        ws.wd(),
    )
    .expect("omitted new_str deletes match");
    assert_eq!(
        deleted,
        format!("The file {p} has been edited successfully.")
    );
    assert_eq!(
        std::fs::read_to_string(&target).expect("read after delete"),
        "aa\naa"
    );

    let bad_insert = run(
        "str_replace_editor",
        &serde_json::json!({"command":"insert","path":p,"insert_line":9,"new_str":"x"}),
        ws.wd(),
    )
    .expect_err("insert out of range refused");
    assert_eq!(
        bad_insert,
        "Invalid `insert_line` parameter: 9. It should be within the range of lines of the file: [0, 2]"
    );

    let ins = run(
        "str_replace_editor",
        &serde_json::json!({"command":"insert","path":p,"insert_line":1,"new_str":"MID1\nMID2"}),
        ws.wd(),
    )
    .expect("insert ok");
    assert_eq!(ins, format!("The file {p} has been edited successfully."));
    assert_eq!(
        std::fs::read_to_string(&target).expect("read after insert"),
        "aa\nMID1\nMID2\naa"
    );

    let ins0 = run(
        "str_replace_editor",
        &serde_json::json!({"command":"insert","path":p,"insert_line":0,"new_str":"TOP"}),
        ws.wd(),
    )
    .expect("insert 0 ok");
    assert_eq!(ins0, format!("The file {p} has been edited successfully."));
    assert_eq!(
        std::fs::read_to_string(&target).expect("read after insert 0"),
        "TOP\naa\nMID1\nMID2\naa"
    );

    let dir_replace = run(
        "str_replace_editor",
        &serde_json::json!({"command":"str_replace","path":ws.wd(),"old_str":"a","new_str":"b"}),
        ws.wd(),
    )
    .expect_err("str_replace on dir refused");
    assert_eq!(
        dir_replace,
        format!(
            "The path {} is a directory and only the `view` command can be used on directories",
            ws.wd()
        )
    );
}
