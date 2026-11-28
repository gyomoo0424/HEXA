#[cfg(test)]
mod p02_tests;
mod types;
use crate::{
    adapters,
    package::{self, Backend, Config, Package, Provider},
    runtime::Runtime,
    storage::{
        self,
        trace::{Trace, now_ms},
    },
    workspace,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
pub use types::*;

fn binary_hash() -> Result<String> {
    let mut f = File::open(std::env::current_exe()?)?;
    let mut sha = Sha256::new();
    let mut b = [0u8; 65536];
    loop {
        let n = f.read(&mut b)?;
        if n == 0 {
            break;
        }
        sha.update(&b[..n]);
    }
    Ok(format!("{:x}", sha.finalize()))
}
pub fn lock(root: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(".engine.lock"))?;
    file.try_lock()
        .context("another run holds this engine's execution lock")?;
    Ok(file)
}
pub fn inspect(dir: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&storage::read_file(
        &dir.join("result.json"),
        storage::PACKAGE_BYTES,
    )?)?)
}
fn recover_event_tail(path: &Path) -> Result<Option<Value>> {
    if !path.exists() {
        return Ok(None);
    }
    let parent = path.parent().context("missing log parent")?;
    let mut valid = tempfile::NamedTempFile::new_in(parent)?;
    let mut reader = BufReader::new(File::open(path)?);
    let mut last = None;
    let mut changed = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        match serde_json::from_slice::<Value>(&line) {
            Ok(v) if v["seq"].is_u64() => {
                valid.write_all(&line)?;
                if !line.ends_with(b"\n") {
                    valid.write_all(b"\n")?;
                    changed = true;
                }
                last = Some(v);
            }
            _ => changed = true,
        }
    }
    drop(reader);
    if changed {
        let original = parent.join("events.before-recovery.jsonl");
        if !original.exists() {
            fs::copy(path, original)?;
        }
        valid.as_file_mut().sync_all()?;
        valid.persist(path)?;
    }
    Ok(last)
}
async fn check_cleanup(
    dir: &Path,
    run: &str,
    observer: &Observer,
    inventory: &dyn workspace::cleanup::Inventory,
) -> Result<()> {
    use workspace::cleanup::{FILE, Receipt, State};
    if dir.join(FILE).try_exists()? {
        let receipt = Receipt::load(dir, run)?;
        if receipt.state != State::Completed {
            observer(
                json!({"event":"previous_cleanup_pending","run_id":run,"detail":{"state":receipt.state}}),
            );
            workspace::cleanup::reconcile(dir, run, inventory).await?;
        }
        return Ok(());
    }
    let manifest = dir.join("manifest.json");
    if !manifest.try_exists()? {
        return Ok(());
    } // Manifest precedes external environment creation.
    let m: Value = serde_json::from_slice(&storage::read_file(&manifest, storage::PACKAGE_BYTES)?)?;
    if m["valid_package"] == false || m["backend"] == "mock" {
        return Ok(());
    }
    ensure!(m["backend"] == "docker", "unknown legacy workspace backend");
    ensure!(
        m["version"]
            .as_str()
            .is_some_and(|v| v == "0.2.0" || v == "0.1.0"),
        "missing required Docker ownership receipt"
    );
    // Old engines logged a successful preflight before attempting Docker create.
    let rows = BufReader::new(File::open(dir.join("events.jsonl"))?)
        .lines()
        .map(|s| Ok(serde_json::from_str::<Value>(&s?)?))
        .collect::<Result<Vec<_>>>()?;
    if rows
        .iter()
        .enumerate()
        .all(|(i, e)| e["seq"] == i + 1 && e["run_id"] == run)
        && rows.first().is_some_and(|v| v["event"] == "run_started")
        && rows.last().is_some_and(|v| {
            v["event"] == "run_ended" && v["detail"]["status"] == "ENVIRONMENT_ERROR"
        })
        && (m["version"] == "0.1.0" || rows.iter().any(|v| v["event"] == "cleanup_started"))
        && !rows.iter().any(|v| v["event"] == "preflight")
    {
        return Ok(());
    }
    workspace::legacy_absent(run).await
}
async fn recover(
    root: &Path,
    observer: &Observer,
    inventory: &dyn workspace::cleanup::Inventory,
) -> Result<()> {
    for group in ["runs", "test-runs"] {
        let base = storage::checked(root, group)?;
        if !base.exists() {
            continue;
        }
        for item in fs::read_dir(base)? {
            let item = item?;
            let dir = item.path();
            let n = item.file_name().to_string_lossy().into_owned();
            if n.strip_prefix("RUN-")
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                .is_none()
                || !storage::plain(&dir)?.is_dir()
            {
                continue;
            }
            if let Err(error) = check_cleanup(&dir, &n, observer, inventory).await {
                observer(
                    json!({"event":"previous_cleanup_blocked","run_id":n,"detail":{"reason":format!("{error:#}")}}),
                );
                anyhow::bail!("PREVIOUS_CLEANUP_BLOCKED {n}: {error:#}");
            }
            let log = dir.join("events.jsonl");
            let receipt = dir.join("result.json");
            let pending = dir.join("finalization.pending");
            if receipt.try_exists()? {
                let bytes = storage::read_file(&receipt, storage::PACKAGE_BYTES)?;
                if let Ok(r) = serde_json::from_slice::<RunResult>(&bytes)
                    && r.run_id == n
                {
                    if pending.try_exists()? {
                        let last = recover_event_tail(&log)?.unwrap_or(Value::Null);
                        if last["event"] != "run_ended" {
                            let seq = last["seq"].as_u64().unwrap_or(0) + 1;
                            let mut f = OpenOptions::new().create(true).append(true).open(&log)?;
                            writeln!(
                                f,
                                "{}",
                                json!({"seq":seq,"time_unix_ms":now_ms(),"run_id":n,
                                "elapsed_ms":r.elapsed_ms,"event":"run_ended","detail":{"status":r.status,"reason":r.reason,"reason_code":r.reason_code,"recovered":true}})
                            )?;
                            f.sync_all()?;
                        }
                        fs::remove_file(&pending)?;
                    }
                    continue;
                }
                let mut backup = dir.join("result.before-recovery.json");
                if backup.try_exists()? {
                    backup = dir.join(format!(
                        "result.before-recovery-{}.json",
                        uuid::Uuid::new_v4()
                    ));
                }
                fs::rename(&receipt, backup)?;
            }
            let last = recover_event_tail(&log)?;
            let seq = last.as_ref().and_then(|v| v["seq"].as_u64()).unwrap_or(0) + 1;
            let cleanup = "environment reconciled or no external creation";
            let ms = last
                .as_ref()
                .and_then(|v| v["elapsed_ms"].as_u64())
                .unwrap_or(0);
            let result = RunResult {
                run_id: n.clone(),
                status: Status::Interrupted,
                reason_code: None,
                reason: "previous process ended before committing result.json".into(),
                elapsed_ms: ms,
                directory: dir.clone(),
                artifacts: vec![],
            };
            let event = json!({"seq":seq,"time_unix_ms":now_ms(),"elapsed_ms":ms,"run_id":n,"event":"interrupted_run_recovered","detail":{"cleanup":cleanup}});
            let mut f = OpenOptions::new().create(true).append(true).open(&log)?;
            writeln!(f, "{event}")?;
            f.sync_all()?;
            storage::json(&receipt, &result)?;
            if pending.try_exists()? {
                fs::remove_file(pending)?;
            }
        }
    }
    Ok(())
}
pub async fn check_registered_environment(
    root: &Path,
    p: &Package,
    observer: &Observer,
) -> Result<Value> {
    check_with_key(root, p, observer, None).await
}
pub async fn check_with_key(
    root: &Path,
    p: &Package,
    observer: &Observer,
    key: Option<&str>,
) -> Result<Value> {
    let _lock = lock(root)?;
    recover(root, observer, &workspace::LocalEngine).await?;
    preflight_key(p, key).await
}
pub async fn preflight(p: &Package) -> Result<Value> {
    preflight_key(p, None).await
}
async fn preflight_key(p: &Package, key: Option<&str>) -> Result<Value> {
    let fit = crate::context::preflight_size(p)?;

    Meter::default().check(&p.env.limits, &p.model, true)?;
    let env = workspace::preflight(&p.env).await?;
    if p.model.provider != Provider::Mock {
        adapters::selected_credential(&p.model, key)?;
    }
    Ok(
        json!({"ready":true,"input_fit":fit,"task":p.task.id,"protocol":p.protocol.id,"model":p.model.model_id,"provider":p.model.provider,"environment":env,"versions":{"task":p.task.version,"protocol":p.protocol.version,"environment":p.env.version,"model":p.model.version},"container_probe":if p.env.backend==Backend::Docker{"required again inside the run before the first model call"}else{"mock backend"}}),
    )
}
fn group(root: &Path, cfg: &Config) -> &'static str {
    let read = || -> Result<Provider> {
        storage::id(&cfg.run.model)?;
        let n = format!("models/{}.toml", cfg.run.model);
        let b = storage::read_file(&storage::checked(root, &n)?, 1024 * 1024)?;
        let m: package::Model = toml::from_str(std::str::from_utf8(&b)?)?;
        Ok(m.provider)
    };
    if matches!(read(), Ok(Provider::Mock)) {
        "test-runs"
    } else {
        "runs"
    }
}
pub async fn run(
    root: &Path,
    config: Result<Config>,
    cancel: CancellationToken,
    observer: Observer,
) -> Result<RunResult> {
    run_inner(
        root,
        config,
        cancel,
        observer,
        #[cfg(test)]
        None,
    )
    .await
}

