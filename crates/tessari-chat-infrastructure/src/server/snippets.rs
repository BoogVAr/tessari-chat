//! Copy-pasteable curl snippets for the three supported API flavors.

use serde::Serialize;

#[derive(Serialize)]
struct CurlMsg {
    role: &'static str,
    content: &'static str,
}

#[derive(Serialize)]
struct ChatCurlBody<'a> {
    model: &'a str,
    stream: bool,
    messages: [CurlMsg; 1],
}

#[derive(Serialize)]
struct ResponsesCurlBody<'a> {
    model: &'a str,
    input: &'static str,
    stream: bool,
}

#[derive(Serialize)]
struct AnthropicCurlBody<'a> {
    model: &'a str,
    max_tokens: u32,
    stream: bool,
    messages: [CurlMsg; 1],
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn endpoint_url(bare_url: &str, prefix: &str, suffix: &str) -> String {
    let bare = bare_url.trim_end_matches('/');
    let pref = prefix.trim_matches('/');
    if pref.is_empty() {
        format!("{bare}/{suffix}")
    } else {
        format!("{bare}/{pref}/{suffix}")
    }
}

fn build_curl(url: &str, json_body: &str, extra_headers: &[String]) -> String {
    let mut args = vec![
        "-X".to_string(),
        "POST".to_string(),
        shell_quote(url),
        "-H".to_string(),
        shell_quote("Content-Type: application/json"),
    ];
    for h in extra_headers {
        args.push("-H".to_string());
        args.push(shell_quote(h));
    }
    args.push("-d".to_string());
    args.push(shell_quote(json_body));
    format!("curl -sS \\\n  {}", args.join(" \\\n  "))
}

pub fn curl_chat_completions(
    bare_url: &str,
    prefix: &str,
    model: &str,
    api_key: Option<&str>,
) -> String {
    let url = endpoint_url(bare_url, prefix, "chat/completions");
    let body = ChatCurlBody {
        model,
        stream: false,
        messages: [CurlMsg {
            role: "user",
            content: "Hello",
        }],
    };
    let json = serde_json::to_string(&body).unwrap_or_default();
    let headers = match api_key.filter(|k| !k.is_empty()) {
        Some(k) => vec![format!("Authorization: Bearer {k}")],
        None => Vec::new(),
    };
    build_curl(&url, &json, &headers)
}

pub fn curl_responses(bare_url: &str, prefix: &str, model: &str, api_key: Option<&str>) -> String {
    let url = endpoint_url(bare_url, prefix, "responses");
    let body = ResponsesCurlBody {
        model,
        input: "Hello",
        stream: false,
    };
    let json = serde_json::to_string(&body).unwrap_or_default();
    let headers = match api_key.filter(|k| !k.is_empty()) {
        Some(k) => vec![format!("Authorization: Bearer {k}")],
        None => Vec::new(),
    };
    build_curl(&url, &json, &headers)
}

pub fn curl_anthropic(bare_url: &str, prefix: &str, model: &str, api_key: Option<&str>) -> String {
    let url = endpoint_url(bare_url, prefix, "messages");
    let body = AnthropicCurlBody {
        model,
        max_tokens: 512,
        stream: false,
        messages: [CurlMsg {
            role: "user",
            content: "Hello",
        }],
    };
    let json = serde_json::to_string(&body).unwrap_or_default();
    let mut headers = vec!["anthropic-version: 2023-06-01".to_string()];
    if let Some(k) = api_key.filter(|k| !k.is_empty()) {
        headers.push(format!("x-api-key: {k}"));
    }
    build_curl(&url, &json, &headers)
}
