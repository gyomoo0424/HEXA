use super::*;
use crate::workspace::cleanup::{Inventory, Receipt, Role, State};
use std::sync::Mutex;

#[tokio::test]
#[ignore = "requires local Linux Docker; HTTP traffic is confined to wiremock on loopback"]
async fn real_docker_with_three_loopback_adapters() {
    for provider in ["openai", "anthropic", "gemini"] {
        let (tmp, cfg) = fixture(provider, "single");
        let server = MockServer::start().await;
        let frames = [
            vec![tc(
                "code_exec",
                json!({"command": "python3 -c \"from pathlib import Path; Path('artifacts/loopback.txt').write_text('P03 local transport')\""}),
            )],
            vec![tc(
                "finish",
                json!({"paths":["artifacts/loopback.txt"],"reason":"locally generated"}),
            )],
        ];
        let bodies = frames
            .iter()
            .enumerate()
            .map(|(i, calls)| native(provider, i, "", calls))
            .collect::<Vec<_>>();
        Mock::given(method("POST"))
            .respond_with(Replies {
                bodies: bodies.clone(),
                next: AtomicUsize::new(0),
            })
            .mount(&server)
            .await;
        let mut endpoint = endpoint(&server);
        endpoint.use_registered_workspace = true;
        let r = run_inner(
            tmp.path(),
            Ok(cfg),
            CancellationToken::new(),
            Arc::new(|_| {}),
            Some(&endpoint),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{provider}: {}", r.reason);
        assert_eq!(
            fs::read(r.directory.join("artifacts/loopback.txt")).unwrap(),
            b"P03 local transport"
        );
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 2);
        let mut wire = Vec::new();
        for (i, request) in requests.iter().enumerate() {
            let file = format!("stages/deliver/prompts/turn-{:04}.json", i + 1);
            assert_eq!(fs::read(r.directory.join(file)).unwrap(), request.body);
            wire.push(json!({"path":request.url.path(),"body":request.body_json::<Value>().unwrap(),"sha256":storage::sha(&request.body),"response":bodies[i]}));
        }
        if let Some(out) = evidence(&format!("local-http/{provider}")) {
            copy_tree(&r.directory, &out.join("run"));
            storage::json(&out.join("wire.json"), &json!({"server":server.address().to_string(),"provider":provider,"exchanges":wire})).unwrap();
        }
    }
}

