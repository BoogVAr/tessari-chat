// Inline tests moved verbatim from store.rs.

use super::parse_todo_tasks;

#[test]
fn parses_task_checklist_arguments() {
    let tasks = parse_todo_tasks(
        r#"{"tasks":[{"content":"scan folder","status":"done"},{"content":"write summary","status":"pending"}]}"#,
    );
    assert_eq!(tasks.len(), 2);
    assert!(tasks[0].done);
    assert!(!tasks[1].done);
    assert_eq!(tasks[1].content, "write summary");
    assert!(parse_todo_tasks("not json").is_empty());
    assert!(parse_todo_tasks(r#"{"tasks":"nope"}"#).is_empty());
    assert!(parse_todo_tasks(r#"{"tasks":"nope"}"#).is_empty());
}

#[test]
fn parses_dsh_todos_completed_in_progress_pending_statuses() {
    let tasks = parse_todo_tasks(
        r#"{"todos":[{"content":"scan","status":"completed"},{"content":"build","status":"in_progress"},{"content":"test","status":"pending"}]}"#,
    );
    assert_eq!(tasks.len(), 3);
    assert!(tasks[0].done, "completed maps to done=true");
    assert!(!tasks[1].done, "in_progress maps to done=false");
    assert!(!tasks[2].done, "pending maps to done=false");
    assert_eq!(tasks[1].content, "build");
}
