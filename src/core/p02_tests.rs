use super::*;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers::method};

#[path = "p02_faults.rs"]
mod faults;
#[path = "p03_tests.rs"]
mod p03;
const STAGES: &str = include_str!("../../test-fixtures/p02/stages.json");
const MARK: &str = "P02-LITERAL {{ inputs.unbound }}";
fn value(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dst);
        } else {
            fs::copy(e.path(), dst).unwrap();
        }
    }
}
fn fixture(provider: &str, mode: &str) -> (tempfile::TempDir, Config) {
    let tmp = tempfile::tempdir().unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"));
    for n in [
        "configs",
        "tasks/inventory",
        "tasks/smoke",
        "protocols",
        "models",
        "environments",
    ] {
        copy_tree(&src.join(n), &tmp.path().join(n));
    }
    let root = tmp.path();
    fs::copy(
        src.join("test-fixtures/pixel.png"),
        root.join("tasks/inventory/references/pixel.png"),
    )
    .unwrap();
    fs::write(root.join("tasks/inventory/specification.md"), MARK).unwrap();
    let mut cfg = package::config(&root.join(format!("configs/{mode}.toml"))).unwrap();
    cfg.run.model = provider.into();
    cfg.run.environment = "docker".into();
    let m = root.join(format!("models/{provider}.toml"));
    writeln!(OpenOptions::new().append(true).open(m).unwrap(),"\n[pricing]\ninput_usd_per_million=2\noutput_usd_per_million=6\nsource='Synthetic P02 fixture'\neffective_date='2026-11-28'").unwrap();
    if mode == "static" {
        let base = root.join("protocols/static-inventory");
        let mut file: toml::Value = fs::read_to_string(base.join("protocol.toml"))
            .unwrap()
            .parse()
            .unwrap();
        let mut stages: Vec<package::Stage> = serde_json::from_value(
            serde_json::from_str::<Value>(STAGES).unwrap()["stages"].clone(),
        )
        .unwrap();
        for s in &mut stages {
            let name = format!("prompts/{}.md", s.id);
            fs::write(base.join(&name), &s.prompt).unwrap();
            s.prompt = name;
        }
        file["stages"] = toml::Value::try_from(stages).unwrap();
        fs::write(base.join("protocol.toml"), toml::to_string(&file).unwrap()).unwrap();
    } else if mode == "planned" {
        fs::write(
            root.join("protocols/planned-inventory/prompts/plan.md"),
            "PLANNER-PRIVATE {{ inputs.specification }}",
        )
        .unwrap();
    }
    (tmp, cfg)
}
fn tc(name: &str, args: Value) -> Value {
    json!({"name":name,"args":args})
}
fn read(path: &str) -> Value {
    tc("read_file", json!({"path":path}))
}
fn write(path: &str, text: &str) -> Value {
    tc("write_file", json!({"path":path,"text":text}))
}
fn frames(mode: &str) -> Vec<(String, Vec<Value>)> {
    let mut v = Vec::new();
    if mode == "planned" {
        v.push((STAGES.into(), vec![]));
    }
    if mode != "single" {
        v.push((
            "".into(),
            vec![
                write("draft.txt", "first"),
                read("inputs/references/inventory.csv"),
            ],
        ));
        v.push(("alpha-value".into(), vec![]));
        v.push((
            "".into(),
            vec![read("draft.txt"), write("draft.txt", "revised")],
        ));
        v.push(("beta-value".into(), vec![]));
        v.push(("".into(), vec![read("draft.txt")]));
        v.push(("joined-value".into(), vec![]));
    }
    v.push((
        "".into(),
        vec![
            tc("view_image", json!({"path":"inputs/references/pixel.png"})),
            read("inputs/specification.md"),
        ],
    ));
    v.push((
        "".into(),
        vec![
            write("artifacts/note.txt", "verified text\n"),
            write("artifacts/data.json", "{\"items\":2}\n"),
            write("artifacts/project/src/item.txt", "nested\n"),
        ],
    ));
    v.push(("".into(), vec![read("artifacts/note.txt")]));
    v.push((
        "".into(),
        vec![tc(
            "finish",
            json!({"paths":["artifacts"],"reason":"Fixture submission"}),
        )],
    ));
    v
}
fn native(provider: &str, n: usize, text: &str, calls: &[Value]) -> Value {
    let tag = format!("opaque-{n:02}");
    let id = format!("response-{n:02}");
    let mut blocks = Vec::new();
    match provider {
        "openai" => {
            blocks.push(json!({"type":"reasoning","id":format!("rs-{n}"),"summary":[],"encrypted_content":tag}));
            if !text.is_empty() {
                blocks.push(json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}));
            }
            for (i, c) in calls.iter().enumerate() {
                blocks.push(json!({"type":"function_call","id":format!("fc-{n}-{i}"),"call_id":format!("call-{n}-{i}"),"name":c["name"],"arguments":c["args"].to_string()}));
            }
            json!({"id":id,"model":"fixture-openai","status":"completed","output":blocks,"usage":{"input_tokens":18,"input_tokens_details":{"cached_tokens":4},"output_tokens":5,"output_tokens_details":{"reasoning_tokens":2},"total_tokens":23}})
        }
        "anthropic" => {
            blocks.push(json!({"type":"thinking","thinking":"fixture","signature":tag}));
            if !text.is_empty() {
                blocks.push(json!({"type":"text","text":text}));
            }
            for (i, c) in calls.iter().enumerate() {
                blocks.push(json!({"type":"tool_use","id":format!("call-{n}-{i}"),"name":c["name"],"input":c["args"]}));
            }
            json!({"id":id,"model":"fixture-anthropic","stop_reason":if calls.is_empty(){"end_turn"}else{"tool_use"},"content":blocks,"usage":{"input_tokens":11,"cache_read_input_tokens":4,"cache_creation_input_tokens":3,"output_tokens":5}})
        }
        "gemini" => {
            if !text.is_empty() {
                blocks.push(json!({"text":text,"thoughtSignature":tag}));
            }
            for (i, c) in calls.iter().enumerate() {
                blocks.push(json!({"thoughtSignature":tag,"functionCall":{"id":format!("call-{n}-{i}"),"name":c["name"],"args":c["args"]}}));
            }
            json!({"responseId":id,"modelVersion":"fixture-gemini","candidates":[{"finishReason":"STOP","content":{"role":"model","parts":blocks}}],"usageMetadata":{"promptTokenCount":11,"cachedContentTokenCount":4,"toolUsePromptTokenCount":7,"candidatesTokenCount":3,"thoughtsTokenCount":2,"totalTokenCount":23}})
        }
        _ => unreachable!(),
    }
}
struct Replies {
    bodies: Vec<Value>,
    next: AtomicUsize,
}
impl Respond for Replies {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let i = self.next.fetch_add(1, Ordering::SeqCst);
        match self.bodies.get(i) {
            Some(v) => ResponseTemplate::new(200).set_body_json(v),
            None => ResponseTemplate::new(500).set_body_string("unexpected call"),
        }
    }
}
fn endpoint(s: &MockServer) -> adapters::Loopback {
    adapters::Loopback {
        use_registered_workspace: false,
        address: *s.address(),
        key: format!("fixture-{}", uuid::Uuid::new_v4()),
    }
}
fn evidence(name: &str) -> Option<PathBuf> {
    std::env::var_os("HEXA_P02_EVIDENCE_DIR").map(|p| PathBuf::from(p).join(name))
}
async fn matrix(provider: &str, mode: &str) {
    matrix_system(provider, mode, None, true, true).await;
}
async fn matrix_system(
    provider: &str,
    mode: &str,
    system: Option<&str>,
    planning: bool,
    execution: bool,
) {
    let (tmp, cfg) = fixture(provider, mode);
    if let Some(system) = system {
        let path = tmp.path().join("tasks/inventory/task.toml");
        let mut task: toml::Value = fs::read_to_string(&path).unwrap().parse().unwrap();
        task["inputs"].as_table_mut().unwrap().insert(
            "system_prompt".into(),
            toml::Value::String("system.txt".into()),
        );
        fs::write(path, toml::to_string(&task).unwrap()).unwrap();
        fs::write(tmp.path().join("tasks/inventory/system.txt"), system).unwrap();
        let path = tmp
            .path()
            .join(format!("protocols/{}/protocol.toml", cfg.run.protocol));
        let mut v: toml::Value = fs::read_to_string(&path).unwrap().parse().unwrap();
        v["context"].as_table_mut().unwrap().insert(
            "system_prompt".into(),
            toml::Value::try_from(package::SystemPolicy {
                planning,
                execution,
            })
            .unwrap(),
        );
        fs::write(path, toml::to_string(&v).unwrap()).unwrap();
    }
    let script = frames(mode);
    let bodies: Vec<_> = script
        .iter()
        .enumerate()
        .map(|(i, (t, c))| native(provider, i, t, c))
        .collect();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(Replies {
            bodies: bodies.clone(),
            next: AtomicUsize::new(0),
        })
        .mount(&server)
        .await;
    let ep = endpoint(&server);
    let session_key = system.map(|_| format!("synthetic-session-{}", uuid::Uuid::new_v4()));
    let r = run_with_inventory_key(
        tmp.path(),
        Ok(cfg),
        CancellationToken::new(),
        Arc::new(|_| {}),
        &workspace::LocalEngine,
        session_key.as_deref(),
        Some(&ep),
    )
    .await
    .unwrap();
    assert_eq!(r.status, Status::Completed, "{}", r.reason);
    let events: Vec<Value> = fs::read_to_string(r.directory.join("events.jsonl"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), bodies.len());
    let calls: Vec<_> = events
        .iter()
        .filter(|e| e["event"] == "model_request")
        .collect();
    assert_eq!(calls.len(), requests.len());
    let header = match provider {
        "openai" => "authorization",
        "anthropic" => "x-api-key",
        _ => "x-goog-api-key",
    };
    let credential = session_key.as_deref().unwrap_or(&ep.key);
    let mut exchanges = Vec::new();
    for (i, ((req, e), body)) in requests.iter().zip(calls).zip(&bodies).enumerate() {
        let name = e["stage"].as_str().unwrap();
        let turn = e["turn"].as_u64().unwrap();
        let dir = r.directory.join("stages").join(name);
        let request_path = format!("prompts/turn-{turn:04}.json");
        let response_path = format!("responses/turn-{turn:04}.body");
        assert_eq!(fs::read(dir.join(&request_path)).unwrap(), req.body);
        assert_eq!(value(&dir.join(&response_path)), *body);
        let wanted = if provider == "openai" {
            format!("Bearer {credential}")
        } else {
            credential.to_owned()
        };
        assert_eq!(req.headers[header].to_str().unwrap(), wanted);
        let wire = req.body_json::<Value>().unwrap();
        let pointer = match provider {
            "openai" => "/instructions",
            "anthropic" => "/system",
            _ => "/systemInstruction/parts/0/text",
        };
        let applied = system.filter(|_| {
            if name == "__planning" {
                planning
            } else {
                execution
            }
        });
        assert_eq!(wire.pointer(pointer).and_then(Value::as_str), applied);
        let receipt = value(&dir.join(format!("prompts/turn-{turn:04}.context.json")));
        assert_eq!(
            receipt["system_context"]["applied_sha256"],
            json!(applied.map(|v| storage::sha(v.as_bytes())))
        );
        assert_eq!(receipt["request_sha256"], storage::sha(&req.body));
        let mut ordinary = wire.clone();
        ordinary
            .as_object_mut()
            .unwrap()
            .remove(pointer.split('/').nth(1).unwrap());
        if let Some(sys) = system {
            assert!(!ordinary.to_string().contains("P04-NATIVE-MARK"));
            assert_eq!(
                fs::read(r.directory.join("package_snapshot/task/system.txt")).unwrap(),
                sys.as_bytes()
            );
        }
        let text = wire.to_string();
        assert!(!text.contains(credential));
        if name != "__planning" {
            assert!(!text.contains("PLANNER-PRIVATE"));
        }
        if name == "beta" {
            assert!(text.contains("ALPHA-PRIVATE"));
        }
        if name == "join" || (name == "deliver" && mode != "single") {
            assert!(!text.contains("ALPHA-PRIVATE"));
            assert!(!text.contains("BETA-PRIVATE"));
            assert!(text.contains("alpha-value") && text.contains("beta-value"));
        }
        if turn > 1 {
            assert!(text.contains(&format!("opaque-{:02}", i - 1)));
        }
        if i + 3 == bodies.len() {
            assert!(text.contains("image/png"));
            assert!(text.contains("iVBOR"));
            assert!(text.contains("call-"));
        }
        exchanges.push(json!({"stage":name,"turn":turn,"http_status":200,"path":req.url.path(),"header_names":req.headers.keys().map(|k|k.as_str()).collect::<Vec<_>>(),
            "body":wire,"response":body,"wire_request_sha256":storage::sha(&req.body),"wire_response_sha256":storage::sha(&serde_json::to_vec(body).unwrap())}));
    }
    let u = value(&r.directory.join("usage.json"));
    let count = requests.len() as u64;
    assert_eq!(u["input_tokens"], count * 18);
    assert_eq!(u["output_tokens"], count * 5);
    assert_eq!(
        u["tool_calls"],
        script.iter().map(|(_, c)| c.len() as u64).sum::<u64>()
    );
    assert!((u["cost_usd"].as_f64().unwrap() - count as f64 * 66.0 / 1e6).abs() < 1e-12);
    assert_eq!(
        fs::read_to_string(r.directory.join("artifacts/note.txt")).unwrap(),
        "verified text\n"
    );
    if let Some(system) = system {
        for name in storage::list(&r.directory, "").unwrap() {
            let raw = fs::read(r.directory.join(name)).unwrap();
            assert!(
                !raw.windows(credential.len())
                    .any(|w| w == credential.as_bytes()),
                "fixture credential leak"
            );
        }
        if let Some(base) = std::env::var_os("HEXA_P04_EVIDENCE_DIR") {
            let kind = if system.len() > 100_000 {
                "large"
            } else if planning && execution {
                "matrix"
            } else {
                "policy"
            };
            let dir = PathBuf::from(base)
                .join("http")
                .join(kind)
                .join(provider)
                .join(mode);
            for (i, req) in requests.iter().enumerate() {
                storage::atomic(&dir.join(format!("request-{:02}.json", i + 1)), &req.body)
                    .unwrap();
            }
            storage::atomic(&dir.join("system.txt"), system.as_bytes()).unwrap();
            storage::json(&dir.join("wire.json"),&json!({"provider":provider,"mode":mode,"transport":"loopback","system_bytes":system.len(),"system_sha256":storage::sha(system.as_bytes()),"policy":{"planning":planning,"execution":execution},"snapshot_equal":true,"wire_matches_record":true,"credential_header_matched":true,"secret_scan":"absent","usage":u,"exchanges":exchanges})).unwrap();
        }
    } else if let Some(dir) = evidence(&format!("http-mock/{provider}/{mode}")) {
        copy_tree(&r.directory, &dir.join("run"));
        storage::json(&dir.join("wire.json"),&json!({"provider":provider,"mode":mode,"run_id":r.run_id,"transport":"loopback","credential":"random fixture; checked in memory","exchanges":exchanges})).unwrap();
    }
}
macro_rules! matrix_test {
    ($n:ident,$p:literal,$m:literal) => {
        #[tokio::test]
        async fn $n() {
            matrix($p, $m).await;
        }
    };
}
matrix_test!(openai_single, "openai", "single");
matrix_test!(openai_static, "openai", "static");
matrix_test!(openai_planned, "openai", "planned");
matrix_test!(anthropic_single, "anthropic", "single");
matrix_test!(anthropic_static, "anthropic", "static");
matrix_test!(anthropic_planned, "anthropic", "planned");
matrix_test!(gemini_single, "gemini", "single");
matrix_test!(gemini_static, "gemini", "static");
matrix_test!(gemini_planned, "gemini", "planned");

