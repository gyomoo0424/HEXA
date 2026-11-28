use crate::{
    context, protocol,
    storage::{self, Files},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub type Bindings = BTreeMap<String, String>;
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema_version: u32,
    pub run: Selection,
    #[serde(default)]
    pub metadata: BTreeMap<String, Value>,
    #[serde(skip)]
    original: Option<Vec<u8>>,
    #[serde(skip)]
    pub(crate) desktop_selection: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub task: String,
    pub protocol: String,
    pub environment: String,
    pub model: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub inputs: TaskInputs,
    pub output: Submission,
    #[serde(default)]
    pub source: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskInputs {
    pub specification: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    pub references: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub directory: String,
    pub requires_files: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_extension: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Protocol {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub execution: Execution,
    pub context: ContextPolicy,
    #[serde(default)]
    pub stages: Vec<Stage>,
    pub planning: Option<Planning>,
    #[serde(default)]
    pub shared: BTreeMap<String, Value>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub mode: Mode,
    pub workspace_scope: String,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Static,
    PlanThenExecute,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContextPolicy {
    pub auto_summarization: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<SystemPolicy>,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SystemPolicy {
    pub planning: bool,
    pub execution: bool,
}
impl Default for SystemPolicy {
    fn default() -> Self {
        Self {
            planning: true,
            execution: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Planning {
    pub prompt: String,
    #[serde(default)]
    pub inputs: Bindings,
    #[serde(default)]
    pub max_regenerations: usize,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Session {
    Fresh,
    Persistent,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Completion {
    Response,
    Explicit,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    pub id: String,
    pub prompt: String,
    pub session: Session,
    pub completion: Completion,
    #[serde(default)]
    pub terminal: bool,
    #[serde(default)]
    pub inputs: Bindings,
    #[serde(default)]
    pub outputs: BTreeMap<String, DataType>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub output_schemas: BTreeMap<String, Value>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    Text,
    Json,
    File,
    Files,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub backend: Backend,
    pub workspace: WorkspacePolicy,
    pub tools: Tools,
    pub limits: Limits,
    pub docker: Option<Docker>,
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Mock,
    Docker,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePolicy {
    pub network: bool,
    pub references_readonly: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Tools {
    pub enabled: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Docker {
    pub image: String,
    pub cpus: u16,
    pub memory_mb: u32,
    pub pids: u32,
    pub disk_mb: u32,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub seconds: u64,
    pub max_stages: usize,
    pub model_calls: u64,
    pub tool_calls: u64,
    pub tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub tool_seconds: u64,
    pub tool_bytes: usize,
    pub artifact_bytes: usize,
    pub context_bytes: usize,
    pub plan_bytes: usize,
    pub output_bytes: usize,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub provider: Provider,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_request_bytes: Option<usize>,
    pub api_key_env: Option<String>,
    pub max_output_tokens: u32,
    pub temperature: Option<f64>,
    pub reasoning_effort: Option<String>,
    pub pricing: Option<Pricing>,
    pub script: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Mock,
    Openai,
    Anthropic,
    Gemini,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pricing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_date: Option<String>,
    pub input_usd_per_million: f64,
    pub output_usd_per_million: f64,
    pub source: String,
}
#[derive(Clone)]
pub struct Package {
    pub config: Config,
    pub task: Task,
    pub protocol: Protocol,
    pub env: Environment,
    pub model: Model,
    pub snapshot: Files,
    pub inputs: Files,
    pub templates: BTreeMap<String, String>,
    pub script: Vec<Value>,
    pub system_prompt: Option<String>,
}

impl Package {
    pub fn selection_hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for (path, bytes) in &self.snapshot {
            if matches!(path.as_str(), "run.toml" | "run.original.toml") {
                continue;
            }
            hash.update((path.len() as u64).to_le_bytes());
            hash.update(path.as_bytes());
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        format!("{:x}", hash.finalize())
    }
}
fn parse<T: DeserializeOwned>(bytes: &[u8], name: &str) -> Result<T> {
    toml::from_str(std::str::from_utf8(bytes)?.trim_start_matches('\u{feff}'))
        .with_context(|| format!("parse {name}"))
}
pub fn config(path: &Path) -> Result<Config> {
    let raw = storage::read_file(path, 1024 * 1024)?;
    let mut cfg: Config = parse(&raw, "run configuration")?;
    cfg.original = Some(raw);
    Ok(cfg)
}
struct Snapshot {
    files: Files,
    remaining: usize,
}
impl Snapshot {
    fn insert(&mut self, root: &Path, src: &str, dst: &str) -> Result<Vec<u8>> {
        let data = storage::read_file(&storage::checked(root, src)?, self.remaining)?;
        ensure!(
            self.files.len() < storage::MAX_FILES,
            "package file limit exceeded"
        );
        self.remaining -= data.len();
        self.files.insert(dst.to_owned(), data.clone());
        Ok(data)
    }
}
pub fn load(root: &Path, mut cfg: Config) -> Result<Package> {
    ensure!(
        cfg.schema_version == 1,
        "run configuration schema_version must be 1"
    );
    let s = &cfg.run;
    for v in [&s.task, &s.protocol, &s.environment, &s.model] {
        storage::id(v)?;
    }
    let task_root = storage::checked(root, &format!("tasks/{}", s.task))?;
    let prot_root = storage::checked(root, &format!("protocols/{}", s.protocol))?;
    let mut snap = Snapshot {
        files: Files::new(),
        remaining: storage::PACKAGE_BYTES,
    };
    let task: Task = parse(
        &snap.insert(&task_root, "task.toml", "task/task.toml")?,
        "task.toml",
    )?;
    let protocol: Protocol = parse(
        &snap.insert(&prot_root, "protocol.toml", "protocol/protocol.toml")?,
        "protocol.toml",
    )?;
    let env: Environment = parse(
        &snap.insert(
            root,
            &format!("environments/{}.toml", s.environment),
            "environment.toml",
        )?,
        "environment.toml",
    )?;
    let model: Model = parse(
        &snap.insert(root, &format!("models/{}.toml", s.model), "model.toml")?,
        "model.toml",
    )?;
    for (schema, key, ver, expected) in [
        (task.schema_version, &task.id, &task.version, &s.task),
        (
            protocol.schema_version,
            &protocol.id,
            &protocol.version,
            &s.protocol,
        ),
        (env.schema_version, &env.id, &env.version, &s.environment),
        (model.schema_version, &model.id, &model.version, &s.model),
    ] {
        ensure!(
            schema == 1 && key == expected && !ver.trim().is_empty(),
            "package {expected}: expected matching id, a version and schema_version = 1"
        );
    }
    validate_settings(&model, &env)?;
    ensure!(
        protocol.execution.workspace_scope == "run" && !protocol.context.auto_summarization,
        "workspace_scope must be run and auto_summarization false"
    );
    let out = dir_name(&task.output.directory)?;
    ensure!(
        !out.eq_ignore_ascii_case("inputs") && !out.to_ascii_lowercase().starts_with("inputs/"),
        "output overlaps inputs"
    );
    let refs = dir_name(&task.inputs.references)?;
    ensure!(
        storage::plain(&storage::checked(&task_root, refs)?)?.is_dir(),
        "reference directory required"
    );
    let mut inputs = Files::new();
    let spec = &task.inputs.specification;
    let spec_data = snap.insert(&task_root, spec, &format!("task/{spec}"))?;
    std::str::from_utf8(&spec_data).context("specification must be UTF-8")?;
    inputs.insert("specification.md".into(), spec_data);
    for name in storage::list(&task_root, refs)? {
        let data = snap.insert(&task_root, &name, &format!("task/{name}"))?;
        inputs.insert(format!("references/{}", &name[refs.len() + 1..]), data);
    }
    validate_task(&task)?;
    let system_prompt = task
        .inputs
        .system_prompt
        .as_deref()
        .map(|name| -> Result<String> {
            let bytes = snap.insert(&task_root, name, &format!("task/{name}"))?;
            String::from_utf8(bytes).context("system prompt must be UTF-8")
        })
        .transpose()?;
    if let Some(bytes) = crate::registry::verified_origin(&task_root, &task, &snap.files)? {
        snap.files.insert("task/origin.json".into(), bytes);
    }
    let mut templates = BTreeMap::new();
    for path in protocol
        .stages
        .iter()
        .map(|s| &s.prompt)
        .chain(protocol.planning.iter().map(|p| &p.prompt))
    {
        if templates.contains_key(path) {
            continue;
        }
        let bytes = snap.insert(&prot_root, path, &format!("protocol/{path}"))?;
        templates.insert(path.clone(), String::from_utf8(bytes)?);
    }
    if model.provider == Provider::Mock {
        cfg.metadata
            .insert("experiment_type".into(), serde_json::json!("Development"));
    }
    snap.files.insert(
        "run.toml".into(),
        toml::to_string_pretty(&cfg)?.into_bytes(),
    );
    if let Some(original) = &cfg.original {
        snap.files
            .insert("run.original.toml".into(), original.clone());
    }
    let script = if let Some(name) = &model.script {
        let bytes = snap.insert(
            root,
            &format!("models/{name}"),
            &format!("model-fixtures/{name}"),
        )?;
        let steps: Vec<Value> = serde_json::from_slice(&bytes)?;
        ensure!(!steps.is_empty(), "empty mock script");
        steps
    } else {
        vec![]
    };
    let p = Package {
        config: cfg,
        task,
        protocol,
        env,
        model,
        snapshot: snap.files,
        inputs,
        templates,
        system_prompt,
        script,
    };
    protocol::validate_protocol(&p)?;
    if let Some(approved) = &p.config.desktop_selection {
        ensure!(
            *approved == p.selection_hash(),
            "selected files changed after preview; refresh inputs and confirm again"
        );
    }
    Ok(p)
}
pub fn dir_name(s: &str) -> Result<&str> {
    storage::relative(s.strip_suffix('/').unwrap_or(s))
}
pub fn validate_task(t: &Task) -> Result<()> {
    storage::id(&t.id)?;
    ensure!(
        t.schema_version == 1 && !t.version.trim().is_empty(),
        "invalid task version"
    );
    let refs = dir_name(&t.inputs.references)?.to_ascii_lowercase();
    let mut names = BTreeSet::new();
    for name in std::iter::once(&t.inputs.specification).chain(t.inputs.system_prompt.iter()) {
        storage::relative(name)?;
        let k = name.to_ascii_lowercase();
        ensure!(
            names.insert(k.clone())
                && k != refs
                && !k.starts_with(&format!("{refs}/"))
                && k != "task.toml"
                && k != "origin.json",
            "prompt file overlaps another package role"
        );
    }
    let out = dir_name(&t.output.directory)?.to_ascii_lowercase();
    ensure!(
        out != "inputs" && !out.starts_with("inputs/"),
        "output overlaps inputs"
    );
    if let Some(ext) = &t.output.required_extension {
        ensure!(
            !ext.is_empty()
                && ext.len() <= 16
                && ext.bytes().all(|v| v.is_ascii_alphanumeric())
                && t.output.requires_files,
            "invalid required output extension"
        );
    }
    Ok(())
}
pub fn validate_settings(m: &Model, e: &Environment) -> Result<()> {
    validate_model(m)?;
    validate_environment(e)?;
    ensure!(
        m.provider == Provider::Mock || e.backend == Backend::Docker,
        "live providers require Docker"
    );
    Ok(())
}
pub fn validate_model(m: &Model) -> Result<()> {
    ensure!(
        m.context_window_tokens
            .is_none_or(|n| n > 0 && n >= m.max_output_tokens as u64),
        "output token allowance exceeds configured context window"
    );
    ensure!(
        m.max_request_bytes.is_none_or(|v| v > 0),
        "model request byte limit must be positive"
    );
    ensure!(
        !m.model_id.trim().is_empty()
            && m.model_id.len() <= 160
            && m.model_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)),
        "invalid model_id"
    );
    ensure!(
        m.max_output_tokens > 0,
        "max_output_tokens must be positive"
    );
    if let Some(t) = m.temperature {
        ensure!(
            t.is_finite()
                && (0.0..=if m.provider == Provider::Anthropic {
                    1.0
                } else {
                    2.0
                })
                    .contains(&t),
            "invalid temperature"
        );
    }
    if let Some(v) = &m.reasoning_effort {
        ensure!(
            m.provider == Provider::Openai
                && ["minimal", "low", "medium", "high", "xhigh", "none"].contains(&v.as_str()),
            "unsupported reasoning_effort"
        );
    }
    if let Some(p) = &m.pricing {
        ensure!(
            !p.source.trim().is_empty()
                && [p.input_usd_per_million, p.output_usd_per_million]
                    .iter()
                    .all(|v| v.is_finite() && *v >= 0.0),
            "invalid pricing"
        );
    }
    if m.provider == Provider::Mock {
        ensure!(
            m.script.is_some() && m.api_key_env.is_none() && m.temperature.is_none(),
            "mock requires a script and no credential/temperature"
        );
    } else {
        ensure!(
            m.script.is_none(),
            "live providers cannot use replay scripts"
        );
        let key = m.api_key_env.as_deref().unwrap_or("");
        ensure!(
            !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'),
            "api_key_env must name an environment variable"
        );
    }
    Ok(())
}
pub fn validate_environment(e: &Environment) -> Result<()> {
    ensure!(
        !e.workspace.network && e.workspace.references_readonly,
        "workspace must disable network and mount inputs read-only"
    );
    match (e.backend, &e.docker) {
        (Backend::Mock, None) => (),
        (Backend::Docker, Some(d)) => {
            let (repo, digest) = d
                .image
                .rsplit_once("@sha256:")
                .context("Docker image requires repository@sha256:digest")?;
            ensure!(
                !repo.is_empty()
                    && repo.as_bytes()[0].is_ascii_alphanumeric()
                    && repo
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._/-:".contains(&b))
                    && digest.len() == 64
                    && digest.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid image digest"
            );
            ensure!(
                d.cpus > 0
                    && d.pids >= 8
                    && d.memory_mb >= 32
                    && d.disk_mb > 0
                    && d.disk_mb <= d.memory_mb,
                "invalid Docker limits"
            );
        }
        _ => anyhow::bail!("backend and Docker settings disagree"),
    }
    let mut seen = BTreeSet::new();
    for n in &e.tools.enabled {
        ensure!(
            crate::tools::lookup(n).is_some() && seen.insert(n),
            "unknown or duplicate tool {n}"
        );
    }
    let l = &e.limits;
    ensure!(
        (1..=86400).contains(&l.seconds)
            && (1..=l.seconds).contains(&l.tool_seconds)
            && (1..=256).contains(&l.max_stages)
            && l.model_calls > 0
            && l.tool_calls > 0,
        "invalid time, stage, or call limits"
    );
    ensure!(
        [
            l.tool_bytes,
            l.artifact_bytes,
            l.plan_bytes,
            l.output_bytes,
            l.context_bytes
        ]
        .into_iter()
        .all(|v| (1..=storage::PACKAGE_BYTES).contains(&v)),
        "byte limits must be 1..64 MiB"
    );
    ensure!(
        l.tokens != Some(0) && l.cost_usd.is_none_or(|v| v.is_finite() && v > 0.0),
        "invalid token/cost limit"
    );

    Ok(())
}
pub fn check_template(template: &str, bindings: &Bindings) -> Result<()> {
    let dummy = bindings.keys().map(|k| (k.clone(), Value::Null)).collect();
    context::render(template, &dummy).map(|_| ())
}
