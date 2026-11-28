//! Research project manifests, generation-only import and pointers to original runs.
use crate::{
    package::{Submission, Task, TaskInputs},
    registry::{self, Draft, Entry, Origin},
    storage::{self, Files},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const LIST: &str = "08_Provenance/generation-allowlist.json";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    schema_version: u32,
    path_base: String,
    default: String,
    scenarios: BTreeMap<String, Scenario>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub approved_generation_files: Vec<Entry>,
}
#[derive(Clone)]
pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub hash: String,
    pub scenarios: BTreeMap<String, Scenario>,
}
impl Project {
    pub fn open(root: &Path) -> Result<Self> {
        let root = registry::trusted_root(root)?;
        let data = storage::read_file(&storage::checked(&root, LIST)?, 4 * 1024 * 1024)?;
        let list: List = serde_json::from_slice(&data)?;
        ensure!(
            list.schema_version == 1 && list.default == "deny",
            "expected generation allowlist v1 with default deny"
        );
        storage::component(&list.path_base)?;
        ensure!(
            list.scenarios.len() <= storage::MAX_FILES,
            "too many scenarios"
        );
        for id in list.scenarios.keys() {
            storage::id(id)?;
        }
        Ok(Self {
            root,
            name: list.path_base,
            hash: storage::sha(&data),
            scenarios: list.scenarios,
        })
    }
    pub fn draft(
        &self,
        scenario: &str,
        id: &str,
        name: &str,
        extension: Option<String>,
    ) -> Result<Draft> {
        storage::id(id)?;
        let current = Self::open(&self.root)?;
        ensure!(
            current.hash == self.hash,
            "allowlist changed; reload project"
        );
        let entries = &current
            .scenarios
            .get(scenario)
            .context("scenario not in allowlist")?
            .approved_generation_files;
        ensure!(
            !entries.is_empty() && entries.len() < storage::MAX_FILES,
            "scenario has no approved inputs or exceeds file limit"
        );
        let mut user = None;
        let mut system = None;
        let mut files = Files::new();
        let mut sources = BTreeSet::new();
        let mut dests = BTreeSet::new();
        let mut cap = storage::PACKAGE_BYTES;
        for e in entries {
            storage::relative(&e.path)?;
            storage::relative(&e.destination)?;
            let parts: Vec<_> = e.path.split('/').collect();
            ensure!(
                matches!(parts.as_slice(), [_,id,"Source",_,..] | [id,"Source",_,..] if *id==scenario),
                "source must belong to the selected scenario's Source directory"
            );
            for n in e.path.split('/').chain(e.destination.split('/')) {
                let v = n.to_lowercase();
                ensure!(
                    ![
                        "evaluation",
                        "expert",
                        "rubric",
                        "evaluator",
                        "answer",
                        "answers",
                        "ground_truth",
                        "ground-truth",
                        "08_provenance",
                        "provenance",
                        "metadata.json",
                        "origin.json",
                        "task.toml"
                    ]
                    .contains(&v.as_str())
                        && !v.ends_with(".parquet")
                        && !v.starts_with("rubric_"),
                    "evaluation, metadata or provenance is not a generation input"
                );
            }
            let rel = &e.destination;
            let folded = rel.to_lowercase();
            ensure!(
                sources.insert(e.path.to_lowercase()) && dests.insert(folded.clone()),
                "duplicate source or destination"
            );
            match e.role.as_str() {
                "user_prompt" | "system_prompt" => {
                    ensure!(
                        !rel.contains('/') && folded != "references",
                        "prompt destination must be a single distinct file"
                    );
                    let slot = if e.role == "user_prompt" {
                        &mut user
                    } else {
                        &mut system
                    };
                    ensure!(slot.replace(rel.clone()).is_none(), "duplicate prompt role");
                }
                "reference" => ensure!(
                    rel.starts_with("references/"),
                    "reference destination must be under references/"
                ),
                _ => anyhow::bail!("unsupported generation role {}", e.role),
            }
            ensure!(
                e.sha256.len() == 64
                    && e.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                    && e.bytes <= cap as u64,
                "invalid declared size or SHA-256"
            );
            let data = storage::read_file(&storage::checked(&self.root, &e.path)?, cap)?;
            ensure!(
                data.len() as u64 == e.bytes && storage::sha(&data) == e.sha256,
                "source size/SHA-256 mismatch: {}",
                e.path
            );
            if e.role != "reference" {
                ensure!(!data.is_empty(), "empty declared prompt");
                std::str::from_utf8(&data)?;
            }
            cap -= data.len();
            files.insert(rel.clone(), data);
        }
        let origin = Origin {
            project: self.name.clone(),
            scenario: scenario.into(),
            allowlist_sha256: self.hash.clone(),
            files: entries.clone(),
        };
        Ok(Draft {
            task: Task {
                schema_version: 1,
                id: id.into(),
                version: "1.0.0".into(),
                display_name: Some(name.into()),
                description: None,
                inputs: TaskInputs {
                    specification: user.context("missing user_prompt")?,
                    system_prompt: system,
                    references: "references".into(),
                },
                output: Submission {
                    directory: "artifacts".into(),
                    requires_files: true,
                    required_extension: extension,
                },
                source: BTreeMap::from([
                    ("project".into(), self.name.clone()),
                    ("scenario".into(), scenario.into()),
                    ("allowlist_sha256".into(), self.hash.clone()),
                ]),
            },
            files,
            origin: Some(origin),
        })
    }
}
#[derive(Clone)]
pub struct Experiment {
    pub project: Project,
    pub scenario: String,
    pub class: String,
}
pub fn live_manifest(m: &Value) -> bool {
    matches!(
        m["provider"].as_str(),
        Some("openai" | "anthropic" | "gemini")
    ) && m["transport"] == "provider_https"
        && m["model_id"].as_str().is_some_and(|s| !s.trim().is_empty())
}

