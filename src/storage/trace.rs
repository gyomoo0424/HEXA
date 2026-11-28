use crate::{
    core::{Observer, ReasonCode, RunResult, Status},
    storage,
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
pub struct Trace {
    pub id: String,
    pub dir: PathBuf,
    pub started: Instant,
    pub seq: u64,
    pub stage: Option<String>,
    pub turn: u64,
    events: std::fs::File,
    observer: Observer,
}
impl Trace {
    pub fn new(base: &Path, observer: Observer) -> Result<Self> {
        fs::create_dir_all(base)?;
        let id = format!("RUN-{}", uuid::Uuid::new_v4());
        let dir = base.join(&id);
        fs::create_dir(&dir)?;
        let events = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join("events.jsonl"))?;
        Ok(Self {
            id,
            dir,
            started: Instant::now(),
            seq: 0,
            stage: None,
            turn: 0,
            events,
            observer,
        })
    }
    pub fn elapsed(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    pub fn event(&mut self, kind: &str, detail: Value) -> Result<()> {
        self.seq += 1;
        let v = json!({"seq":self.seq,"time_unix_ms":now_ms(),"elapsed_ms":self.elapsed(),"run_id":self.id,"stage":self.stage,"turn":self.turn,"event":kind,"detail":detail});
        serde_json::to_writer(&mut self.events, &v)?;
        self.events.write_all(b"\n")?;
        self.events.flush()?;
        (self.observer)(v);
        Ok(())
    }
    pub fn stage_dir(&self) -> PathBuf {
        self.dir.join("stages").join(self.stage.as_deref().unwrap())
    }
    pub fn result(
        &mut self,
        status: Status,
        reason: String,
        artifacts: Vec<Value>,
    ) -> Result<RunResult> {
        self.result_with_code(status, reason, None, artifacts)
    }
    pub fn result_with_code(
        &mut self,
        status: Status,
        reason: String,
        reason_code: Option<ReasonCode>,
        artifacts: Vec<Value>,
    ) -> Result<RunResult> {
        let result = RunResult {
            reason_code,
            run_id: self.id.clone(),
            status,
            reason,
            elapsed_ms: self.elapsed(),
            directory: self.dir.clone(),
            artifacts,
        };
        let pending = self.dir.join("finalization.pending");
        storage::atomic(&pending, b"result and terminal event")?;
        storage::json(&self.dir.join("result.json"), &result)?;
        self.event(
            "run_ended",
            json!({"status":status,"reason":result.reason,"reason_code":result.reason_code}),
        )?;
        self.events.sync_all()?;
        fs::remove_file(pending)?;
        Ok(result)
    }
}