const SYSTEM: &str = "P04-NATIVE-MARK\r\n<my_xr_experience> · 둘  \n";
macro_rules! system_case {
    ($name:ident,$provider:literal,$mode:literal) => {
        #[tokio::test]
        async fn $name() {
            matrix_system($provider, $mode, Some(SYSTEM), true, true).await;
        }
    };
}
system_case!(system_openai_single, "openai", "single");
system_case!(system_openai_static, "openai", "static");
system_case!(system_openai_planned, "openai", "planned");
system_case!(system_anthropic_single, "anthropic", "single");
system_case!(system_anthropic_static, "anthropic", "static");
system_case!(system_anthropic_planned, "anthropic", "planned");
system_case!(system_gemini_single, "gemini", "single");
system_case!(system_gemini_static, "gemini", "static");
system_case!(system_gemini_planned, "gemini", "planned");
#[tokio::test]
async fn system_large_exact_wire_and_separate_user() {
    let mut sys = SYSTEM.to_owned();
    sys.push_str(&"a".repeat(1_142_734 - sys.len()));
    matrix_system("openai", "single", Some(&sys), true, true).await;
}
#[tokio::test]
async fn system_planner_can_explicitly_opt_out() {
    matrix_system("gemini", "planned", Some(SYSTEM), false, true).await;
}
#[tokio::test]
async fn system_execution_can_explicitly_opt_out() {
    matrix_system("anthropic", "planned", Some(SYSTEM), true, false).await;
}