impl Project {
    pub fn identity(&self) -> String {
        self.root
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned()
    }
}

impl Experiment {
    fn directory(&self, protocol: &str, model: &str, rep: u64) -> Result<PathBuf> {
        ensure!(
            matches!(self.class.as_str(), "Pilot" | "Main"),
            "select Pilot or Main"
        );
        storage::id(&self.scenario)?;
        storage::id(protocol)?;
        storage::id(model)?;
        storage::checked(
            &self.project.root,
            &format!(
                "05_Experiments/{}/{}/{}/{}/{}",
                self.class, self.scenario, protocol, model, rep
            ),
        )
    }
    pub fn occupied(&self, protocol: &str, model: &str, rep: u64) -> Result<bool> {
        let p = self.directory(protocol, model, rep)?;
        Ok(p.try_exists()? && fs::read_dir(p)?.next().is_some())
    }
    /// Historical pointers lack transport fields. Confirm them against the immutable local run.
    pub fn indexed_repetitions(
        &self,
        engine: &Path,
        selection: &crate::package::Selection,
    ) -> Result<BTreeSet<u64>> {
        let leaf = self.directory(&selection.protocol, &selection.model, 0)?;
        let directory = leaf.parent().context("missing model directory")?;
        let mut used = BTreeSet::new();
        if !directory.try_exists()? {
            return Ok(used);
        }
        for rep in fs::read_dir(directory)? {
            let rep = rep?;
            if !storage::plain(&rep.path())?.is_dir() {
                continue;
            }
            let Some(number) = rep.file_name().to_str().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            for entry in fs::read_dir(rep.path())? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().and_then(|v| v.to_str()) != Some("json") {
                    continue;
                }
                let v: Value =
                    serde_json::from_slice(&storage::read_file(&path, storage::PACKAGE_BYTES)?)?;
                let Some(run) = v["run_id"].as_str() else {
                    continue;
                };
                if !run
                    .strip_prefix("RUN-")
                    .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
                    || path.file_stem().and_then(|s| s.to_str()) != Some(run)
                    || v["repetition"] != number
                    || v["environment"] != selection.environment
                    || v["protocol"] != selection.protocol
                    || v["model"] != selection.model
                    || v["scenario"] != self.scenario
                    || v["experiment_type"] != self.class
                {
                    continue;
                }
                let live = if v["schema_version"].as_u64().unwrap_or(1) >= 2 {
                    live_manifest(&v) && v["project_root"] == self.project.identity()
                } else {
                    let manifest = storage::checked(engine, &format!("runs/{run}/manifest.json"))?;
                    if !manifest.try_exists()? {
                        continue;
                    }
                    let m: Value = serde_json::from_slice(&storage::read_file(
                        &manifest,
                        storage::PACKAGE_BYTES,
                    )?)?;
                    live_manifest(&m)
                        && m["run_id"] == run
                        && m["selection"]["run"]["environment"] == selection.environment
                };
                if live {
                    used.insert(number);
                }
            }
        }
        Ok(used)
    }

    pub fn index(&self, dir: &Path) -> Result<PathBuf> {
        let read = |n: &str| -> Result<Value> {
            Ok(serde_json::from_slice(&storage::read_file(
                &storage::checked(dir, n)?,
                storage::PACKAGE_BYTES,
            )?)?)
        };
        let m = read("manifest.json")?;
        ensure!(
            live_manifest(&m),
            "only provider HTTPS runs can enter a research index"
        );
        let result = read("result.json")?;
        let run = m["run_id"].as_str().context("missing run id")?;
        ensure!(
            dir.file_name().and_then(|s| s.to_str()) == Some(run)
                && uuid::Uuid::parse_str(run.strip_prefix("RUN-").context("invalid run ID")?)
                    .is_ok()
                && result["run_id"] == run,
            "run identity mismatch"
        );
        let selection = &m["selection"];
        let ids = &selection["run"];
        let metadata = &selection["metadata"];
        ensure!(
            metadata["experiment_type"] == self.class,
            "run experiment type differs from index destination"
        );
        if let Some(root) = metadata.get("research_project_root") {
            ensure!(
                root == &self.project.identity() && metadata["research_scenario"] == self.scenario,
                "research project or scenario differs from index destination"
            );
        }
        let rep = metadata["repetition"]
            .as_u64()
            .context("missing repetition")?;
        let origin: Origin = serde_json::from_slice(&storage::read_file(
            &storage::checked(dir, "package_snapshot/task/origin.json")?,
            storage::PACKAGE_BYTES,
        )?)?;
        ensure!(
            origin.project == self.project.name
                && origin.scenario == self.scenario
                && origin.allowlist_sha256 == self.project.hash,
            "run does not belong to the selected research source"
        );
        let path = self.directory(
            ids["protocol"].as_str().context("protocol")?,
            ids["model"].as_str().context("model")?,
            rep,
        )?;
        fs::create_dir_all(&path)?;
        let out = path.join(format!("{run}.json"));
        let v = json!({"schema_version":2,"project_root":self.project.identity(),"provider":m["provider"],"transport":m["transport"],"model_id":m["model_id"],"experiment_type":self.class,"scenario":self.scenario,"run_id":run,"original_run":dir.canonicalize()?.display().to_string().trim_start_matches(r"\\?\"),"task":ids["task"],"protocol":ids["protocol"],"model":ids["model"],"environment":ids["environment"],"label":metadata["label"],"repetition":rep,"status":result["status"],"start_unix_ms":m["start_unix_ms"]});
        let mut tmp = tempfile::NamedTempFile::new_in(path)?;
        tmp.write_all(&serde_json::to_vec_pretty(&v)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&out)?;
        Ok(out)
    }
}
