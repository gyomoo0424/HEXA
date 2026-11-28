use super::*;
use hexa_harness::{registry, research};
use std::collections::BTreeMap;

const SC: &str = "Example_Task";
const USER: &str = "Original\r\n  spacing 한글\n";
const SYS: &str = "System\r\n<my_xr_experience>\n";
fn source(root: &Path) -> Value {
    let mut rows = vec![];
    for (name, dest, role, bytes) in [
        (
            "Prompt.txt",
            "specification.txt",
            "user_prompt",
            USER.as_bytes(),
        ),
        ("System.txt", "system.txt", "system_prompt", SYS.as_bytes()),
        (
            "References/sample.dat",
            "references/sample.dat",
            "reference",
            &[0, 1, 255][..],
        ),
    ] {
        let path = format!("01_Scenarios/{SC}/Source/{name}");
        storage::atomic(&root.join(&path), bytes).unwrap();
        rows.push(json!({"path":path,"destination":dest,"role":role,"bytes":bytes.len(),"sha256":storage::sha(bytes)}));
    }
    let v = json!({"schema_version":1,"path_base":"Synthetic","default":"deny","scenarios":{SC:{"approved_generation_files":rows}}});
    write_list(root, &v);
    v
}
fn write_list(root: &Path, v: &Value) {
    storage::json(&root.join("08_Provenance/generation-allowlist.json"), v).unwrap();
}
fn manual(user: &str) -> registry::Draft {
    registry::manual(
        "sample",
        "Example",
        "synthetic",
        user,
        Some(SYS),
        &BTreeMap::from([
            ("a.dat".into(), vec![0, 255]),
            ("b.csv".into(), b"r\n1\n".to_vec()),
        ]),
        true,
        None,
    )
    .unwrap()
}
#[test]
fn registration_atomic_conflict_revision_and_snapshots() {
    let t = Project::new();
    let before = registry::publish(t.root(), manual(USER), None).unwrap();
    assert_eq!(before.user, USER);
    assert_eq!(before.system.as_deref(), Some(SYS));
    assert_eq!(before.refs.len(), 2);
    assert!(registry::publish(t.root(), manual("changes"), None).is_err());
    let mut c = t.config("single");
    c.run.task = "sample".into();
    let p = package::load(t.root(), c).unwrap();
    let after = registry::publish(t.root(), manual("changed"), Some(&before.revision)).unwrap();
    assert_ne!(before.revision, after.revision);
    assert_eq!(after.user, "changed");
    assert!(registry::publish(t.root(), manual("stale"), Some(&before.revision)).is_err());
    assert_eq!(p.snapshot["task/specification.txt"], USER.as_bytes());
    assert!(p.inputs.values().all(|b| b != SYS.as_bytes()));
    let mut broken = manual("hello");
    broken.task.id = "broken".into();
    broken.files.remove("system.txt");
    assert!(registry::publish(t.root(), broken, None).is_err());
    assert!(!t.root().join("tasks/broken").exists());
}
#[test]
fn project_bytes_pinned_read_only_and_no_extras() {
    let src = tempfile::tempdir().unwrap();
    source(src.path());
    let t = Project::new();
    let p = research::Project::open(src.path()).unwrap();
    let d = p
        .draft(SC, "sample", "Example", Some("txt".into()))
        .unwrap();
    let saved = registry::publish(t.root(), d, None).unwrap();
    assert_eq!(saved.user, USER);
    assert_eq!(saved.refs.len(), 1);
    assert!(registry::publish(t.root(), manual("changed"), Some(&saved.revision)).is_err());
    storage::atomic(
        &t.root().join("tasks/sample/references/extra.txt"),
        b"extra",
    )
    .unwrap();
    assert!(registry::details(t.root(), "sample").is_err());
    let mut c = t.config("single");
    c.run.task = "sample".into();
    assert!(package::load(t.root(), c).is_err());
}
#[test]
fn project_import_denies_unsafe_missing_or_modified_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = source(root);
    let project = research::Project::open(root).unwrap();
    for (field, val) in [
        ("path", json!("../outside")),
        (
            "path",
            json!("01_Scenarios/Example_Task/Evaluation/Rubric/r.json"),
        ),
        (
            "path",
            json!("01_Scenarios/Example_Task/Source/Metadata.json"),
        ),
        ("path", json!("01_Scenarios/Example_Task/Source/missing")),
        ("destination", json!("references/sample.dat")),
        ("role", json!("expert")),
        ("bytes", json!(1)),
        ("sha256", json!("0".repeat(64))),
    ] {
        let mut v = original.clone();
        v["scenarios"][SC]["approved_generation_files"][0][field] = val;
        write_list(root, &v);
        assert!(project.draft(SC, "sample", "sample", None).is_err());
        assert!(
            research::Project::open(root)
                .unwrap()
                .draft(SC, "sample", "sample", None)
                .is_err()
        );
    }
    let mut v = original.clone();
    v["default"] = json!("allow");
    write_list(root, &v);
    assert!(research::Project::open(root).is_err());
    write_list(root, &original);
    fs::write(
        root.join(format!("01_Scenarios/{SC}/Source/Prompt.txt")),
        "X",
    )
    .unwrap();
    assert!(project.draft(SC, "sample", "sample", None).is_err());
}
#[test]
fn context_known_byte_limits_and_unverified_token_fit() {
    let t = Project::new();
    let mut p = t.pkg("single");
    p.system_prompt = Some("a".repeat(120));
    p.model.max_request_bytes = Some(110);
    assert!(context::preflight_size(&p).is_err());
    p.model.max_request_bytes = Some(10000);
    let fit = context::preflight_size(&p).unwrap();
    assert_eq!(fit["exact_token_fit"], "UNVERIFIED");
    assert_eq!(fit["system_only_token_estimate"], 30);
    p.model.context_window_tokens = Some(u64::from(p.model.max_output_tokens));
    assert!(context::preflight_size(&p).is_err());
}
#[test]
fn profiles_validate_limits_isolation_and_conflicts() {
    let t = Project::new();
    let root = t.root();
    let mut e = t.pkg("smoke-docker-replay").env;
    e.id = "isolated".into();
    let put = |e: &package::Environment, revision| {
        registry::save_profile(
            root,
            "environments",
            &e.id,
            toml::to_string(e).unwrap().as_bytes(),
            revision,
        )
    };
    put(&e, None).unwrap();
    assert!(put(&e, None).is_err());
    let sha = storage::sha(&fs::read(root.join("environments/isolated.toml")).unwrap());
    e.workspace.network = true;
    assert!(put(&e, Some(&sha)).is_err());
    e.workspace.network = false;
    e.limits.seconds = 15;
    put(&e, Some(&sha)).unwrap();
    let mut m = t.pkg("single").model;
    m.id = "new-model".into();
    m.context_window_tokens = Some(1);
    assert!(
        registry::save_profile(
            root,
            "models",
            &m.id,
            toml::to_string(&m).unwrap().as_bytes(),
            None
        )
        .is_err()
    );
}
#[tokio::test]
async fn synthetic_project_pilot_main_index_and_failure_independent() {
    let t = Project::new();
    let src = tempfile::tempdir().unwrap();
    source(src.path());
    let p = research::Project::open(src.path()).unwrap();
    registry::publish(
        t.root(),
        p.draft(SC, "synthetic", "Synthetic", Some("md".into()))
            .unwrap(),
        None,
    )
    .unwrap();
    let mut c = t.config("single");
    c.run.task = "synthetic".into();
    c.metadata.insert("repetition".into(), json!(2));
    for class in ["Pilot", "Main"] {
        c.metadata.insert("experiment_type".into(), json!(class));
        let r = core::run(
            t.root(),
            Ok(c.clone()),
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
        assert_eq!(r.status, Status::Completed, "{}", r.reason);
        let index = research::Experiment {
            project: p.clone(),
            scenario: SC.into(),
            class: class.into(),
        };
        let manifest = val(&r.directory, "manifest.json");
        assert_eq!(
            manifest["selection"]["metadata"]["experiment_type"],
            "Development"
        );
        assert!(index.index(&r.directory).is_err());
        assert!(
            index
                .indexed_repetitions(t.root(), &c.run)
                .unwrap()
                .is_empty()
        );

        // Construct a historical HTTPS receipt in a separate fixture; there is no provider client.
        let fixture = tempfile::tempdir().unwrap();
        let live = fixture.path().join(&r.run_id);
        let mut historical = manifest.clone();
        historical["provider"] = json!("openai");
        historical["model_id"] = json!("archived-model-identifier");
        historical["selection"]["metadata"]["experiment_type"] = json!(class);
        let origin = "package_snapshot/task/origin.json";
        storage::atomic(
            &live.join(origin),
            &fs::read(r.directory.join(origin)).unwrap(),
        )
        .unwrap();
        storage::json(
            &live.join("result.json"),
            &json!({"run_id":r.run_id,"status":"API_ERROR"}),
        )
        .unwrap();
        for transport in [Value::Null, json!("replay"), json!("loopback_http_mock")] {
            historical["transport"] = transport;
            storage::json(&live.join("manifest.json"), &historical).unwrap();
            assert!(index.index(&live).is_err());
        }
        historical["transport"] = json!("provider_https");
        storage::json(&live.join("manifest.json"), &historical).unwrap();
        let out = index.index(&live).unwrap();
        let pointer: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
        for key in ["provider", "transport", "model_id", "run_id"] {
            assert_eq!(pointer[key], historical[key]);
        }
        assert_eq!(pointer["status"], "API_ERROR");
        assert_eq!(
            index
                .indexed_repetitions(t.root(), &c.run)
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            vec![2]
        );
        let mut other = c.run.clone();
        other.environment = "different-environment".into();
        assert!(
            index
                .indexed_repetitions(t.root(), &other)
                .unwrap()
                .is_empty()
        );
        assert!(index.index(&live).is_err());
        assert!(index.occupied("single", "mock-single", 2).unwrap());
        assert_eq!(
            val(
                out.parent().unwrap(),
                out.file_name().unwrap().to_str().unwrap()
            )["run_id"],
            r.run_id
        );
        assert!(index.index(&r.directory).is_err());
        assert_eq!(val(&r.directory, "result.json")["status"], "COMPLETED");
        let wrong = research::Experiment {
            class: "Development".into(),
            ..index
        };
        assert!(wrong.index(&live).is_err());
    }
}
#[test]
fn provider_session_keys_take_precedence_without_global_mutation() {
    let t = Project::new();
    let mut m: package::Model = registry::read_profile(t.root(), "models", "openai").unwrap();
    m.api_key_env = Some("HEXA_P04_UNSET_FIXTURE_ONLY".into());
    assert!(hexa_harness::adapters::selected_credential(&m, None).is_err());
    assert_eq!(
        hexa_harness::adapters::selected_credential(&m, Some("synthetic-input")).unwrap(),
        "synthetic-input"
    );
    assert!(hexa_harness::adapters::selected_credential(&m, Some(" ")).is_err());
    assert!(std::env::var_os("HEXA_P04_UNSET_FIXTURE_ONLY").is_none());
}

#[test]
#[ignore = "requires the local pinned Docker image"]
fn docker_does_not_receive_provider_credentials() {
    let t = Project::new();
    let calls = json!([{"id":"c","usage":{"input":2,"output":1},"calls":[{"id":"c1","name":"code_exec","args":{"command":"python3 -c \"import os; from pathlib import Path; names=['OPENAI_API_KEY','ANTHROPIC_API_KEY','GEMINI_API_KEY']; assert all(k not in os.environ for k in names); Path('artifacts').mkdir(exist_ok=True); Path('artifacts/check.txt').write_text('absent')\""}}]},{"id":"f","usage":{"input":2,"output":1},"calls":[{"id":"f1","name":"finish","args":{"paths":["artifacts/check.txt"],"reason":"presence check"}}]}]);
    t.replay("smoke-code", calls);
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_hexa-cli"));
    child.env_clear();
    for k in [
        "SYSTEMROOT",
        "WINDIR",
        "PATH",
        "TEMP",
        "TMP",
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "HOME",
        "SYSTEMDRIVE",
        "COMSPEC",
        "PATHEXT",
        "PROGRAMDATA",
    ] {
        if let Some(v) = std::env::var_os(k) {
            child.env(k, v);
        }
    }
    let secret = format!("p04-docker-fixture-{}", uuid::Uuid::new_v4());
    for k in ["OPENAI_API_KEY", "GEMINI_API_KEY", "ANTHROPIC_API_KEY"] {
        child.env(k, &secret);
    }
    let output = child
        .args([
            "--root",
            t.root().to_str().unwrap(),
            "run",
            "--config",
            "configs/smoke-docker-replay.toml",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let r: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(r["status"], "COMPLETED");
    let dir = t
        .root()
        .join("test-runs")
        .join(r["run_id"].as_str().unwrap());
    assert_eq!(
        fs::read(dir.join("artifacts/check.txt")).unwrap(),
        b"absent"
    );
    for n in storage::list(&dir, "").unwrap() {
        let data = fs::read(dir.join(n)).unwrap();
        assert!(!data.windows(secret.len()).any(|w| w == secret.as_bytes()));
    }
}

#[test]
fn child_process_fixture_environment_and_session_precedence() {
    const FLAG: &str = "HEXA_P04_CHILD_CREDENTIAL_TEST";
    const VAR: &str = "HEXA_P04_FAKE_FALLBACK";
    if std::env::var_os(FLAG).is_some() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut m: package::Model = registry::read_profile(base, "models", "openai").unwrap();
        m.api_key_env = Some(VAR.into());
        assert_eq!(
            hexa_harness::adapters::selected_credential(&m, None).unwrap(),
            "synthetic-fallback"
        );
        assert_eq!(
            hexa_harness::adapters::selected_credential(&m, Some("synthetic-session")).unwrap(),
            "synthetic-session"
        );
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "p04_cases::child_process_fixture_environment_and_session_precedence",
        ])
        .env(FLAG, "1")
        .env(VAR, "synthetic-fallback")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
}
#[tokio::test]
async fn serialized_request_cap_stops_before_any_model_call() {
    let t = Project::new();
    let d = registry::publish(t.root(), manual(USER), None).unwrap();
    let mut cfg = t.config("single");
    cfg.run.task = d.task.id;
    let path = t.root().join("models/mock-single.toml");
    let mut v: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    v.as_table_mut()
        .unwrap()
        .insert("max_request_bytes".into(), toml::Value::Integer(90));
    fs::write(path, toml::to_string(&v).unwrap()).unwrap();
    let r = core::run(
        t.root(),
        Ok(cfg),
        CancellationToken::new(),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(r.status, Status::ContextLimit);
    assert_eq!(val(&r.directory, "usage.json")["model_calls"], 0);
}