pub async fn run_with_key(
    root: &Path,
    config: Result<Config>,
    cancel: CancellationToken,
    observer: Observer,
    key: Option<&str>,
) -> Result<RunResult> {
    run_with_inventory_key(
        root,
        config,
        cancel,
        observer,
        &workspace::LocalEngine,
        key,
        #[cfg(test)]
        None,
    )
    .await
}
async fn run_inner(
    root: &Path,
    config: Result<Config>,
    cancel: CancellationToken,
    observer: Observer,
    #[cfg(test)] fixture: Option<&adapters::Loopback>,
) -> Result<RunResult> {
    run_with_inventory(
        root,
        config,
        cancel,
        observer,
        &workspace::LocalEngine,
        #[cfg(test)]
        fixture,
    )
    .await
}
async fn run_with_inventory(
    root: &Path,
    config: Result<Config>,
    cancel: CancellationToken,
    observer: Observer,
    inventory: &dyn workspace::cleanup::Inventory,
    #[cfg(test)] fixture: Option<&adapters::Loopback>,
) -> Result<RunResult> {
    run_with_inventory_key(
        root,
        config,
        cancel,
        observer,
        inventory,
        None,
        #[cfg(test)]
        fixture,
    )
    .await
}
async fn run_with_inventory_key(
    root: &Path,
    config: Result<Config>,
    cancel: CancellationToken,
    observer: Observer,
    inventory: &dyn workspace::cleanup::Inventory,
    key: Option<&str>,
    #[cfg(test)] fixture: Option<&adapters::Loopback>,
) -> Result<RunResult> {
    let root = root.canonicalize()?;
    let _lock = lock(&root)?;
    recover(&root, &observer, inventory).await?;
    let started = std::time::Instant::now();
    let p = config.map(|cfg| {
        let loaded = package::load(&root, cfg.clone());
        let group = match &loaded {
            Ok(p) if p.model.provider == Provider::Mock => "test-runs",
            Ok(_) => "runs",
            Err(_) => group(&root, &cfg),
        };
        (group, loaded)
    });
    let (base, loaded) = match p {
        Ok(pair) => pair,
        Err(e) => ("runs", Err(e)),
    };
    #[cfg(test)]
    let base = if fixture.is_some() { "test-runs" } else { base };
    let mut trace = Trace::new(&storage::checked(&root, base)?, observer)?;
    trace.started = started;
    trace.event("run_started", json!({}))?;
    let p = match loaded {
        Ok(p) => p,
        Err(e) => {
            storage::json(
                &trace.dir.join("manifest.json"),
                &json!({"run_id":trace.id,"version":env!("CARGO_PKG_VERSION"),"valid_package":false}),
            )?;
            let mut receipt = workspace::cleanup::Receipt::new(&trace.id, Backend::Mock);
            receipt.state = workspace::cleanup::State::Completed;
            receipt.save(&trace.dir)?;
            return trace.result(Status::InvalidPackage, format!("{e:#}"), vec![]);
        }
    };
    let requested_backend = p.env.backend;
    let transport = if p.model.provider == Provider::Mock {
        "replay"
    } else {
        "provider_https"
    };
    #[cfg(test)]
    let (p, transport) = if let Some(f) = fixture {
        let mut p = p;
        if !f.use_registered_workspace {
            p.env.backend = Backend::Mock;
        }
        (p, "loopback_http_mock")
    } else {
        (p, transport)
    };
    let mut p = p;
    if transport == "loopback_http_mock" {
        p.config
            .metadata
            .insert("experiment_type".into(), json!("Development"));
        p.snapshot.insert(
            "run.toml".into(),
            toml::to_string_pretty(&p.config)?.into_bytes(),
        );
    }
    workspace::cleanup::Receipt::new(&trace.id, p.env.backend).save(&trace.dir)?;
    let mut meter = Meter::default();
    let hash_list = storage::publish(&trace.dir.join("package_snapshot"), &p.snapshot)?;
    storage::json(
        &trace.dir.join("manifest.json"),
        &json!({"run_id":trace.id,"start_unix_ms":now_ms(),"version":env!("CARGO_PKG_VERSION"),"executable_sha256":binary_hash()?,"selection":p.config,"provider":p.model.provider,"model_id":p.model.model_id,"inference":{"max_output_tokens":p.model.max_output_tokens,"temperature":p.model.temperature,"reasoning_effort":p.model.reasoning_effort},"transport":transport,"system_context":{"file":p.task.inputs.system_prompt,"source_sha256":p.system_prompt.as_deref().map(|s|storage::sha(s.as_bytes())),"policy":p.protocol.context.system_prompt.unwrap_or_default(),"placeholder":"literal; user prompt is delivered separately"},"requested_backend":requested_backend,"backend":p.env.backend,"environment":p.env.id,"versions":{"task":p.task.version,"protocol":p.protocol.version,"environment":p.env.version,"model":p.model.version},"limits":p.env.limits,"snapshot":hash_list,"snapshot_manifest_sha256":storage::sha(&serde_json::to_vec(&hash_list)?)}),
    )?;
    let mut ws = match workspace::prepare(&p, &trace.dir, &trace.id) {
        Ok(ws) => ws,
        Err(e) => return trace.result(Status::EnvironmentError, e.to_string(), vec![]),
    };
    let deadline =
        tokio::time::Instant::from_std(trace.started) + Duration::from_secs(p.env.limits.seconds);
    let work = async {
        meter.check(&p.env.limits, &p.model, true)?;
        #[cfg(test)]
        let fixture_mode = fixture.is_some();
        #[cfg(not(test))]
        let fixture_mode = false;
        let report = if fixture_mode {
            let local = workspace::preflight(&p.env)
                .await
                .at(Status::EnvironmentError)?;
            json!({"ready":true,"environment":local,"transport":transport})
        } else {
            preflight_key(&p, key).await.at(Status::EnvironmentError)?
        };
        trace
            .event("preflight", report)
            .at(Status::EnvironmentError)?;
        let meta = workspace::initialize(ws.as_mut(), &p)
            .await
            .at(Status::EnvironmentError)?;
        storage::json(&trace.dir.join("environment.json"), &meta).at(Status::EnvironmentError)?;
        #[cfg(test)]
        let client = match fixture {
            Some(f) => f.client(&p.model, key),
            None => adapters::client_with_key(&p, key),
        };
        #[cfg(not(test))]
        let client = adapters::client_with_key(&p, key);
        let client = client.at(Status::ApiError)?;
        let mut engine = Runtime::new(&p, &mut trace, ws.as_ref(), client, &mut meter);
        engine.cancel = cancel.clone();
        engine.execute().await?;
        Ok((engine.reason, engine.artifacts))
    };
    let outcome: Outcome<(String, Vec<Value>)> = tokio::select! {
        biased;
        _=cancel.cancelled()=>Err(Fault::new(Status::Cancelled,"operator requested cancellation")),
        _=tokio::time::sleep_until(deadline)=>Err(Fault::new(Status::Timeout,"run time limit exceeded")),
        v=work=>v,
    };
    let partial_record: Result<()> = async {
        if let Err(fault) = &outcome {
            if fault.status == Status::Cancelled {
                trace.event(
                    "cancellation_observed",
                    json!({"phase":"before_partial_collection_and_cleanup"}),
                )?;
            }
            if trace.stage.is_some() {
                storage::json(
                    &trace.stage_dir().join("stage_result.json"),
                    &json!({"status":fault.status,"reason":fault.reason,"reason_code":fault.reason_code,"turns":trace.turn}),
                )?;
            }
            let prefix = package::dir_name(&p.task.output.directory)?.to_owned();
            let partial = tokio::time::timeout(
                Duration::from_secs(p.env.limits.tool_seconds),
                async {
                    let barrier=ws.seal().await?;
                    storage::json(&trace.dir.join("collection_barrier.json"),&barrier)?;
                    ws.collect_artifacts(&[prefix],p.env.limits.artifact_bytes).await
                },
            )
            .await;
            match partial {
                Ok(Ok(files)) => {
                    let m = storage::publish(&trace.dir.join("partial_artifacts"), &files)?;
                    storage::json(&trace.dir.join("partial_manifest.json"), &m)?;
                }
                _ => {
                    trace.event(
                        "partial_collection_unavailable",
                        json!({"budget_bytes":p.env.limits.artifact_bytes}),
                    )?;
                }
            }
        }
        Ok(())
    }
    .await;
    let cleanup_record = trace.event(
        "cleanup_started",
        json!({"submission_accepted":outcome.is_ok()}),
    );
    let cleaned = if outcome.is_err() {
        ws.cancel().await
    } else {
        ws.cleanup().await
    };

    cleanup_record?;
    trace.event(
        "cleanup_state",
        serde_json::to_value(workspace::cleanup::Receipt::load(&trace.dir, &trace.id)?)?,
    )?;
    if outcome.is_ok() && cancel.is_cancelled() {
        trace.event(
            "cancellation_after_submission",
            json!({"decision":"keep_committed_submission"}),
        )?;
    }
    if let Err(e) = &cleaned {
        trace.event("cleanup_error", json!({"reason":e.to_string()}))?;
    }
    if let Err(e) = partial_record {
        trace.event("partial_storage_error", json!({"reason":e.to_string()}))?;
    }
    let (status, reason, reason_code, files) = match (outcome, cleaned) {
        (Ok((reason, files)), Ok(())) => (Status::Completed, reason, None, files),
        (Ok((_, files)), Err(error)) => (
            Status::EnvironmentError,
            error.to_string(),
            Some(ReasonCode::CleanupFailed),
            files,
        ),
        (Err(fault), _) => (fault.status, fault.reason, fault.reason_code, vec![]),
    };
    let mut usage = meter.snapshot(&p.model);
    usage["termination_reason_code"] = json!(reason_code);
    storage::json(&trace.dir.join("usage.json"), &usage)?;
    if !trace.dir.join("artifact_manifest.json").exists() {
        storage::json(&trace.dir.join("artifact_manifest.json"), &json!([]))?;
    }
    trace.result_with_code(status, reason, reason_code, files)
}
pub fn root_from(start: &Path) -> Result<PathBuf> {
    let r = start
        .canonicalize()
        .with_context(|| format!("project root {}", start.display()))?;
    ensure!(
        r.join("tasks").is_dir() && r.join("protocols").is_dir(),
        "root must contain tasks/ and protocols/"
    );
    Ok(r)
}
