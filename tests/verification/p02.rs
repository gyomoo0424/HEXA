use super::*;
use hexa_harness::{adapters, runtime::Runtime, workspace};
use std::path::PathBuf;

#[tokio::test]
async fn operator_stop_between_same_turn_tools_precedes_submission() {
    let t = Project::new();
    let cancel = CancellationToken::new();
    let notify = cancel.clone();
    let r = core::run(
        t.root(),
        Ok(t.config("single")),
        cancel,
        Arc::new(move |e| {
            if e["event"] == "tool_request" && e["detail"]["call"]["name"] == "finish" {
                notify.cancel();
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(r.status, Status::Cancelled);
    assert!(r.artifacts.is_empty());
    assert!(
        r.directory
            .join("partial_artifacts/artifacts/inventory.md")
            .is_file()
    );
    save_run(&r.directory, "stop-before-finish");
}
#[tokio::test]
async fn stop_at_collection_and_after_publication_have_distinct_results() {
    for (event, expected) in [
        ("artifact_collection_started", Status::Cancelled),
        ("artifacts_collected", Status::Cancelled),
        ("cleanup_started", Status::Completed),
    ] {
        let t = Project::new();
        let cancel = CancellationToken::new();
        let set = cancel.clone();
        let r = core::run(
            t.root(),
            Ok(t.config("single")),
            cancel,
            Arc::new(move |e| {
                if e["event"] == event {
                    set.cancel();
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(r.status, expected);
        assert_eq!(
            r.directory.join("artifacts/inventory.md").exists(),
            expected == Status::Completed
        );
        assert!(core::lock(t.root()).is_ok());
        save_run(&r.directory, event);
    }
}
fn save_run(dir: &Path, label: &str) {
    if let Some(out) = std::env::var_os("HEXA_P02_EVIDENCE_DIR") {
        fn copy(src: &Path, dst: &Path) {
            fs::create_dir_all(dst).unwrap();
            for e in fs::read_dir(src).unwrap() {
                let e = e.unwrap();
                if e.file_type().unwrap().is_dir() {
                    copy(&e.path(), &dst.join(e.file_name()));
                } else {
                    fs::copy(e.path(), dst.join(e.file_name())).unwrap();
                }
            }
        }
        copy(dir, &PathBuf::from(out).join("test-logs/cases").join(label));
    }
}
#[tokio::test]
async fn freeze_all_package_inputs_before_first_call() {
    let t = Project::new();
    let cfg = t.config("static");
    let files = [
        "tasks/inventory/task.toml",
        "tasks/inventory/specification.md",
        "tasks/inventory/references/inventory.csv",
        "protocols/static-inventory/protocol.toml",
        "protocols/static-inventory/prompts/analyze.md",
        "models/mock-static.toml",
        "models/replays/static.json",
        "environments/mock.toml",
        "configs/static.toml",
    ];
    let root = t.root().to_path_buf();
    let frozen = t.pkg("static").snapshot;
    let r = core::run(
        t.root(),
        Ok(cfg),
        CancellationToken::new(),
        Arc::new(move |e| {
            if e["event"] == "preflight" {
                for n in files {
                    fs::write(root.join(n), "modified-after-preflight").unwrap();
                }
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(r.status, Status::Completed);
    for (k, old) in frozen {
        assert_eq!(
            old,
            fs::read(r.directory.join("package_snapshot").join(k)).unwrap()
        );
    }
    let inputs = fs::read_to_string(
        r.directory
            .join("workspace/inputs/references/inventory.csv"),
    )
    .unwrap();
    assert!(!inputs.contains("modified-after"));
    let u = val(&r.directory, "usage.json");
    assert_eq!(u["input_tokens"], 72);
    assert_eq!(t.run("single").await.status, Status::InvalidPackage);
    save_run(&r.directory, "frozen");
}
#[test]
fn invalid_package_fields_and_paths() {
    let table = [
        (
            "tasks/inventory/task.toml",
            "schema_version = 1",
            "schema_version = 9",
        ),
        (
            "tasks/inventory/task.toml",
            "id = \"inventory\"",
            "id = \"different\"",
        ),
        ("tasks/inventory/task.toml", "specification.md", "absent.md"),
        ("tasks/inventory/task.toml", "references/", "missing-refs/"),
        ("tasks/inventory/task.toml", "artifacts/", "../artifacts/"),
        (
            "protocols/single/protocol.toml",
            "workspace_scope = \"run\"",
            "workspace_scope = \"global\"",
        ),
        (
            "protocols/single/protocol.toml",
            "session = \"fresh\"",
            "session = \"unknown\"",
        ),
        (
            "protocols/single/protocol.toml",
            "terminal = true",
            "terminal = false",
        ),
        (
            "environments/mock.toml",
            "references_readonly = true",
            "references_readonly = false",
        ),
        ("environments/mock.toml", "seconds = 90", "seconds = 0"),
        ("environments/mock.toml", "list_files", "invalid_tool"),
        (
            "models/mock-single.toml",
            "max_output_tokens = 1024",
            "max_output_tokens = 0",
        ),
    ];
    for (path, a, b) in table {
        let t = Project::new();
        t.replace(path, a, b);
        assert!(
            package::load(t.root(), t.config("single")).is_err(),
            "{path}: {b}"
        );
    }
}
#[test]
fn rejects_dynamic_permission_fields_and_invalid_graphs() {
    let t = Project::new();
    let p = t.pkg("planned");
    let plan: Value =
        serde_json::from_str(include_str!("../../test-fixtures/p02/stages.json")).unwrap();
    for k in [
        "tools",
        "allowed_tools",
        "limits",
        "api_key_env",
        "network",
        "mounts",
        "environment",
        "model",
        "backend",
        "workspace",
        "permissions",
        "output_directory",
        "max_output_tokens",
    ] {
        for at_stage in [false, true] {
            let mut v = plan.clone();
            if at_stage {
                v["stages"][0][k] = json!("fixture");
            } else {
                v[k] = json!("fixture");
            }
            assert!(protocol::generated(&p, &v.to_string()).is_err(), "{k}");
        }
    }
    for (key, value) in [
        ("id", json!("beta")),
        ("depends_on", json!(["alpha"])),
        ("depends_on", json!(["missing"])),
        ("inputs", json!({"bad":"stage.join.missing"})),
        ("completion", json!("maybe")),
        ("session", json!("current")),
        ("terminal", json!(true)),
    ] {
        let mut v = plan.clone();
        v["stages"][0][key] = value;
        assert!(protocol::generated(&p, &v.to_string()).is_err(), "{key}");
    }
    for key in ["id", "session", "prompt", "completion"] {
        let mut v = plan.clone();
        v["stages"][0].as_object_mut().unwrap().remove(key);
        assert!(protocol::generated(&p, &v.to_string()).is_err());
    }
    for raw in ["bad", "[]", "{}", "{\"stages\":[]}"] {
        assert!(protocol::generated(&p, raw).is_err());
    }
    assert!(protocol::generated(&p, &" ".repeat(p.env.limits.plan_bytes + 1)).is_err());
}
#[tokio::test]
async fn terminal_order_and_preceding_recoverable_tool_error() {
    let pairs = [
        (
            "finish-write",
            vec![finish(json!(["artifacts/a.txt"])), write()],
        ),
        (
            "complete-finish",
            vec![
                call("mid", "complete_stage", json!({"outputs":{}})),
                finish(json!(["artifacts/a.txt"])),
            ],
        ),
        (
            "finish-abandon",
            vec![
                finish(json!(["artifacts/a.txt"])),
                call("quit", "abandon", json!({"reason":"test"})),
            ],
        ),
        (
            "double-finish",
            vec![
                finish(json!(["artifacts/a.txt"])),
                call("two", "finish", json!({"reason":"two","paths":[]})),
            ],
        ),
    ];
    for (name, calls) in pairs {
        let t = Project::new();
        t.replay(
            "single",
            json!([
                step(calls),
                step(vec![call("last", "abandon", json!({"reason":"fallback"}))])
            ]),
        );
        let r = t.run("single").await;
        assert_eq!(r.status, Status::Abandoned, "{name}");
        assert!(r.artifacts.is_empty());
        assert!(val(&r.directory, "stages/deliver/tools/0001.json")["error"] == true);
        save_run(&r.directory, name);
    }
    let t = Project::new();
    t.replay(
        "single",
        json!([step(vec![
            write(),
            call("bad", "read_file", json!({"path":"missing"})),
            finish(json!(["artifacts/a.txt"]))
        ])]),
    );
    let r = t.run("single").await;
    assert_eq!(r.status, Status::Completed);
    assert_eq!(
        val(&r.directory, "stages/deliver/tools/0002.json")["error"],
        true
    );
    save_run(&r.directory, "recoverable-tool");
}
#[tokio::test]
async fn rejected_submissions_and_overlapping_receipts() {
    for (n, paths, expected) in [
        ("empty", json!([]), Status::InvalidSubmission),
        ("outside", json!(["draft.txt"]), Status::InvalidSubmission),
        (
            "absent",
            json!(["artifacts/absent"]),
            Status::InvalidSubmission,
        ),
        (
            "duplicate",
            json!(["artifacts/a.txt", "artifacts/a.txt"]),
            Status::InvalidOutput,
        ),
        (
            "overlap",
            json!(["artifacts", "artifacts/a.txt"]),
            Status::Completed,
        ),
    ] {
        let t = Project::new();
        t.replay("single", json!([step(vec![write(), finish(paths)])]));
        let r = t.run("single").await;
        assert_eq!(r.status, expected, "{n}");
        if expected == Status::Completed {
            assert_eq!(r.artifacts.len(), 1);
        }
        save_run(&r.directory, n);
    }
}
#[tokio::test]
async fn office_bytes_and_nested_files_survive_collection() {
    let t = Project::new();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("test-fixtures/p02");
    for name in ["inventory.pptx", "inventory.xlsx"] {
        fs::copy(
            src.join(name),
            t.root().join("tasks/inventory/references").join(name),
        )
        .unwrap();
    }
    let p = t.pkg("single");
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace::prepare(&p, tmp.path(), "office-fixture").unwrap();
    workspace::initialize(ws.as_mut(), &p).await.unwrap();
    for name in ["inventory.pptx", "inventory.xlsx"] {
        let bytes = ws
            .read(
                &format!("inputs/references/{name}"),
                p.env.limits.artifact_bytes,
            )
            .await
            .unwrap();
        ws.write(&format!("artifacts/{name}"), &bytes)
            .await
            .unwrap();
    }
    ws.write("artifacts/sub/sample.json", b"{\"sample\":7}")
        .await
        .unwrap();
    let files = ws
        .collect_artifacts(&["artifacts".into()], p.env.limits.artifact_bytes)
        .await
        .unwrap();
    let receipts = storage::publish(&tmp.path().join("outputs"), &files).unwrap();
    storage::json(&tmp.path().join("receipts.json"), &receipts).unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(
        files["artifacts/inventory.xlsx"],
        fs::read(src.join("inventory.xlsx")).unwrap()
    );
    save_run(tmp.path(), "office-transfer");
}
#[tokio::test]
async fn fatal_backend_tool_failure_classification() {
    let t = Project::new();
    t.replay(
        "single",
        json!([step(vec![call(
            "code",
            "code_exec",
            json!({"command":"true"})
        )])]),
    );
    let p = t.pkg("docker-mock");
    let client = adapters::client(&p).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut trace = storage::trace::Trace::new(tmp.path(), Arc::new(|_| {})).unwrap();
    let mut mock = p.clone();
    mock.env.backend = package::Backend::Mock;
    let mut ws = workspace::prepare(&mock, &trace.dir, &trace.id).unwrap();
    workspace::initialize(ws.as_mut(), &mock).await.unwrap();
    let mut meter = core::Meter::default();
    let mut rt = Runtime::new(&p, &mut trace, ws.as_ref(), client, &mut meter);
    let error = rt.execute().await.unwrap_err();
    assert_eq!(error.status, Status::ToolError);
    assert_eq!(meter.tools, 1);
    trace.result(error.status, error.reason, vec![]).unwrap();
    save_run(&trace.dir, "fatal-tool-injected");
}
#[tokio::test]
async fn interrupted_event_without_newline_keeps_sequence() {
    let t = Project::new();
    let dir = t
        .root()
        .join("test-runs/RUN-00000000-0000-4000-8000-000000000010");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("events.jsonl"),
        br#"{"seq":1,"elapsed_ms":10,"event":"run_started"}"#,
    )
    .unwrap();
    t.run("single").await;
    let log = events(&dir);
    assert_eq!(log.len(), 2);
    assert_eq!(log[1]["seq"], 2);
    assert_eq!(val(&dir, "result.json")["status"], "INTERRUPTED");
    assert!(
        !fs::read(dir.join("events.before-recovery.jsonl"))
            .unwrap()
            .ends_with(b"\n")
    );
    save_run(&dir, "no-newline");
}
#[tokio::test]
async fn interrupted_finalization_reconciles_committed_outcome_once() {
    let t = Project::new();
    let r = t.run("single").await;
    let mut log = events(&r.directory);
    log.pop();
    let s = log
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(r.directory.join("events.jsonl"), s).unwrap();
    fs::write(r.directory.join("finalization.pending"), "fixture").unwrap();
    t.run("single").await;
    t.run("single").await;
    let log = events(&r.directory);
    assert_eq!(log.iter().filter(|e| e["event"] == "run_ended").count(), 1);
    assert_eq!(log.last().unwrap()["detail"]["recovered"], true);
    assert_eq!(val(&r.directory, "result.json")["status"], "COMPLETED");
    save_run(&r.directory, "committed-recovery");
}
#[test]
fn credential_lookup_fails_for_unset_fixture_name() {
    let t = Project::new();
    let mut m = t.pkg("single").model;
    m.api_key_env = Some(format!("HEXA_UNUSED_{}", uuid::Uuid::new_v4().simple()));
    assert!(
        adapters::credential(&m)
            .unwrap_err()
            .to_string()
            .contains("is unset")
    );
}
