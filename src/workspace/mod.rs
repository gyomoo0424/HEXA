pub mod cleanup;
mod docker;
use crate::{
    package::{Backend, Environment, Package, dir_name},
    storage::{self, Files},
};
use anyhow::{Result, bail, ensure};
use async_trait::async_trait;
pub(crate) use docker::{LocalEngine, legacy_absent};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[async_trait]
pub trait Workspace: Send + Sync {
    async fn create(&mut self) -> Result<Value>;
    async fn stage_inputs(&self, output: &str) -> Result<()>;
    async fn list(&self, path: &str) -> Result<Vec<String>>;
    async fn read(&self, path: &str, cap: usize) -> Result<Vec<u8>>;
    async fn write(&self, path: &str, data: &[u8]) -> Result<()>;
    async fn execute(&self, command: &str, cap: usize) -> Result<Value>;
    async fn seal(&self) -> Result<Value>;
    async fn cancel(&mut self) -> Result<()>;
    async fn cleanup(&mut self) -> Result<()>;
    async fn collect_artifacts(&self, paths: &[String], cap: usize) -> Result<Files> {
        let mut files = Files::new();
        let mut remaining = cap;
        for p in paths {
            storage::relative(p)?;
            for n in self.list(p).await? {
                ensure!(
                    n == *p || n.starts_with(&format!("{p}/")),
                    "collection escaped submitted path"
                );
                if files.contains_key(&n) {
                    continue;
                }
                ensure!(files.len() < storage::MAX_FILES, "file count exceeds limit");
                let b = self.read(&n, remaining).await?;
                ensure!(b.len() <= remaining, "artifact size exceeded");
                remaining -= b.len();
                files.insert(n, b);
            }
        }
        Ok(files)
    }
}
pub fn writable(p: &str) -> Result<()> {
    storage::relative(p)?;
    let head = p.split('/').next().unwrap();
    ensure!(!head.eq_ignore_ascii_case("inputs"), "inputs are read-only");
    Ok(())
}
pub async fn preflight(e: &Environment) -> Result<Value> {
    match e.backend {
        Backend::Mock => Ok(json!({"backend":"mock","code_exec":false})),
        Backend::Docker => docker::inspect_image(e.docker.as_ref().unwrap()).await,
    }
}
pub fn prepare(p: &Package, run: &Path, id: &str) -> Result<Box<dyn Workspace>> {
    let receipt = if run.join(cleanup::FILE).try_exists()? {
        let r = cleanup::Receipt::load(run, id)?;
        ensure!(
            r.state == cleanup::State::NotStarted
                && r.resources.is_empty()
                && r.backend == p.env.backend,
            "workspace already initialized"
        );
        r
    } else {
        let r = cleanup::Receipt::new(id, p.env.backend);
        r.save(run)?;
        r
    };
    let work = run.join("workspace");
    fs::create_dir(&work)?;
    storage::publish(&work.join("inputs"), &p.inputs)?;
    fs::create_dir_all(work.join("inputs/references"))?;
    match p.env.backend {
        Backend::Mock => Ok(Box::new(MockWorkspace {
            root: work,
            run_id: id.to_owned(),
            sealed: std::sync::Mutex::new(false),
            max: p.env.limits.artifact_bytes,
        })),
        Backend::Docker => Ok(Box::new(docker::DockerWorkspace::new(
            receipt,
            run.to_owned(),
            work.join("inputs"),
            p.env.docker.clone().unwrap(),
        ))),
    }
}
pub async fn initialize(ws: &mut dyn Workspace, p: &Package) -> Result<Value> {
    let meta = ws.create().await?;
    ws.stage_inputs(dir_name(&p.task.output.directory)?).await?;
    Ok(meta)
}
pub struct MockWorkspace {
    root: PathBuf,
    run_id: String,
    sealed: std::sync::Mutex<bool>,
    max: usize,
}
#[async_trait]
impl Workspace for MockWorkspace {
    async fn create(&mut self) -> Result<Value> {
        Ok(json!({"backend":"mock","code_exec":false,"filesystem":"private run directory"}))
    }
    async fn stage_inputs(&self, output: &str) -> Result<()> {
        let sealed = self
            .sealed
            .lock()
            .map_err(|_| anyhow::anyhow!("workspace lock poisoned"))?;
        ensure!(!*sealed, "workspace sealed");
        fs::create_dir_all(storage::checked(&self.root, output)?)?;
        Ok(())
    }
    async fn list(&self, path: &str) -> Result<Vec<String>> {
        storage::list(&self.root, path)
    }
    async fn read(&self, p: &str, cap: usize) -> Result<Vec<u8>> {
        storage::read_file(&storage::checked(&self.root, p)?, cap)
    }
    async fn write(&self, p: &str, data: &[u8]) -> Result<()> {
        let sealed = self
            .sealed
            .lock()
            .map_err(|_| anyhow::anyhow!("workspace lock poisoned"))?;
        ensure!(!*sealed, "workspace sealed");
        writable(p)?;
        let dest = storage::checked(&self.root, p)?;
        let mut bytes = data.len();
        for n in storage::list(&self.root, "")? {
            if n != p && !n.starts_with("inputs/") {
                bytes = bytes.saturating_add(fs::metadata(self.root.join(n))?.len() as usize);
            }
        }
        ensure!(bytes <= self.max, "mock workspace capacity exceeded");
        storage::atomic(&dest, data)
    }
    async fn execute(&self, _: &str, _: usize) -> Result<Value> {
        bail!("code_exec requires a verified Docker workspace")
    }
    async fn seal(&self) -> Result<Value> {
        *self
            .sealed
            .lock()
            .map_err(|_| anyhow::anyhow!("workspace lock poisoned"))? = true;
        Ok(json!({"method":"single_writer_mock","code_exec":false}))
    }
    async fn cancel(&mut self) -> Result<()> {
        self.cleanup().await
    }
    async fn cleanup(&mut self) -> Result<()> {
        self.seal().await?;
        cleanup::reconcile(self.root.parent().unwrap(), &self.run_id, &LocalEngine).await
    }
}
