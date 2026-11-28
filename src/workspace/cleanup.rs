use crate::{package::Backend, storage};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum State {
    NotStarted,
    Pending,
    Completed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Volume,
    Reader,
    Writer,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Reader => "reader",
            Self::Writer => "writer",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Resource {
    pub role: Role,
    // None means the create request may still be in flight at the daemon.
    pub confirmed_id: Option<String>,
    pub removed: bool,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub run_id: String,
    pub backend: Backend,
    pub owner: String,
    pub state: State,
    pub resources: Vec<Resource>,
    pub error: Option<String>,
}

pub const FILE: &str = "cleanup.json";

impl Receipt {
    pub fn new(run: &str, backend: Backend) -> Self {
        Self {
            run_id: run.into(),
            backend,
            owner: uuid::Uuid::new_v4().to_string(),
            state: State::NotStarted,
            resources: vec![],
            error: None,
        }
    }
    pub fn load(dir: &Path, expected: &str) -> Result<Self> {
        let r: Self = serde_json::from_slice(&storage::read_file(&dir.join(FILE), 65536)?)?;
        ensure!(
            r.run_id == expected && uuid::Uuid::parse_str(&r.owner).is_ok(),
            "invalid cleanup ownership receipt"
        );
        ensure!(
            r.resources.len() <= 3
                && r.resources
                    .iter()
                    .enumerate()
                    .all(|(i, x)| !r.resources[..i].iter().any(|y| x.role == y.role)),
            "invalid cleanup inventory"
        );
        ensure!(
            r.backend == Backend::Docker || r.resources.is_empty(),
            "unexpected external resource"
        );
        ensure!(
            r.state != State::Completed || r.resources.iter().all(|x| x.removed),
            "incomplete cleanup receipt"
        );
        Ok(r)
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        storage::json(&dir.join(FILE), self)
    }
    pub fn name(&self, role: Role) -> String {
        format!("hexa-{}-{}", self.owner, role.label())
    }
    pub fn begin_create(&mut self, role: Role, dir: &Path) -> Result<()> {
        ensure!(
            !self.resources.iter().any(|r| r.role == role),
            "duplicate resource creation"
        );
        self.state = State::Pending;
        self.resources.push(Resource {
            role,
            confirmed_id: None,
            removed: false,
        });
        self.save(dir)
    }
    pub fn confirmed(&mut self, role: Role, id: String, dir: &Path) -> Result<()> {
        self.resources
            .iter_mut()
            .find(|r| r.role == role)
            .context("no creation intent")?
            .confirmed_id = Some(id);
        self.save(dir)
    }
    pub fn verify(&self, role: Role, inspect: &Value) -> Result<String> {
        let (labels, id, name) = if role == Role::Volume {
            (&inspect["Labels"], &inspect["Name"], &inspect["Name"])
        } else {
            (
                &inspect["Config"]["Labels"],
                &inspect["Id"],
                &inspect["Name"],
            )
        };
        let id = id.as_str().context("missing resource ID")?;
        ensure!(
            name.as_str().unwrap_or("").trim_start_matches('/') == self.name(role)
                && labels["hexa.run"] == self.run_id
                && labels["hexa.owner"] == self.owner
                && labels["hexa.role"] == role.label(),
            "resource ownership mismatch for {}",
            role.label()
        );
        if role != Role::Volume {
            ensure!(
                id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
                "invalid Docker ID"
            );
        }
        if let Some(expected) = self
            .resources
            .iter()
            .find(|v| v.role == role)
            .and_then(|v| v.confirmed_id.as_deref())
        {
            ensure!(expected == id, "Docker resource ID changed");
        }
        Ok(id.to_owned())
    }
}
#[async_trait]
pub trait Inventory: Sync {
    async fn inspect(&self, role: Role, name: &str) -> Result<Option<Value>>;
    async fn remove(&self, role: Role, id: &str) -> Result<()>;
}
pub async fn reconcile(dir: &Path, run: &str, engine: &dyn Inventory) -> Result<()> {
    let mut rec = Receipt::load(dir, run)?;
    if rec.state == State::Completed {
        return Ok(());
    }
    rec.state = State::Pending;
    rec.save(dir)?;
    let action:Result<()>=async {
        for role in [Role::Writer,Role::Reader,Role::Volume] {
            let Some(index)=rec.resources.iter().position(|r|r.role==role) else {continue;};
            if rec.resources[index].removed {continue;}

            let name=rec.name(role);
            // Lookup by recorded ID as well as checking the expected name and labels.
            let selector=rec.resources[index].confirmed_id.clone().unwrap_or_else(||name.clone());
            match engine.inspect(role,&selector).await? {
                Some(info)=>{
                    let id=rec.verify(role,&info)?;
                    rec.confirmed(role,id.clone(),dir)?;
                    engine.remove(role,&id).await?;
                    ensure!(engine.inspect(role,&id).await?.is_none(),"resource still present after removal");
                }
                None=>ensure!(rec.resources[index].confirmed_id.is_some(),"create outcome unknown for {name}; absence cannot acknowledge an in-flight create"),
            }
            rec.resources[index].removed=true;rec.save(dir)?;
        }
        Ok(())
    }.await;
    rec.state = if action.is_ok() {
        State::Completed
    } else {
        State::Failed
    };
    rec.error = action.as_ref().err().map(|e| format!("{e:#}"));
    rec.save(dir)?;
    action
}
