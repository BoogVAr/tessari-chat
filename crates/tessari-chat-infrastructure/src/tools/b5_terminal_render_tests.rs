//! B5 pure terminal render and paging math tests (exact dsh formats).

use super::terminal_types::{
    bound_terminal_text, read_page, render_list, render_read, render_send, render_spawn,
    signal_number, SessionStatus, TermSummary, MAX_READ_BYTES, MAX_RESULT_BYTES,
    TERMINAL_PROMPT_SECTION,
};

#[test]
fn terminal_pure_renders_and_paging_math_match_dsh() {
    assert_eq!(
        TERMINAL_PROMPT_SECTION,
        "Use a terminal session only when work needs persistent terminal state or interactive stdin; prefer shell/read/write/edit for bounded one-shot operations. Track every terminal session id and close sessions that no longer matter. An inferred_idle or timeout result does not prove the foreground command exited."
    );
    assert_eq!(
        render_spawn("pty-1", None, "shell", "", MAX_RESULT_BYTES),
        "started terminal session pty-1 [type: shell]\n(no startup output)"
    );
    assert_eq!(
        render_spawn("pty-2", Some("gdb"), "shell", "ready\n", MAX_RESULT_BYTES),
        "started terminal session pty-2 (gdb) [type: shell]\nready\n"
    );
    assert_eq!(
        render_send(
            "(no new output)",
            "timeout",
            &SessionStatus::Running,
            false,
            MAX_RESULT_BYTES,
        ),
        "(no new output)\n[wait: timeout]\n[session: running]"
    );
    assert_eq!(
        render_send(
            "bye",
            "session_exit",
            &SessionStatus::Exited {
                code: None,
                signal: Some("SIGTERM".to_string())
            },
            false,
            MAX_RESULT_BYTES,
        ),
        "bye\n[wait: session_exit]\n[session: exited code=null signal=SIGTERM]"
    );
    assert_eq!(
        render_read("", 4, 4, 4, false, MAX_RESULT_BYTES),
        "(no retained output)\n[lines: 4-4 of 4]"
    );
    assert_eq!(render_list(&[], MAX_RESULT_BYTES), "(no terminal sessions)");
    let rows = vec![
        TermSummary {
            session_id: "pty-1".to_string(),
            name: Some("main".to_string()),
            kind: "shell".to_string(),
            status: SessionStatus::Running,
            pid: Some(321),
        },
        TermSummary {
            session_id: "pty-2".to_string(),
            name: None,
            kind: "shell".to_string(),
            status: SessionStatus::Exited {
                code: Some(1),
                signal: None,
            },
            pid: None,
        },
    ];
    assert_eq!(
        render_list(&rows, MAX_RESULT_BYTES),
        "pty-1 (main) [shell] running pid=321\npty-2 [shell] exited code=1 signal=null"
    );

    let page = read_page(
        "l1\nl2\nl3\nl4",
        Some(1.0),
        Some(2.0),
        false,
        MAX_READ_BYTES,
    )
    .expect("page ok");
    assert_eq!(page.text, "l2\nl3");
    assert_eq!(
        (page.total_lines, page.line_begin, page.line_end),
        (4, 1, 3)
    );
    let beyond =
        read_page("l1\nl2", Some(10.0), None, false, MAX_READ_BYTES).expect("beyond page ok");
    assert_eq!(beyond.text, "");
    assert_eq!(
        (beyond.total_lines, beyond.line_begin, beyond.line_end),
        (2, 10, 10)
    );
    assert_eq!(
        read_page("x", Some(1.5), None, false, MAX_READ_BYTES)
            .expect_err("fractional offset refused"),
        "PTY read offset must be a non-negative safe integer"
    );
    assert_eq!(
        read_page("x", None, Some(0.0), false, MAX_READ_BYTES).expect_err("zero count refused"),
        "PTY read count must be a positive safe integer"
    );

    let input = "\u{0430}".repeat(25);
    let expected = format!("{}\n[output truncated]", "\u{0430}".repeat(10));
    assert_eq!(input.len(), 50);
    let utf8_cut = bound_terminal_text(&input, 40);
    assert_eq!(
        utf8_cut, expected,
        "head cut stops at 20 UTF-8 bytes (10 chars) rather than splitting a 2-byte char"
    );
    assert_eq!(signal_number("SIGINT"), Some(2));
    assert_eq!(signal_number("SIGUSR1"), None);
}
