use super::*;

async fn faults(provider: &str) {
    let server = MockServer::start().await;
    let ep = endpoint(&server);
    let (tmp, cfg) = fixture(provider, "single");
    let mut report = vec![];
    let valid = native(provider, 0, "no function here", &[]);
    let stop_key = match provider {
        "openai" => "status",
        "anthropic" => "stop_reason",
        _ => "finishReason",
    };
    let mut truncated = valid.clone();
    if provider == "gemini" {
        truncated["candidates"][0][stop_key] = json!("MAX_TOKENS");
    } else {
        truncated[stop_key] = json!(if provider == "openai" {
            "incomplete"
        } else {
            "max_tokens"
        });
    }
    let mut no_usage = valid.clone();
    no_usage
        .as_object_mut()
        .unwrap()
        .remove(if provider == "gemini" {
            "usageMetadata"
        } else {
            "usage"
        });
    let mut malformed = valid;
    malformed.as_object_mut().unwrap().remove(match provider {
        "openai" => "output",
        "anthropic" => "content",
        _ => "candidates",
    });
    let mut cases = vec![
        (
            "bad_json".into(),
            200,
            b"{broken".to_vec(),
            Status::ApiError,
            None,
        ),
        (
            "missing_native_content".into(),
            200,
            serde_json::to_vec(&malformed).unwrap(),
            Status::ApiError,
            Some(18),
        ),
        (
            "missing_usage".into(),
            200,
            serde_json::to_vec(&no_usage).unwrap(),
            Status::BudgetExceeded,
            None,
        ),
        (
            "truncated".into(),
            200,
            serde_json::to_vec(&truncated).unwrap(),
            Status::InvalidOutput,
            Some(18),
        ),
        (
            "context".into(),
            400,
            b"context_length_exceeded".to_vec(),
            Status::ContextLimit,
            None,
        ),
    ];
    for code in [400, 401, 403, 404, 429, 500, 503] {
        let mut bytes = vec![0xff, 0x00];
        bytes.extend(ep.key.as_bytes());
        cases.push((format!("http-{code}"), code, bytes, Status::ApiError, None));
    }
    for (name, status, bytes, expected, input) in cases {
        server.reset().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status).set_body_bytes(bytes))
            .mount(&server)
            .await;
        let r = run_inner(
            tmp.path(),
            Ok(cfg.clone()),
            CancellationToken::new(),
            Arc::new(|_| {}),
            Some(&ep),
        )
        .await
        .unwrap();
        assert_eq!(r.status, expected, "{name}: {}", r.reason);
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        let usage = value(&r.directory.join("usage.json"));
        assert_eq!(usage["input_tokens"], json!(input));
        let saved = fs::read(r.directory.join("stages/deliver/responses/turn-0001.body")).unwrap();
        let log = fs::read_to_string(r.directory.join("events.jsonl")).unwrap();
        assert!(!saved.windows(ep.key.len()).any(|s| s == ep.key.as_bytes()));
        if name.starts_with("http-") {
            assert!(log.contains("credential_redacted"));
            assert_eq!(saved, b"\xff\x00[REDACTED]");
        }
        let row = json!({"case":name,"run_id":r.run_id,"http":status,"status":r.status,"reason":r.reason,"usage":usage,"attempts":requests.len(),"body_sha256":storage::sha(&saved)});
        if let Some(dir) = evidence(&format!("http-mock/{provider}/faults/{name}")) {
            copy_tree(&r.directory, &dir.join("run"));
            storage::json(&dir.join("case.json"), &row).unwrap();
        }
        report.push(row);
    }
    if let Some(dir) = evidence(&format!("http-mock/{provider}/faults")) {
        storage::json(&dir.join("index.json"), &report).unwrap();
    }
}
#[tokio::test]
async fn openai_faults() {
    faults("openai").await;
}
#[tokio::test]
async fn anthropic_faults() {
    faults("anthropic").await;
}
#[tokio::test]
async fn gemini_faults() {
    faults("gemini").await;
}

#[tokio::test]
async fn cancel_and_deadline_while_waiting_for_http() {
    let (tmp, cfg) = fixture("openai", "single");
    let env = tmp.path().join("environments/docker.toml");
    let settings = fs::read_to_string(&env).unwrap();
    let server = MockServer::start().await;
    let received = Arc::new(tokio::sync::Notify::new());
    let from_server = received.clone();
    Mock::given(method("POST"))
        .respond_with(move |_: &Request| {
            from_server.notify_one();
            ResponseTemplate::new(200).set_delay(Duration::from_secs(10))
        })
        .mount(&server)
        .await;
    let ep = endpoint(&server);
    for expected in [Status::Cancelled, Status::Timeout] {
        if expected == Status::Timeout {
            fs::write(
                &env,
                settings
                    .replace("seconds = 90", "seconds = 2")
                    .replace("tool_seconds = 10", "tool_seconds = 1"),
            )
            .unwrap();
        }
        let stop = CancellationToken::new();
        let stop2 = stop.clone();
        let task = async {
            if expected == Status::Cancelled {
                tokio::time::timeout(Duration::from_secs(15), received.notified())
                    .await
                    .expect("local fixture did not receive the request");
                stop2.cancel();
            }
        };
        let (r, ()) = tokio::join!(
            run_inner(
                tmp.path(),
                Ok(cfg.clone()),
                stop,
                Arc::new(|_| {}),
                Some(&ep)
            ),
            task
        );
        let r = r.unwrap();
        assert_eq!(r.status, expected, "{}", r.reason);
        let meter = value(&r.directory.join("usage.json"));
        assert_eq!(meter["model_calls"], 1);
        assert!(meter["cost_usd"].is_null());
        assert!(lock(tmp.path()).is_ok());
        if let Some(dir) = evidence(&format!("http-mock/openai/interruptions/{expected:?}")) {
            copy_tree(&r.directory, &dir);
        }
    }
}
#[tokio::test]
async fn local_peer_disconnect_preserves_unknown_cost() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ep = adapters::Loopback {
        use_registered_workspace: false,
        address: listener.local_addr().unwrap(),
        key: "fixture-disconnect".into(),
    };
    let (tmp, cfg) = fixture("openai", "single");
    let peer = async {
        let (socket, _) = listener.accept().await.unwrap();
        drop(socket);
        drop(listener);
    };
    let (r, ()) = tokio::join!(
        run_inner(
            tmp.path(),
            Ok(cfg),
            CancellationToken::new(),
            Arc::new(|_| {}),
            Some(&ep)
        ),
        peer
    );
    let r = r.unwrap();
    assert_eq!(r.status, Status::ApiError);
    let u = value(&r.directory.join("usage.json"));
    assert_eq!(u["model_calls"], 1);
    assert!(u["cost_usd"].is_null());
    if let Some(dir) = evidence("http-mock/openai/interruptions/disconnect") {
        copy_tree(&r.directory, &dir);
    }
}
