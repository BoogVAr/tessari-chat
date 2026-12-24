//! `ask_user_question` faithful dsh legacy contract (Strata default `tool-ask-user` mode).

use serde::Serialize;
use serde_json::Value;

use super::args_validate::validate_tool_args;

pub const ASK_USER_DESCRIPTION: &str = "Ask the user a concise question when you need confirmation, a choice, or missing information before proceeding.";
pub const EMPTY_QUESTIONS_MESSAGE: &str = "ask_user_question requires at least one question";
pub const ASK_USER_ABORTED_MESSAGE: &str = "ask_user_question was aborted before the user answered";
pub const NO_PROVIDER_MESSAGE: &str = "no user-questions answerer accepted the request";

/// Property walk order for question items and option items (`options` labels last).
const ITEM_ORDER: &[&str] = &[
    "id",
    "question",
    "header",
    "options",
    "multi_select",
    "label",
    "description",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskOption {
    pub label: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskQuestion {
    pub id: String,
    pub question: String,
    pub header: Option<String>,
    pub options: Vec<AskOption>,
    pub multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskAnswer {
    pub id: String,
    pub selected: Vec<String>,
    pub custom: Option<String>,
}

fn json_str(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

/// Builds a JSON object preserving the exact given key order (values are raw JSON).
fn obj(entries: &[(&str, &str)]) -> String {
    let mut out = String::from("{");
    for (i, (key, value)) in entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(key);
        out.push_str("\":");
        out.push_str(value);
    }
    out.push('}');
    out
}

fn str_prop(description: &str) -> String {
    obj(&[
        ("type", "\"string\""),
        ("description", &json_str(description)),
    ])
}

fn parameters_schema_json() -> String {
    let label_prop = str_prop("Short user-facing option label.");
    let opt_desc_prop = str_prop("One sentence explaining the tradeoff or impact.");
    let option_props = obj(&[("label", &label_prop), ("description", &opt_desc_prop)]);
    let option_items = obj(&[
        ("type", "\"object\""),
        ("additionalProperties", "true"),
        ("properties", &option_props),
        ("required", "[\"label\"]"),
    ]);
    let options_prop = obj(&[
        ("type", "\"array\""),
        (
            "description",
            &json_str("Optional choices to show the user. If you recommend one, put it first and append \"(Recommended)\" to that label."),
        ),
        ("items", &option_items),
    ]);

    let id_prop = str_prop("Stable id for this question; echoed in the answer.");
    let question_prop = str_prop("The specific question to ask the user.");
    let header_prop = str_prop(
        "Optional short heading for the question, such as \"Confirm\" or \"Choose Mode\".",
    );
    let multi_prop = obj(&[
        ("type", "\"boolean\""),
        (
            "description",
            &json_str("Whether the user may select more than one option. Defaults to false."),
        ),
    ]);
    let question_props = obj(&[
        ("id", &id_prop),
        ("question", &question_prop),
        ("header", &header_prop),
        ("options", &options_prop),
        ("multi_select", &multi_prop),
    ]);
    let question_items = obj(&[
        ("type", "\"object\""),
        ("additionalProperties", "true"),
        ("properties", &question_props),
        ("required", "[\"id\",\"question\"]"),
    ]);
    let questions_prop = obj(&[
        ("type", "\"array\""),
        (
            "description",
            &json_str("Questions to ask the user before continuing."),
        ),
        ("items", &question_items),
    ]);
    let root_props = obj(&[("questions", &questions_prop)]);
    obj(&[
        ("type", "\"object\""),
        ("properties", &root_props),
        ("required", "[\"questions\"]"),
    ])
}

pub fn ask_user_question_tool_spec() -> tessari_chat_core::engines::ToolSpec {
    tessari_chat_core::engines::ToolSpec {
        name: "ask_user_question".to_string(),
        description: ASK_USER_DESCRIPTION.to_string(),
        parameters_json: parameters_schema_json(),
    }
}

/// Validates model arguments against the legacy schema and maps them to a request batch.
pub fn parse_ask_user_questions(arguments_json: &str) -> Result<Vec<AskQuestion>, String> {
    let args: Value =
        serde_json::from_str(arguments_json).map_err(|error| format!("bad arguments: {error}"))?;
    let schema: Value = serde_json::from_str(&parameters_schema_json())
        .expect("static ask_user_question schema is valid JSON");
    validate_tool_args(&schema, &args, &["questions"], Some(ITEM_ORDER))?;
    let empty = Vec::new();
    let arr = args
        .get("questions")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    if arr.is_empty() {
        return Err(EMPTY_QUESTIONS_MESSAGE.to_string());
    }
    let mut questions = Vec::with_capacity(arr.len());
    for q in arr {
        let options = q
            .get("options")
            .and_then(Value::as_array)
            .map(|opts| {
                opts.iter()
                    .map(|o| AskOption {
                        label: o
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        description: o
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();
        questions.push(AskQuestion {
            id: q
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            question: q
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            header: q.get("header").and_then(Value::as_str).map(str::to_string),
            options,
            multi_select: q
                .get("multi_select")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    Ok(questions)
}

#[derive(Serialize)]
struct AnswerOut<'a> {
    id: &'a str,
    selected: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    custom: Option<&'a str>,
}

#[derive(Serialize)]
struct BatchOut<'a> {
    answers: Vec<AnswerOut<'a>>,
}

/// Compact `JSON.stringify({"answers":[{id, selected, custom?}]})` matching dsh render.
pub fn format_ask_user_answers(answers: &[AskAnswer]) -> String {
    let view = BatchOut {
        answers: answers
            .iter()
            .map(|a| AnswerOut {
                id: &a.id,
                selected: &a.selected,
                custom: a.custom.as_deref(),
            })
            .collect(),
    };
    serde_json::to_string(&view).expect("ask_user_question answer batch serializes infallibly")
}

/// Non-stream sync execution has no interactive UI provider: validate first, then `NO_PROVIDER`.
pub fn execute_ask_user_without_bridge(arguments_json: &str) -> Result<String, String> {
    parse_ask_user_questions(arguments_json)?;
    Err(NO_PROVIDER_MESSAGE.to_string())
}
