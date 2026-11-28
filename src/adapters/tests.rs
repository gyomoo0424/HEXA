use super::*;
use crate::tools::{Tool, lookup};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

async fn roundtrip(wire: Box<dyn Wire>, filename: &str, response: Value, provider: Provider) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&response))
        .expect(2)
        .mount(&server)
        .await;
    let model: Model = toml::from_str(filename).unwrap();
    let mut rest = Rest {
        wire,
        http: Client::new(),
        model,
        key: "test-only-placeholder".into(),
        endpoint: server.uri(),
    };
    let mut history = vec![Message::Prompt("Inspect an image".into())];
    let defs = vec![lookup("view_image").unwrap().definition()];
    let first = rest.request(&history, &defs);
    let packet = rest.send(&first).await.unwrap();
    assert_eq!(packet.status, 200);
    let raw: Value = serde_json::from_slice(&packet.body).unwrap();
    let t = rest.parse(&raw).unwrap();
    assert!(t.accepted);
    assert_eq!((t.input, t.output), (Some(11), Some(5)));
    assert_eq!(t.calls.len(), 1);
    assert_eq!(t.calls[0].name, "view_image");
    history.push(Message::Reply(raw));
    history.push(Message::Results(vec![ToolReply {
        call: t.calls[0].clone(),
        error: false,
        result: json!({"mime":"image/png","base64":"iVBORw0KGgo="}),
    }]));
    let next = rest.request(&history, &defs);
    rest.send(&next).await.unwrap();
    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 2);
    let b: Value = sent[1].body_json().unwrap();
    if let Some(dir) = std::env::var_os("HEXA_HTTP_EVIDENCE_DIR") {
        let name = serde_json::to_value(provider).unwrap();
        let path = std::path::PathBuf::from(dir).join(format!("{}.json", name.as_str().unwrap()));
        crate::storage::json(
            &path,
            &json!({
                "transport":"wiremock loopback","api":rest.version(),
                "first_request":sent[0].body_json::<Value>().unwrap(),
                "header_names":sent[0].headers.keys().map(|h|h.as_str()).collect::<Vec<_>>(),
                "received_response":serde_json::from_slice::<Value>(&packet.body).unwrap(),
                "continuation_request":b
            }),
        )
        .unwrap();
    }
    assert_eq!(b, next);
    assert!(!b.to_string().contains("test-only-placeholder"));
    match provider {
        Provider::Openai => {
            assert_eq!(
                sent[0].headers["authorization"],
                "Bearer test-only-placeholder"
            );
            assert_eq!(b["input"][1]["encrypted_content"], "opaque-o");
            assert_eq!(b["input"][3]["call_id"], "c1");
            assert_eq!(b["input"][3]["output"][0]["type"], "input_image");
            assert_eq!(first["tools"][0]["name"], "view_image");
        }
        Provider::Anthropic => {
            assert_eq!(sent[0].headers["anthropic-version"], "2023-06-01");
            assert_eq!(sent[0].headers["x-api-key"], "test-only-placeholder");
            assert_eq!(b["messages"][1]["content"][0]["signature"], "opaque-a");
            assert_eq!(b["messages"][2]["content"][0]["tool_use_id"], "c1");
            assert_eq!(
                b["messages"][2]["content"][0]["content"][0]["source"]["media_type"],
                "image/png"
            );
        }
        Provider::Gemini => {
            assert_eq!(sent[0].headers["x-goog-api-key"], "test-only-placeholder");
            assert_eq!(b["contents"][1]["parts"][0]["thoughtSignature"], "opaque-g");
            assert_eq!(b["contents"][2]["parts"][0]["functionResponse"]["id"], "c1");
            assert_eq!(
                b["contents"][2]["parts"][0]["functionResponse"]["parts"][0]["inlineData"]["mimeType"],
                "image/png"
            );
        }
        _ => unreachable!(),
    }
}
#[tokio::test]
async fn openai_http_replays_encrypted_output_and_call_id() {
    roundtrip(Box::new(openai::OpenAIAdapter),include_str!("../../models/openai.toml"),json!({"id":"r1","model":"configured","status":"completed","usage":{"input_tokens":11,"output_tokens":5},"output":[{"type":"reasoning","id":"rs1","summary":[],"encrypted_content":"opaque-o"},{"type":"function_call","id":"fc1","call_id":"c1","name":"view_image","arguments":"{\"path\":\"figure.png\"}"}]}),Provider::Openai).await;
}
#[tokio::test]
async fn anthropic_http_replays_signed_blocks_and_multimodal_results() {
    roundtrip(Box::new(anthropic::AnthropicAdapter),include_str!("../../models/anthropic.toml"),json!({"id":"r1","model":"configured","stop_reason":"tool_use","usage":{"input_tokens":8,"cache_read_input_tokens":3,"output_tokens":5},"content":[{"type":"thinking","thinking":"test","signature":"opaque-a"},{"type":"tool_use","id":"c1","name":"view_image","input":{"path":"figure.png"}}]}),Provider::Anthropic).await;
}
#[tokio::test]
async fn gemini_http_replays_thought_signature_and_function_response() {
    roundtrip(Box::new(gemini::GeminiAdapter),include_str!("../../models/gemini.toml"),json!({"responseId":"r1","modelVersion":"configured","usageMetadata":{"promptTokenCount":11,"totalTokenCount":16},"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"thoughtSignature":"opaque-g","functionCall":{"id":"c1","name":"view_image","args":{"path":"figure.png"}}}]}}]}),Provider::Gemini).await;
}
#[test]
fn p02_gemini_tool_prompt_belongs_to_input() {
    let v = json!({"candidates":[{"finishReason":"STOP","content":{"parts":[]}}],
        "usageMetadata":{"promptTokenCount":11,"cachedContentTokenCount":4,"toolUsePromptTokenCount":7,"candidatesTokenCount":3,"thoughtsTokenCount":2,"totalTokenCount":23}});
    let t = gemini::GeminiAdapter.parse(&v).unwrap();
    assert_eq!((t.input, t.output), (Some(18), Some(5)));
}
#[test]
fn gemini_omitted_provider_id_stays_absent() {
    let w = gemini::GeminiAdapter;
    let t=w.parse(&json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"functionCall":{"name":"list_files"}}]}}]})).unwrap();
    assert_eq!(t.calls[0].id, "part-0");
    assert!(t.calls[0].provider_id.is_none());
    assert_eq!(t.input, None);
}
#[tokio::test]
async fn rest_preserves_http_error_and_redacts_echoed_key() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string("denied abc-private-test"))
        .mount(&s)
        .await;
    let m = toml::from_str(include_str!("../../models/openai.toml")).unwrap();
    let mut r = Rest {
        wire: Box::new(openai::OpenAIAdapter),
        http: Client::new(),
        endpoint: s.uri(),
        model: m,
        key: "abc-private-test".into(),
    };
    let p = r.send(&json!({})).await.unwrap();
    assert_eq!(p.status, 401);
    assert_eq!(p.body, b"denied [REDACTED]");
}
