use hexa_harness::{
    context,
    core::{self, Status},
    package::{self, Package},
    protocol, storage,
};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

#[path = "verification/docker_acceptance.rs"]
mod docker_acceptance;
#[path = "verification/p02.rs"]
mod p02_cases;
#[path = "verification/p03.rs"]
mod p03_cases;
#[path = "verification/p04.rs"]
mod p04_cases;
struct Project(TempDir);
impl Project {
    fn new() -> Self {
        let t = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR"));
        for name in [
            "configs",
            "tasks/inventory",
            "tasks/smoke",
            "tasks/tetris",
            "protocols",
            "models",
            "environments",
        ] {
            for n in storage::list(src, name).unwrap() {
                storage::atomic(&t.path().join(&n), &fs::read(src.join(&n)).unwrap()).unwrap();
            }
        }
        Self(t)
    }
    fn root(&self) -> &Path {
        self.0.path()
    }
    fn config(&self, n: &str) -> package::Config {
        package::config(&self.root().join(format!("configs/{n}.toml"))).unwrap()
    }
    fn pkg(&self, n: &str) -> Package {
        package::load(self.root(), self.config(n)).unwrap()
    }
    fn replace(&self, path: &str, a: &str, b: &str) {
        let p = self.root().join(path);
        let contents = fs::read_to_string(&p).unwrap();
        assert!(contents.contains(a));
        fs::write(p, contents.replace(a, b)).unwrap();
    }
    fn replay(&self, name: &str, v: Value) {
        storage::json(&self.root().join(format!("models/replays/{name}.json")), &v).unwrap();
    }
    async fn run(&self, n: &str) -> core::RunResult {
        core::run(
            self.root(),
            Ok(self.config(n)),
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap()
    }
}
#[tokio::test]
async fn p02_malformed_reply_preserves_reported_usage() {
    let t = Project::new();
    t.replay(
        "single",
        json!([{"id":"bad","calls":true,"usage":{"input":16,"output":5}}]),
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::ApiError);
    let usage = val(&r.directory, "usage.json");
    assert_eq!(
        (
            usage["input_tokens"].clone(),
            usage["output_tokens"].clone()
        ),
        (json!(16), json!(5))
    );
}
#[test]
fn p02_no_success_event_when_result_cannot_commit() {
    let t = tempfile::tempdir().unwrap();
    let mut trace = storage::trace::Trace::new(t.path(), Arc::new(|_| {})).unwrap();
    fs::create_dir(trace.dir.join("result.json")).unwrap();
    assert!(
        trace
            .result(Status::Completed, "fixture".into(), vec![])
            .is_err()
    );
    assert!(!events(&trace.dir).iter().any(|e| e["event"] == "run_ended"));
}
#[tokio::test]
async fn p02_corrupt_terminal_receipt_is_preserved_and_recovered() {
    let t = Project::new();
    let first = t.run("single").await;
    fs::write(first.directory.join("result.json"), b"{broken").unwrap();
    t.run("single").await;
    assert_eq!(
        val(&first.directory, "result.json")["status"],
        "INTERRUPTED"
    );
    assert_eq!(
        fs::read(first.directory.join("result.before-recovery.json")).unwrap(),
        b"{broken"
    );
}
fn val(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(dir.join(name)).unwrap()).unwrap()
}
fn events(dir: &Path) -> Vec<Value> {
    fs::read_to_string(dir.join("events.jsonl"))
        .unwrap()
        .lines()
        .filter(|s| !s.is_empty())
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}
fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"id":id,"name":name,"args":args})
}
fn step(calls: Vec<Value>) -> Value {
    json!({"calls":calls,"usage":{"input":8,"output":2}})
}
fn write() -> Value {
    call(
        "write",
        "write_file",
        json!({"path":"artifacts/a.txt","text":"one"}),
    )
}
fn finish(paths: Value) -> Value {
    call("end", "finish", json!({"paths":paths,"reason":"recorded"}))
}
#[tokio::test]
async fn static_trace_fresh_session_input_hash_and_artifact() {
    let t = Project::new();
    let r = t.run("static").await;
    assert_eq!(r.status, Status::Completed);
    let d = &r.directory;
    assert!(d.parent().unwrap().ends_with("test-runs"));
    let u = val(d, "usage.json");
    assert_eq!(u["model_calls"], 4);
    assert_eq!(u["tool_calls"], 3);
    assert_eq!(u["input_tokens"], 72);
    assert_eq!(u["output_tokens"], 28);
    assert_eq!(u["cost_usd"], 0.0);
    assert_eq!(
        val(d, "stages/deliver/inputs.json")["values"]["analysis"]["units"],
        20
    );
    let first = val(d, "stages/deliver/prompts/turn-0001.json");
    assert_eq!(first["history"].as_array().unwrap().len(), 1);
    for f in val(d, "manifest.json")["snapshot"].as_array().unwrap() {
        let b = fs::read(d.join("package_snapshot").join(f["path"].as_str().unwrap())).unwrap();
        assert_eq!(f["sha256"], storage::sha(&b));
    }
    let file = fs::read(d.join("artifacts/inventory.md")).unwrap();
    assert_eq!(r.artifacts[0]["sha256"], storage::sha(&file));
    for (i, e) in events(d).iter().enumerate() {
        assert_eq!(e["seq"], (i + 1) as u64);
    }
}
#[tokio::test]
async fn planned_stages_keep_native_history_and_include_planning_cost() {
    let t = Project::new();
    let r = t.run("planned").await;
    assert_eq!(r.status, Status::Completed);
    let d = &r.directory;
    let bytes = fs::read(d.join("plan/validated_plan.json")).unwrap();
    assert_eq!(
        val(d, "plan/validation.json")["sha256"],
        storage::sha(&bytes)
    );
    assert_eq!(val(d, "usage.json")["model_calls"], 5);
    assert_eq!(val(d, "usage.json")["stages_started"], 3);
    let req = val(d, "stages/deliver/prompts/turn-0001.json");
    let h = req["history"].as_array().unwrap();
    assert!(
        h.iter()
            .any(|m| m["tools"][0]["call"]["name"] == "complete_stage")
    );
    assert!(!req.to_string().contains("Return only a JSON plan"));
    assert!(
        d.join("stages/__planning/responses/turn-0001.body")
            .is_file()
    );
}
#[tokio::test]
async fn isolated_single_runs_and_ordered_multi_tool_completion() {
    let t = Project::new();
    let a = t.run("single").await;
    let b = t.run("single").await;
    assert_ne!(a.run_id, b.run_id);
    assert_ne!(a.directory, b.directory);
    for r in [a, b] {
        assert_eq!(r.status, Status::Completed);
        let e = events(&r.directory);
        let names = e
            .iter()
            .filter(|v| v["event"] == "tool_request")
            .map(|v| v["detail"]["call"]["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, ["write_file", "finish"]);
    }
}
#[tokio::test]
async fn invalid_plan_stops_before_action_and_records_rejection() {
    let t = Project::new();
    let r = t.run("invalid-plan").await;
    assert_eq!(r.status, Status::InvalidPlan);
    assert_eq!(val(&r.directory, "usage.json")["tool_calls"], 0);
    assert_eq!(val(&r.directory, "plan/validation.json")["valid"], false);
    assert!(!r.directory.join("plan/validated_plan.json").exists());
}
#[test]
fn schema_references_dag_and_deterministic_declaration_order() {
    let t = Project::new();
    let p = t.pkg("planned");
    let plan: Value =
        serde_json::from_str(include_str!("../test-fixtures/plan-valid.json")).unwrap();
    let mut x = plan.clone();
    x["stages"][1]["id"] = json!("ANALYZE");
    assert!(protocol::generated(&p, &x.to_string()).is_err());
    for (key, v) in [
        ("environment", json!("untrusted")),
        ("model", json!("other")),
        ("session", json!("other")),
        ("completion", json!("other")),
        ("inputs", json!({"a":"stage.none.x"})),
        ("depends_on", json!(["deliver"])),
    ] {
        let mut x = plan.clone();
        x["stages"][0][key] = v;
        assert!(protocol::generated(&p, &x.to_string()).is_err(), "{key}");
    }
    let mut x = plan.clone();
    x["stages"][1]["terminal"] = json!(false);
    assert!(protocol::generated(&p, &x.to_string()).is_err());
    let mut a = plan["stages"][0].clone();
    a["id"] = json!("second");
    let mut x = json!({"stages":[plan["stages"][1],a,plan["stages"][0]]});
    x["stages"][0]["inputs"]["other"] = json!("stage.second.analysis");
    let ordered = protocol::generated(&p, &x.to_string()).unwrap();
    assert_eq!(
        ordered.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        ["second", "analyze", "deliver"]
    );
}
#[test]
fn rejects_unknown_schema_template_missing_file_and_live_mock_pair() {
    let t = Project::new();
    let mut cfg = t.config("single");
    cfg.schema_version = 2;
    assert!(package::load(t.root(), cfg).is_err());
    let mut cfg = t.config("single");
    cfg.run.model = "openai".into();
    assert!(package::load(t.root(), cfg).is_err());
    assert!(context::render("{{ inputs.missing }}", &Default::default()).is_err());
    t.replace("protocols/single/protocol.toml", "prompt.md", "missing.md");
    assert!(package::load(t.root(), t.config("single")).is_err());
}
#[tokio::test]
async fn double_termination_and_forbidden_tools_never_complete() {
    let t = Project::new();
    t.replay(
        "single",
        json!([
            step(vec![
                call("x", "code_exec", json!({"command":"echo demo"})),
                finish(json!([])),
                call("giveup", "abandon", json!({"reason":"later"}))
            ]),
            step(vec![call(
                "done",
                "abandon",
                json!({"reason":"explicit stop"})
            )])
        ]),
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::Abandoned);
    for i in 1..=3 {
        assert_eq!(
            val(&r.directory, &format!("stages/deliver/tools/{i:04}.json"))["error"],
            true
        );
    }
}
#[tokio::test]
async fn invalid_submission_preserves_partial_files() {
    let t = Project::new();
    t.replay(
        "single",
        json!([step(vec![
            write(),
            finish(json!(["artifacts/missing.txt"]))
        ])]),
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::InvalidSubmission);
    assert!(r.artifacts.is_empty());
    assert_eq!(
        fs::read(r.directory.join("partial_artifacts/artifacts/a.txt")).unwrap(),
        b"one"
    );
    assert!(!r.directory.join("artifacts").exists());
}
#[tokio::test]
async fn shared_budget_stops_at_stage_boundary_and_preserves_unknown_usage() {
    let t = Project::new();
    t.replace(
        "environments/mock.toml",
        "model_calls = 24",
        "model_calls = 2",
    );
    let r = t.run("static").await;
    assert_eq!(r.status, Status::BudgetExceeded);
    assert_eq!(val(&r.directory, "usage.json")["model_calls"], 2);
    t.replay("single", json!([{"calls":[write()]}]));
    let r = t.run("single").await;
    assert_eq!(r.status, Status::BudgetExceeded);
    let v = val(&r.directory, "usage.json");
    assert!(v["input_tokens"].is_null());
    assert!(v["cost_usd"].is_null());
    assert_eq!(v["tool_calls"], 0);
}
#[tokio::test]
async fn cancellation_while_waiting_releases_lock_and_retains_unanswered_call() {
    let t = Project::new();
    let token = CancellationToken::new();
    let stop = token.clone();
    let cfg = t.config("slow");
    let result = core::run(
        t.root(),
        Ok(cfg),
        token,
        Arc::new(move |e| {
            if e["event"] == "model_request" {
                stop.cancel();
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(result.status, Status::Cancelled);
    assert_eq!(val(&result.directory, "usage.json")["model_calls"], 1);
    assert!(val(&result.directory, "usage.json")["input_tokens"].is_null());
    assert!(core::lock(t.root()).is_ok());
}
#[tokio::test]
async fn cli_and_controller_share_process_lock() {
    let t = Project::new();
    let lock = core::lock(t.root()).unwrap();
    let r = std::process::Command::new(env!("CARGO_BIN_EXE_hexa-cli"))
        .arg("--root")
        .arg(t.root())
        .args(["run", "--config", "configs/single.toml"])
        .output()
        .unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("execution lock"));
    drop(lock);
    assert_eq!(t.run("single").await.status, Status::Completed);
}
#[tokio::test]
async fn orphan_is_marked_interrupted_without_replay() {
    let t = Project::new();
    let path = t
        .root()
        .join(format!("test-runs/RUN-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("events.jsonl"), "{\"seq\":4,\"elapsed_ms\":50}\n").unwrap();
    t.run("single").await;
    assert_eq!(val(&path, "result.json")["status"], "INTERRUPTED");
    assert_eq!(events(&path).last().unwrap()["seq"], 5);
    assert!(
        fs::read_to_string(path.join("events.jsonl"))
            .unwrap()
            .lines()
            .all(|line| serde_json::from_str::<Value>(line).is_ok()),
        "recovery must leave exactly one JSON object per line"
    );
}
#[tokio::test]
async fn original_package_mutation_does_not_change_an_active_run() {
    let t = Project::new();
    let path = t.root().join("protocols/single/prompt.md");
    let cfg = t.config("single");
    let r = core::run(
        t.root(),
        Ok(cfg),
        CancellationToken::new(),
        Arc::new(move |e| {
            if e["event"] == "preflight" {
                fs::write(&path, "replacement prompt").unwrap();
            }
        }),
    )
    .await
    .unwrap();
    let old = fs::read_to_string(r.directory.join("stages/deliver/prompts/template.md")).unwrap();
    assert!(old.contains("inputs.specification"));
    assert!(!old.contains("replacement prompt"));
}
#[test]
fn portable_paths_reject_links_devices_ads_and_parent_traversal() {
    for s in [
        "../x",
        "/tmp/x",
        "a\\b",
        "D:/a",
        "a/b:stream",
        "CON.txt",
        "a/..",
        "AUX",
        "x.",
        "a//b",
        "LPT¹.txt",
    ] {
        assert!(storage::relative(s).is_err(), "{s}");
    }
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("file");
    fs::write(&f, "data").unwrap();
    fs::hard_link(&f, t.path().join("alias")).unwrap();
    assert!(storage::read_file(&f, 100).is_err());
}
#[tokio::test]
async fn structured_terminal_response_and_file_reference_snapshots() {
    let t = Project::new();
    t.replace(
        "tasks/inventory/task.toml",
        "requires_files = true",
        "requires_files = false",
    );
    t.replace(
        "protocols/single/protocol.toml",
        "completion = \"explicit\"",
        "completion = \"response\"",
    );
    let path = t.root().join("protocols/single/protocol.toml");
    let mut protocol = fs::read_to_string(&path).unwrap();
    protocol.push_str("\n[stages.outputs]\nnote = \"file\"\ncollection = \"files\"\n");
    fs::write(path, protocol).unwrap();
    t.replay("single",json!([step(vec![write()]),{"text":"{\"note\":\"artifacts/a.txt\",\"collection\":[\"artifacts/a.txt\"]}","usage":{"input":5,"output":5}}]));
    let r = t.run("single").await;
    assert_eq!(r.status, Status::Completed);
    assert_eq!(
        val(&r.directory, "artifacts/result.json")["note"],
        "artifacts/a.txt"
    );
    assert_eq!(
        fs::read(r.directory.join("stages/deliver/files/artifacts/a.txt")).unwrap(),
        b"one"
    );
}
#[tokio::test]
async fn timeout_context_limit_and_api_errors_are_distinct() {
    let t = Project::new();
    t.replace("environments/mock.toml", "seconds = 90", "seconds = 1");
    t.replace(
        "environments/mock.toml",
        "tool_seconds = 10",
        "tool_seconds = 1",
    );
    assert_eq!(t.run("slow").await.status, Status::Timeout);
    t.replay(
        "single",
        json!([{"http_status":503,"error":"temporarily unavailable"}]),
    );
    assert_eq!(t.run("single").await.status, Status::ApiError);
    t.replay(
        "single",
        json!([{"http_status":400,"error":{"code":"context_length_exceeded"}}]),
    );
    assert_eq!(t.run("single").await.status, Status::ContextLimit);
}
#[tokio::test]
async fn invalid_package_is_a_recorded_terminal_state() {
    let t = Project::new();
    let mut cfg = t.config("single");
    cfg.run.task = "missing".into();
    let r = core::run(
        t.root(),
        Ok(cfg),
        CancellationToken::new(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(r.status, Status::InvalidPackage);
    assert!(r.directory.join("result.json").is_file());
}
#[tokio::test]
async fn image_tool_returns_original_bytes_and_readonly_inputs_are_enforced() {
    use hexa_harness::{
        tools::{Tool, lookup},
        workspace,
    };
    let t = Project::new();
    let p = t.pkg("single");
    let dir = tempfile::tempdir().unwrap();
    let mut ws = workspace::prepare(&p, dir.path(), "test").unwrap();
    workspace::initialize(ws.as_mut(), &p).await.unwrap();
    assert!(
        ws.write("inputs/specification.md", b"overwrite")
            .await
            .is_err()
    );
    assert!(ws.execute("echo test", 100).await.is_err());
    let img = include_bytes!("../test-fixtures/pixel.png");
    ws.write("figure.png", img).await.unwrap();
    match lookup("view_image")
        .unwrap()
        .invoke(
            &json!({"path":"figure.png"}),
            ws.as_ref(),
            &p.protocol.stages[0],
            &p.env,
        )
        .await
        .unwrap()
    {
        hexa_harness::tools::Effect::Result(v) => assert_eq!(v["mime"], "image/png"),
        _ => panic!("expected image result"),
    }
}
#[tokio::test]
#[ignore = "requires a local Docker Linux daemon and the registered image digest"]
async fn real_docker_workspace_policy_and_file_round_trip() {
    use hexa_harness::workspace;
    let t = Project::new();
    let mut cfg = t.config("single");
    cfg.run.environment = "docker".into();
    let p = package::load(t.root(), cfg).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let id = format!("RUN-{}", uuid::Uuid::new_v4());
    let mut ws = workspace::prepare(&p, dir.path(), &id).unwrap();
    let check = async {
        let meta = workspace::initialize(ws.as_mut(), &p).await?;
        anyhow::ensure!(meta["backend"] == "docker");
        ws.write("artifacts/note.txt", b"test").await?;
        let b = ws.read("artifacts/note.txt", 20).await?;
        anyhow::ensure!(b == b"test");
        let v = ws
            .execute("id -u; ls /sys/class/net; cat artifacts/note.txt", 4096)
            .await?;
        anyhow::ensure!(
            v["stdout"]
                .as_str()
                .unwrap_or("")
                .contains("65534\nlo\ntest")
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let cleanup = ws.cleanup().await;
    check.unwrap();
    cleanup.unwrap();
}
#[tokio::test]
async fn damaged_last_event_is_preserved_when_interrupted_log_is_repaired() {
    let t = Project::new();
    let d = t
        .root()
        .join(format!("test-runs/RUN-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&d).unwrap();
    let bytes = b"{\"seq\":2}\n{\"seq\":";
    fs::write(d.join("events.jsonl"), bytes).unwrap();
    t.run("single").await;
    assert_eq!(
        fs::read(d.join("events.before-recovery.jsonl")).unwrap(),
        bytes
    );
    let log = events(&d);
    assert_eq!(log.len(), 2);
    assert_eq!(log[1]["seq"], 3);
}
#[tokio::test]
async fn bad_output_schema_never_reaches_downstream_stage() {
    let t = Project::new();
    t.replay("static",json!([{"text":"{\"analysis\":{\"items\":2,\"units\":\"twenty\"}}","usage":{"input":3,"output":2}}]));
    let r = t.run("static").await;
    assert_eq!(r.status, Status::InvalidOutput);
    assert!(!r.directory.join("stages/deliver").exists());
    let mut x: Value =
        serde_json::from_str(include_str!("../test-fixtures/plan-valid.json")).unwrap();
    x["stages"][0]["output_schemas"] = json!({"analysis":{"$ref":"external.json"}});
    assert!(protocol::generated(&t.pkg("planned"), &x.to_string()).is_err());
}
#[tokio::test]
async fn explicit_planner_regeneration_is_charged_and_fixed_once() {
    let t = Project::new();
    t.replace(
        "protocols/planned-inventory/protocol.toml",
        "max_regenerations = 0",
        "max_regenerations = 1",
    );
    let mut seq = val(t.root(), "models/replays/planned.json")
        .as_array()
        .unwrap()
        .clone();
    seq.insert(0, json!({"text":"invalid","usage":{"input":2,"output":1}}));
    t.replay("planned", json!(seq));
    let r = t.run("planned").await;
    assert_eq!(r.status, Status::Completed);
    assert_eq!(val(&r.directory, "usage.json")["model_calls"], 6);
    assert!(r.directory.join("plan/rejected-0.json").is_file());
    assert_eq!(val(&r.directory, "plan/validation.json")["attempt"], 1);
}
#[tokio::test]
async fn tool_cost_and_size_budgets_have_observable_terminal_effects() {
    let t = Project::new();
    t.replace(
        "environments/mock.toml",
        "tool_calls = 48",
        "tool_calls = 1",
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::BudgetExceeded);
    assert_eq!(val(&r.directory, "usage.json")["tool_calls"], 1);
    t.replace(
        "environments/mock.toml",
        "tokens = 40000",
        "tokens = 40000\ncost_usd = 0.01",
    );
    t.replace(
        "models/mock-single.toml",
        "input_usd_per_million = 0",
        "input_usd_per_million = 1000000",
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::BudgetExceeded);
    assert_eq!(val(&r.directory, "usage.json")["cost_usd"], 18.0);
    assert_eq!(val(&r.directory, "usage.json")["tool_calls"], 0);
    let t = Project::new();
    t.replace(
        "environments/mock.toml",
        "context_bytes = 4194304",
        "context_bytes = 500",
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::ContextLimit);
    assert_eq!(val(&r.directory, "usage.json")["model_calls"], 0);
}
#[tokio::test]
async fn readonly_final_artifact_and_directory_submission() {
    let t = Project::new();
    t.replay(
        "single",
        json!([step(vec![
            write(),
            call(
                "more",
                "write_file",
                json!({"path":"artifacts/sub/b.txt","text":"two"})
            ),
            finish(json!(["artifacts"]))
        ])]),
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::Completed);
    assert_eq!(r.artifacts.len(), 2);
    assert!(
        fs::metadata(r.directory.join("artifacts/sub/b.txt"))
            .unwrap()
            .permissions()
            .readonly()
    );
    assert_eq!(
        fs::read(r.directory.join("package_snapshot/run.original.toml")).unwrap(),
        fs::read(t.root().join("configs/single.toml")).unwrap()
    );
}
#[test]
fn cli_accepts_registry_file_paths_and_records_effective_selection() {
    let t = Project::new();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hexa-cli"))
        .arg("--root")
        .arg(t.root())
        .args([
            "run",
            "--config",
            "configs/static.toml",
            "--protocol-file",
            "protocols/single/protocol.toml",
            "--model-file",
            "models/mock-single.toml",
            "--task-file",
            "tasks/inventory/task.toml",
            "--environment-file",
            "environments/mock.toml",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: core::RunResult = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        val(&result.directory, "manifest.json")["selection"]["run"]["model"],
        "mock-single"
    );
    assert!(
        fs::read_to_string(result.directory.join("package_snapshot/run.original.toml"))
            .unwrap()
            .contains("mock-static")
    );
}
