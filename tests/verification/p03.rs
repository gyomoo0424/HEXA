use super::*;
use hexa_harness::{core::ReasonCode, workspace};
use std::path::PathBuf;

pub(super) fn save(name: &str, r: &core::RunResult) {
    if let Some(out) = std::env::var_os("HEXA_P02_EVIDENCE_DIR") {
        let dst = PathBuf::from(out).join("p03").join(name);
        for path in storage::list(&r.directory, "").unwrap() {
            storage::atomic(&dst.join(&path), &fs::read(r.directory.join(path)).unwrap()).unwrap();
        }
    }
}
#[tokio::test]
async fn reason_codes_match_final_meter_and_stage() {
    for (name, code, calls) in [
        ("token-over", ReasonCode::TokenBudgetExceeded, 1),
        ("token-at", ReasonCode::TokenBudgetReached, 1),
        ("cost-over", ReasonCode::CostBudgetExceeded, 1),
        ("cost-at", ReasonCode::CostBudgetReached, 1),
        ("no-price", ReasonCode::CostUnavailable, 0),
        ("no-usage", ReasonCode::UsageUnavailable, 1),
        ("model-limit", ReasonCode::ModelCallLimit, 1),
        ("tool-limit", ReasonCode::ToolCallLimit, 2),
    ] {
        let t = Project::new();
        let env = "environments/mock.toml";
        let model = t.root().join("models/mock-smoke.toml");
        match name {
            "token-over" | "token-at" => t.replace(
                env,
                "tokens = 40000",
                if name == "token-over" {
                    "tokens = 22"
                } else {
                    "tokens = 23"
                },
            ),
            "cost-over" | "cost-at" | "no-price" => {
                t.replace(
                    env,
                    "tokens = 40000",
                    if name == "cost-at" {
                        "tokens = 40000\ncost_usd = 18.0"
                    } else {
                        "tokens = 40000\ncost_usd = 1.0"
                    },
                );
                let original = fs::read_to_string(&model).unwrap();
                if name == "no-price" {
                    fs::write(&model, original.split("[pricing]").next().unwrap()).unwrap();
                } else {
                    fs::write(
                        &model,
                        original.replace(
                            "input_usd_per_million = 0",
                            "input_usd_per_million = 1000000",
                        ),
                    )
                    .unwrap();
                }
            }
            "no-usage" => t.replay("smoke", json!([{"text":"no counts"}])),
            "model-limit" => t.replace(env, "model_calls = 24", "model_calls = 1"),
            "tool-limit" => t.replace(env, "tool_calls = 48", "tool_calls = 1"),
            _ => unreachable!(),
        }
        let r = t.run("smoke-mock").await;
        let u = val(&r.directory, "usage.json");
        assert_eq!(
            (r.status, r.reason_code),
            (Status::BudgetExceeded, Some(code)),
            "{name}"
        );
        assert_eq!(u["termination_reason_code"], json!(code));
        assert_eq!(u["model_calls"], calls);
        if calls > 0 {
            assert_eq!(
                val(&r.directory, "stages/smoke/stage_result.json")["reason_code"],
                json!(code)
            );
        }
        if name == "no-price" || name == "no-usage" {
            assert!(u["cost_usd"].is_null());
        }
        if name == "no-usage" {
            assert!(u["input_tokens"].is_null() && u["usage_complete"] == false);
        }
        save(&format!("budget/{name}"), &r);
    }
}
#[tokio::test]
async fn mock_seal_rejects_writes_during_and_after_multi_file_collection() {
    let t = Project::new();
    let p = t.pkg("smoke-mock");
    let d = tempfile::tempdir().unwrap();
    let mut w = workspace::prepare(&p, d.path(), "test").unwrap();
    workspace::initialize(w.as_mut(), &p).await.unwrap();
    w.write("artifacts/a", b"first").await.unwrap();
    w.write("artifacts/sub/b", b"second").await.unwrap();
    let barrier = w.seal().await.unwrap();
    assert_eq!(barrier["method"], "single_writer_mock");
    let roots = vec!["artifacts".to_owned()];
    let (attempt, files) = tokio::join!(
        w.write("artifacts/a", b"changed"),
        w.collect_artifacts(&roots, 11)
    );
    assert!(attempt.is_err());
    let files = files.unwrap();
    assert_eq!(files["artifacts/a"], b"first");
    assert_eq!(files["artifacts/sub/b"], b"second");
    assert!(w.write("artifacts/third", b"late").await.is_err());
    assert_eq!(files, w.collect_artifacts(&roots, 11).await.unwrap());
}
#[tokio::test]
async fn common_smoke_mock_and_vendor_registrations() {
    let t = Project::new();
    for name in ["openai", "anthropic", "gemini", "docker-replay"] {
        let p = t.pkg(&format!("smoke-{name}"));
        assert_eq!(p.env.backend, package::Backend::Docker);
        assert_eq!(p.protocol.id, "smoke");
    }
    let r = t.run("smoke-mock").await;
    assert_eq!(r.status, Status::Completed);
    assert_eq!(
        fs::read(r.directory.join("artifacts/note.txt")).unwrap(),
        b"HEXA-SMOKE\n"
    );
    let u = val(&r.directory, "usage.json");
    assert_eq!(u["model_calls"], 3);
    assert_eq!(u["tool_calls"], 3);
    assert_eq!(val(&r.directory, "cleanup.json")["state"], "COMPLETED");
    save("smoke-mock", &r);
}
#[tokio::test]
#[ignore = "requires local Linux Docker and registered image, no pulls"]
async fn real_stopped_writer_retains_tmpfs_for_readonly_collection() {
    let t = Project::new();
    let r = t.run("smoke-docker-replay").await;
    assert_eq!(r.status, Status::Completed, "{}", r.reason);
    let barrier = val(&r.directory, "collection_barrier.json");
    assert_eq!(barrier["writer_state"]["Pid"], 0);
    assert_eq!(
        fs::read(r.directory.join("artifacts/count.txt")).unwrap(),
        b"11\n"
    );
    let rec = val(&r.directory, "cleanup.json");
    assert_eq!(rec["state"], "COMPLETED");
    assert!(
        rec["resources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["removed"] == true)
    );
    save("docker-smoke", &r);
}