#[derive(Default)]
struct FakeEngine {
    object: Mutex<Option<Value>>,
    removals: Mutex<Vec<String>>,
    fail: std::sync::atomic::AtomicBool,
}
#[async_trait::async_trait]
impl Inventory for FakeEngine {
    async fn inspect(&self, _: Role, _: &str) -> Result<Option<Value>> {
        Ok(self.object.lock().unwrap().clone())
    }
    async fn remove(&self, _: Role, id: &str) -> Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            anyhow::bail!("injected cleanup failure");
        }
        self.removals.lock().unwrap().push(id.to_owned());
        self.object.lock().unwrap().take();
        Ok(())
    }
}
async fn gate_case(case: &str, foreign: bool, lost_ack: bool, interrupted: bool) {
    let (tmp, _) = fixture("openai", "single");
    let cfg = package::config(&tmp.path().join("configs/single.toml")).unwrap();
    let observer: Observer = Arc::new(|_| {});
    let first = run(
        tmp.path(),
        Ok(cfg.clone()),
        CancellationToken::new(),
        observer,
    )
    .await
    .unwrap();
    let old = &first.directory;
    let good_result = fs::read(old.join("result.json")).unwrap();
    if interrupted {
        fs::remove_file(old.join("result.json")).unwrap();
    }
    let mut receipt = Receipt::new(&first.run_id, Backend::Docker);
    receipt.begin_create(Role::Writer, old).unwrap();
    let id = "a".repeat(64);
    if !lost_ack {
        receipt.confirmed(Role::Writer, id.clone(), old).unwrap();
    }
    let obj = json!({"Id":id,"Name":format!("/{}",receipt.name(Role::Writer)),"Config":{"Labels":{"hexa.run":first.run_id,"hexa.role":"writer","hexa.owner":if foreign{"different".to_owned()}else{receipt.owner.clone()}}}});
    let fake = FakeEngine::default();
    *fake.object.lock().unwrap() = Some(obj.clone());
    fake.fail.store(!foreign, Ordering::SeqCst);
    let signals = Arc::new(Mutex::new(Vec::<Value>::new()));
    let events = signals.clone();
    let sink: Observer = Arc::new(move |e| events.lock().unwrap().push(e));
    let retry = || {
        run_with_inventory(
            tmp.path(),
            Ok(cfg.clone()),
            CancellationToken::new(),
            sink.clone(),
            &fake,
            None,
        )
    };
    let err = retry().await.unwrap_err();
    assert!(err.to_string().starts_with("PREVIOUS_CLEANUP_BLOCKED"));
    let failed = value(&old.join("cleanup.json"));
    assert_eq!(failed["state"], "FAILED");
    assert!(fake.removals.lock().unwrap().is_empty());
    assert_eq!(fs::read_dir(old.parent().unwrap()).unwrap().count(), 1);
    assert!(
        signals
            .lock()
            .unwrap()
            .iter()
            .all(|e| e["event"] != "model_request" && e["event"] != "run_started")
    );
    if !interrupted {
        assert_eq!(fs::read(old.join("result.json")).unwrap(), good_result);
    }
    let blocked = signals.lock().unwrap().clone();
    let mut recovered = Value::Null;
    if !foreign {
        fake.fail.store(false, Ordering::SeqCst);
        let next = retry().await.unwrap();
        assert_eq!(next.status, Status::Completed);
        assert_eq!(value(&old.join("cleanup.json"))["state"], "COMPLETED");
        assert_eq!(*fake.removals.lock().unwrap(), vec![id]);
        if interrupted {
            assert_eq!(value(&old.join("result.json"))["status"], "INTERRUPTED");
        }
        recovered = value(&old.join("cleanup.json"));
    } else {
        assert_eq!(fake.object.lock().unwrap().as_ref(), Some(&obj));
    }
    if let Some(dir) = evidence(&format!("p03/cleanup/{case}")) {
        storage::json(&dir.join("observed.json"),&json!({"failed":failed,"after_retry":recovered,"blocked_events":blocked,"initial_result_present":!interrupted,"removed_ids":*fake.removals.lock().unwrap(),"foreign_preserved":foreign,"engine":"in_memory"})).unwrap();
    }
}
#[tokio::test]
async fn terminal_receipt_does_not_bypass_failed_cleanup() {
    gate_case("terminal", false, false, false).await;
}
#[tokio::test]
async fn crashed_create_is_recovered_by_owner_before_model_work() {
    gate_case("lost-ack", false, true, true).await;
}
#[tokio::test]
async fn foreign_resource_is_left_intact_and_blocks_start() {
    gate_case("foreign", true, true, false).await;
}
#[tokio::test]
async fn p01_preflight_failure_without_cleanup_started_allows_mock_recovery() {
    let (tmp, _) = fixture("openai", "single");
    let cfg = package::config(&tmp.path().join("configs/single.toml")).unwrap();
    let previous = "RUN-2855ce5b-a7a4-49a6-aec4-450982318a24";
    let dir = tmp.path().join("test-runs").join(previous);
    fs::create_dir_all(&dir).unwrap();
    storage::json(
        &dir.join("manifest.json"),
        &json!({"run_id":previous,"backend":"docker","version":"0.1.0"}),
    )
    .unwrap();
    fs::write(
        dir.join("events.jsonl"),
        include_bytes!("../../test-fixtures/p03/p01-preflight-events.jsonl"),
    )
    .unwrap();
    storage::json(&dir.join("result.json"),&json!({"run_id":previous,"status":"ENVIRONMENT_ERROR","reason":"start Docker CLI on local engine","elapsed_ms":53,"artifacts":[],"directory":dir})).unwrap();
    let before = fs::read(dir.join("events.jsonl")).unwrap();
    let result = run(
        tmp.path(),
        Ok(cfg),
        CancellationToken::new(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(result.status, Status::Completed);
    assert_eq!(before, fs::read(dir.join("events.jsonl")).unwrap());
    assert!(!dir.join("cleanup.json").exists());
}
#[tokio::test]
async fn ambiguous_absence_cannot_acknowledge_create() {
    let tmp = tempfile::tempdir().unwrap();
    let mut r = Receipt::new("run", Backend::Docker);
    r.begin_create(Role::Volume, tmp.path()).unwrap();
    assert!(
        workspace::cleanup::reconcile(tmp.path(), "run", &FakeEngine::default())
            .await
            .is_err()
    );
    assert_eq!(
        Receipt::load(tmp.path(), "run").unwrap().state,
        State::Failed
    );
}
#[tokio::test]
async fn declared_unused_and_repeated_inputs_match_actual_http_body() {
    let (tmp, cfg) = fixture("openai", "single");
    let dir = tmp.path().join("protocols/single");
    let mut m: toml::Value = fs::read_to_string(dir.join("protocol.toml"))
        .unwrap()
        .parse()
        .unwrap();
    m.as_table_mut().unwrap().insert(
        "shared".into(),
        toml::Value::Table(toml::Table::from_iter([(
            "private".into(),
            "P03-UNUSED-CONTROL".into(),
        )])),
    );
    m["stages"][0]["inputs"]
        .as_table_mut()
        .unwrap()
        .insert("unused".into(), "shared.private".into());
    fs::write(dir.join("protocol.toml"), toml::to_string(&m).unwrap()).unwrap();
    fs::write(
        dir.join("prompt.md"),
        "A={{ inputs.specification }} B={{ inputs.specification }}",
    )
    .unwrap();
    let server = MockServer::start().await;
    let replies = frames("single")
        .iter()
        .enumerate()
        .map(|(i, (t, c))| native("openai", i, t, c))
        .collect();
    Mock::given(method("POST"))
        .respond_with(Replies {
            bodies: replies,
            next: AtomicUsize::new(0),
        })
        .mount(&server)
        .await;
    let r = run_inner(
        tmp.path(),
        Ok(cfg),
        CancellationToken::new(),
        Arc::new(|_| {}),
        Some(&endpoint(&server)),
    )
    .await
    .unwrap();
    assert_eq!(r.status, Status::Completed);
    let stage = r.directory.join("stages/deliver");
    let receipt = value(&stage.join("context_receipt.json"));
    assert_eq!(receipt["inputs"]["specification"]["insertions"], 2);
    let unused = &receipt["inputs"]["unused"];
    assert!(
        unused["declared"] == true
            && unused["bound"] == true
            && unused["injected"] == false
            && unused["insertions"] == 0
    );
    let requests = server.received_requests().await.unwrap();
    let first = requests[0].body_json::<Value>().unwrap();
    assert_eq!(
        first["input"][0]["content"]
            .as_str()
            .unwrap()
            .matches(MARK)
            .count(),
        2
    );
    let mut hashes = vec![];
    for (i, req) in requests.iter().enumerate() {
        let link = value(&stage.join(format!("prompts/turn-{:04}.context.json", i + 1)));
        assert_eq!(link["request_sha256"], storage::sha(&req.body));
        assert_eq!(link["new_stage_prompt"], i == 0);
        assert!(!String::from_utf8_lossy(&req.body).contains("P03-UNUSED-CONTROL"));
        hashes.push(storage::sha(&req.body));
    }
    if let Some(dir) = evidence("p03/context-wire") {
        copy_tree(&r.directory, &dir.join("run"));
        storage::json(
            &dir.join("received.json"),
            &json!({"first":first,"wire_hashes":hashes,"transport":"loopback"}),
        )
        .unwrap();
    }
}
