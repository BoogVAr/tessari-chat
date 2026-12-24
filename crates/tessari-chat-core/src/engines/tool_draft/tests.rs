use super::*;

#[test]
fn utf8_body_bytes_and_lines_count_unescaped_text() {
    let mut draft = ToolDraft::new("call_1");
    draft.set_name("write");
    draft.add(r#"{"file_path":"out/привет.txt","content":"При"#);
    draft.add(r#"вет\n\"мир\""#);
    draft.add(r#""}"#);
    assert_eq!(draft.target(), "out/привет.txt");
    assert_eq!(draft.bytes(), 21, "UTF-8 unescaped body byte count");
    assert_eq!(draft.lines(), 2, "line count of unescaped body");
    assert!(
        draft.preview(100).contains("Привет"),
        "preview: {}",
        draft.preview(100)
    );
}

#[test]
fn unicode_escape_split_across_chunks_unescapes_once() {
    // Expected string built directly from Rust char literals (independent of our escape FSM).
    let expected: String = format!("A{}1{}Z", '\u{0410}', '\u{1F600}');
    assert_eq!(expected, "AА1😀Z", "control: expected literal sanity check");

    let mut draft = ToolDraft::new("c2");
    draft.set_name("write");
    // Split inside Cyrillic escape (`\u04` | `10`), then split surrogate pair escape across 3 chunks.
    draft.add(r#"{"file_path":"a.txt","content":"A\u04"#);
    draft.add(r#"101\uD83D"#);
    draft.add(r#"\uDE00Z"}"#);
    let expected_bytes = u64::try_from(expected.len()).expect("small len");
    assert_eq!(
        draft.bytes(),
        expected_bytes,
        "matches serde_json unescaped UTF-8 byte count"
    );
    assert_eq!(draft.lines(), 1);
    assert_eq!(draft.preview(100), expected);
}

#[test]
fn target_split_across_chunks_and_line_count_empty_cases() {
    let mut d0 = ToolDraft::new("c");
    assert_eq!(d0.bytes(), 0);
    assert_eq!(d0.lines(), 0);
    d0.add(r#"{"file_pa"#);
    d0.add(r#"th":"src/main.rs","content":"a\n"#);
    assert_eq!(d0.target(), "src/main.rs");
    assert_eq!(d0.bytes(), 2);
    assert_eq!(d0.lines(), 1, "trailing newline means one content line");
}

#[test]
fn tail_lines_filters_blank_lines_and_caps_at_three_lines_of_160_chars() {
    let mut d = ToolDraft::new("c");
    let body = "First meaningful line of code here\n\n   \nSecond line with alpha beta gamma\nThird line with words delta epsilon\nFourth final line with words omega sigma";
    let json_body: String = body
        .chars()
        .flat_map(|c| match c {
            '\n' => "\\n".chars().collect::<Vec<_>>(),
            '"' => "\\\"".chars().collect(),
            other => vec![other],
        })
        .collect();
    d.add(&format!(
        "{{\"file_path\":\"f.rs\",\"content\":\"{json_body}\"}}"
    ));
    let tail = d.tail_lines(3);
    assert_eq!(tail.len(), 3, "expected 3 non-blank tail lines: {tail:?}");
    assert!(tail[0].starts_with("Second line"), "{tail:?}");
    assert!(tail[2].starts_with("Fourth final"), "{tail:?}");

    let mut short = ToolDraft::new("s");
    short.add(r#"{"file_path":"f","content":"ok"}"#);
    assert!(
        short.tail_lines(3).is_empty(),
        "short non-wordy tail filtered"
    );

    let mut rus = ToolDraft::new("r");
    rus.add(r#"{"file_path":"f","content":"Привет мир это проверка хвоста записи файла"}"#);
    assert_eq!(
        rus.tail_lines(3).len(),
        1,
        "Cyrillic wordy tail accepted: {:?}",
        rus.tail_lines(3)
    );
}

#[test]
fn memory_is_bounded_after_large_streamed_body() {
    let mut d = ToolDraft::new("big");
    d.set_name("write");
    d.add(r#"{"file_path":"big.txt","content":""#);
    let chunk = "some ordinary source code line with words and symbols 1234567890\\n";
    for _ in 0..2_000 {
        d.add(chunk);
    }
    d.add(r#""}"#);
    assert!(d.bytes() > 100_000, "streamed bytes counted");
    assert!(
        d.retained_bytes() < 12_000,
        "bounded memory: retained {}",
        d.retained_bytes()
    );
    assert!(d.tail_lines(3).len() <= 3);
}

#[test]
fn draft_size_labels_match_strata_thresholds() {
    assert_eq!(format_draft_size(0), "0 KB");
    assert_eq!(format_draft_size(99), "99 B");
    assert_eq!(format_draft_size(1500), "1.5 KB");
    assert_eq!(format_draft_size(18_400), "18 KB");
    assert_eq!(format_draft_size(12_500), "13 KB");
}