#[tokio::test]
async fn display_language_preserves_exact_provider_request_bodies() {
    use crate::ui::i18n::Language;
    for provider in ["openai", "anthropic", "gemini"] {
        let (tmp, config) = fixture(provider, "single");
        let mut task: toml::Value =
            fs::read_to_string(tmp.path().join("tasks/inventory/task.toml"))
                .unwrap()
                .parse()
                .unwrap();
        task["inputs"].as_table_mut().unwrap().insert(
            "system_prompt".into(),
            toml::Value::String("시스템.txt".into()),
        );
        fs::write(
            tmp.path().join("tasks/inventory/task.toml"),
            toml::to_string(&task).unwrap(),
        )
        .unwrap();
        fs::write(tmp.path().join("tasks/inventory/시스템.txt"), SYSTEM).unwrap();
        let mut original = None;
        for lang in [Language::Korean, Language::English] {
            lang.save(tmp.path()).unwrap();
            assert_eq!(Language::read(tmp.path()).unwrap(), lang);
            let server = MockServer::start().await;
            let bodies = frames("single")
                .iter()
                .enumerate()
                .map(|(i, (text, calls))| native(provider, i, text, calls))
                .collect();
            Mock::given(method("POST"))
                .respond_with(Replies {
                    bodies,
                    next: AtomicUsize::new(0),
                })
                .mount(&server)
                .await;
            let result = run_with_inventory_key(
                tmp.path(),
                Ok(config.clone()),
                CancellationToken::new(),
                Arc::new(|_| {}),
                &workspace::LocalEngine,
                Some("local-test-key"),
                Some(&endpoint(&server)),
            )
            .await
            .unwrap();
            assert_eq!(result.status, Status::Completed, "{}", result.reason);
            let wire: Vec<_> = server
                .received_requests()
                .await
                .unwrap()
                .into_iter()
                .map(|r| (r.method, r.url.path().to_owned(), r.body))
                .collect();
            assert!(!wire.is_empty());
            assert!(String::from_utf8_lossy(&wire[0].2).contains("my_xr_experience"));
            if let Some(previous) = &original {
                assert_eq!(&wire, previous, "{provider}");
            } else {
                original = Some(wire);
            }
        }
    }
}
