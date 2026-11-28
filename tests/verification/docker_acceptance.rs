use super::*;
use std::{
    process::{Command, Output},
    sync::Mutex,
    time::Duration,
};

fn docker(args: &[&str]) -> Output {
    let host = if cfg!(windows) {
        "npipe:////./pipe/docker_engine"
    } else {
        "unix:///var/run/docker.sock"
    };
    Command::new("docker")
        .args(["--host", host])
        .args(args)
        .output()
        .unwrap()
}

fn ok(args: &[&str]) -> String {
    let out = docker(args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn inventory(id: &str) -> Value {
    let label = format!("label=hexa.run={id}");
    json!({"containers":ok(&["ps","-a","--filter",&label,"--format","{{.ID}}"]),
           "volumes":ok(&["volume","ls","--filter",&label,"--format","{{.Name}}"])})
}

fn evidence(name: &str, value: &Value) {
    if let Some(root) = std::env::var_os("HEXA_P02_EVIDENCE_DIR") {
        storage::json(
            &Path::new(&root)
                .join("p03")
                .join(name)
                .join("observed.json"),
            value,
        )
        .unwrap();
    }
}

#[tokio::test]
#[ignore = "uses the real Docker engine and cancels the current fixture's active child"]
async fn cancel_during_real_child() {
    let project = Project::new();
    project.replay(
        "smoke-code",
        json!([
            step(vec![write()]),
            step(vec![call(
                "busy",
                "code_exec",
                json!({"command":"sleep 20"})
            )])
        ]),
    );
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let top = Arc::new(Mutex::new(String::new()));
    let capture = top.clone();
    let root = project.root().to_owned();
    let r = core::run(
        project.root(),
        Ok(project.config("smoke-docker-replay")),
        cancel,
        Arc::new(move |e| {
            if e["event"] == "tool_request" && e["detail"]["call"]["id"] == "busy" {
                let dir = root.join("test-runs").join(e["run_id"].as_str().unwrap());
                let writer = val(&dir, "environment.json")["container"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let stop = stop.clone();
                let capture = capture.clone();
                std::thread::spawn(move || {
                    for _ in 0..40 {
                        let output = docker(&["top", &writer, "-eo", "pid,comm"]);
                        let list = String::from_utf8_lossy(&output.stdout);
                        if list.split_whitespace().any(|word| word == "sleep") {
                            *capture.lock().unwrap() = list.into_owned();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(75));
                    }
                    stop.cancel();
                });
            }
        }),
    )
    .await
    .unwrap();
    let seen = top.lock().unwrap().clone();
    let after = inventory(&r.run_id);
    super::p03_cases::save("cancel", &r);
    evidence("cancel", &json!({"active_writer_top":seen,"after":after}));
    assert!(seen.contains("sleep"));
    assert_eq!(r.status, Status::Cancelled, "{}", r.reason);
    assert_eq!(after, json!({"containers":"","volumes":""}));
    assert_eq!(
        val(&r.directory, "collection_barrier.json")["writer_state"]["Pid"],
        0
    );
    assert_eq!(
        fs::read(r.directory.join("partial_artifacts/artifacts/a.txt")).unwrap(),
        b"one"
    );
}

struct VolumeHolder {
    id: String,
    owner: String,
}
impl Drop for VolumeHolder {
    fn drop(&mut self) {
        let out = docker(&[
            "inspect",
            "--format",
            "{{index .Config.Labels \"hexa.test-holder\"}}",
            &self.id,
        ]);
        if out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == self.owner {
            let _ = docker(&["container", "rm", &self.id]);
        }
    }
}

#[tokio::test]
#[ignore = "holds only the fixture's sealed volume to test failure, retry and cleanup gating"]
async fn real_cleanup_failure_preserves_submission_and_blocks_next_run() {
    let t = Project::new();
    let image = t.pkg("smoke-docker-replay").env.docker.unwrap().image;
    let holder = Arc::new(Mutex::new(None));
    let install = holder.clone();
    let first = core::run(
        t.root(),
        Ok(t.config("smoke-docker-replay")),
        CancellationToken::new(),
        Arc::new(move |e| {
            if e["event"] == "workspace_sealed" {
                let volume = e["detail"]["volume"].as_str().unwrap();
                let owner = e["run_id"].as_str().unwrap().to_owned();
                let mount =
                    format!("type=volume,source={volume},target=/hold,readonly,volume-nocopy");
                let label = format!("hexa.test-holder={owner}");
                let id = ok(&[
                    "create",
                    "--pull=never",
                    "--network",
                    "none",
                    "--read-only",
                    "--user",
                    "65534:65534",
                    "--cap-drop",
                    "ALL",
                    "--label",
                    &label,
                    "--mount",
                    &mount,
                    &image,
                    "true",
                ]);
                *install.lock().unwrap() = Some(VolumeHolder { id, owner });
            }
        }),
    )
    .await
    .unwrap();
    let before = val(&first.directory, "cleanup.json");
    let accepted = val(&first.directory, "artifact_manifest.json");
    super::p03_cases::save("cleanup-failed", &first);
    assert_eq!(first.reason_code, Some(core::ReasonCode::CleanupFailed));
    assert_eq!(json!(first.artifacts), accepted);
    assert_eq!(first.artifacts.len(), 2);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let collect = seen.clone();
    let blocked = core::run(
        t.root(),
        Ok(t.config("smoke-docker-replay")),
        CancellationToken::new(),
        Arc::new(move |e| collect.lock().unwrap().push(e)),
    )
    .await
    .unwrap_err();
    let gated = seen.lock().unwrap().clone();
    assert!(
        gated
            .iter()
            .any(|e| e["event"] == "previous_cleanup_blocked")
    );
    assert!(!gated.iter().any(|e| e["event"] == "run_started"));
    let pending = inventory(&first.run_id);
    let handle = holder.lock().unwrap().take().unwrap();
    let holder_id = handle.id.clone();
    drop(handle);
    let retry = t.run("smoke-docker-replay").await;
    let recovered = val(&first.directory, "cleanup.json");
    let after = inventory(&first.run_id);
    let retry_after = inventory(&retry.run_id);
    super::p03_cases::save("cleanup-retry", &retry);
    let observation = json!({"failed":before,"volume_holder_id":holder_id,"gated_events":gated,"blocked_error":blocked.to_string(),
          "pending_inventory":pending,"recovered":recovered,"after":after,"retry_after":retry_after});
    evidence("cleanup-failed", &observation);
    assert_eq!(retry.status, Status::Completed, "{}", retry.reason);
    assert_eq!(before["state"], "FAILED");
    assert_ne!(pending["volumes"], "");
    assert_eq!(recovered["state"], "COMPLETED");
    assert_eq!(after, json!({"containers":"","volumes":""}));
    assert_eq!(retry_after, after);
}
