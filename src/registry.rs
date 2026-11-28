//! Registration and versioned publication shared by the desktop and verification tools.
use crate::{
    core,
    package::{self, Submission, Task, TaskInputs},
    storage::{self, Files},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use tempfile::Builder;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub destination: String,
    pub role: String,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Origin {
    pub project: String,
    pub scenario: String,
    pub allowlist_sha256: String,
    pub files: Vec<Entry>,
}
pub struct Draft {
    pub task: Task,
    pub files: Files,
    pub origin: Option<Origin>,
}
#[derive(Clone)]
pub struct Details {
    pub task: Task,
    pub user: String,
    pub system: Option<String>,
    pub refs: Files,
    pub origin: Option<Origin>,
    pub revision: String,
}

fn matches_receipt(task: &Task, files: &Files, origin: &Origin) -> Result<()> {
    let refs = package::dir_name(&task.inputs.references)?;
    let mut seen = BTreeSet::new();
    for e in &origin.files {
        let name = &e.destination;
        let valid = match e.role.as_str() {
            "user_prompt" => name == &task.inputs.specification,
            "system_prompt" => task.inputs.system_prompt.as_ref() == Some(name),
            "reference" => name.starts_with(&format!("{refs}/")),
            _ => false,
        };
        let b = files
            .get(name)
            .context("registered allowlisted file missing")?;
        ensure!(
            valid
                && seen.insert(name.to_lowercase())
                && b.len() as u64 == e.bytes
                && storage::sha(b) == e.sha256,
            "registered role, bytes or SHA-256 mismatch: {name}"
        );
    }
    ensure!(
        seen.len() == files.len(),
        "unexpected registered generation file"
    );
    Ok(())
}
pub fn verified_origin(dir: &Path, task: &Task, snapshot: &Files) -> Result<Option<Vec<u8>>> {
    if !task.source.contains_key("receipt_sha256") {
        ensure!(
            !dir.join("origin.json").try_exists()?,
            "research receipt declaration missing"
        );
        return Ok(None);
    }
    let b = storage::read_file(
        &storage::checked(dir, "origin.json")?,
        storage::PACKAGE_BYTES,
    )?;
    ensure!(
        Some(&storage::sha(&b)) == task.source.get("receipt_sha256"),
        "research origin receipt changed"
    );
    let origin: Origin = serde_json::from_slice(&b)?;
    let files = snapshot
        .iter()
        .filter_map(|(n, b)| {
            n.strip_prefix("task/")
                .filter(|n| *n != "task.toml")
                .map(|n| (n.to_owned(), b.clone()))
        })
        .collect();
    matches_receipt(task, &files, &origin)?;
    Ok(Some(b))
}
pub fn details(root: &Path, id: &str) -> Result<Details> {
    storage::id(id)?;
    let dir = storage::checked(root, &format!("tasks/{id}"))?;
    read_task(&dir, id)
}
fn read_task(dir: &Path, id: &str) -> Result<Details> {
    let raw = storage::read_file(&storage::checked(dir, "task.toml")?, 1024 * 1024)?;
    let task: Task = toml::from_str(std::str::from_utf8(&raw)?.trim_start_matches('\u{feff}'))?;
    ensure!(task.id == id, "task ID differs from folder");
    package::validate_task(&task)?;
    let mut files = Files::new();
    let mut remaining = storage::PACKAGE_BYTES
        .checked_sub(raw.len())
        .context("task too large")?;
    let mut read = |n: &str| -> Result<Vec<u8>> {
        let bytes = storage::read_file(&storage::checked(dir, n)?, remaining)?;
        remaining -= bytes.len();
        files.insert(format!("task/{n}"), bytes.clone());
        Ok(bytes)
    };
    let user = String::from_utf8(read(&task.inputs.specification)?)?;
    let system = task
        .inputs
        .system_prompt
        .as_deref()
        .map(|n| -> Result<String> { Ok(String::from_utf8(read(n)?)?) })
        .transpose()?;
    let folder = package::dir_name(&task.inputs.references)?;
    ensure!(
        storage::plain(&storage::checked(dir, folder)?)?.is_dir(),
        "references directory required"
    );
    let mut refs = Files::new();
    for n in storage::list(dir, folder)? {
        refs.insert(n[folder.len() + 1..].into(), read(&n)?);
    }
    let origin = verified_origin(dir, &task, &files)?
        .map(|b| serde_json::from_slice(&b))
        .transpose()?;
    Ok(Details {
        task,
        user,
        system,
        refs,
        origin,
        revision: storage::sha(&raw),
    })
}
#[allow(clippy::too_many_arguments)]
pub fn manual(
    id: &str,
    name: &str,
    description: &str,
    user: &str,
    system: Option<&str>,
    references: &Files,
    required: bool,
    ext: Option<String>,
) -> Result<Draft> {
    storage::id(id)?;
    ensure!(!user.is_empty(), "enter or select a user prompt");
    let mut files = Files::from([("specification.txt".into(), user.as_bytes().to_vec())]);
    if let Some(s) = system {
        ensure!(!s.is_empty(), "empty system prompt");
        files.insert("system.txt".into(), s.as_bytes().to_vec());
    }
    for (n, b) in references {
        storage::relative(n)?;
        files.insert(format!("references/{n}"), b.clone());
    }
    Ok(Draft {
        task: Task {
            schema_version: 1,
            id: id.into(),
            version: "1.0.0".into(),
            display_name: Some(name.into()),
            description: Some(description.into()),
            inputs: TaskInputs {
                specification: "specification.txt".into(),
                system_prompt: system.map(|_| "system.txt".into()),
                references: "references".into(),
            },
            output: Submission {
                directory: "artifacts".into(),
                requires_files: required,
                required_extension: ext,
            },
            source: BTreeMap::new(),
        },
        files,
        origin: None,
    })
}
pub fn publish(root: &Path, mut draft: Draft, edit: Option<&str>) -> Result<Details> {
    let _guard = core::lock(root)?;
    let id = draft.task.id.clone();
    storage::id(&id)?;
    let dest = storage::checked(root, &format!("tasks/{id}"))?;
    let mut old = None;
    if let Some(expected) = edit {
        let d = read_task(&dest, &id)?;
        ensure!(
            d.origin.is_none(),
            "published research original is read-only; create a copy with a new ID"
        );
        ensure!(d.revision == expected, "task changed since it was opened");
        old = Some(d);
    } else {
        ensure!(
            !dest.try_exists()?,
            "task ID already exists; choose a new ID"
        );
    }
    package::validate_task(&draft.task)?;
    let stage = Builder::new().prefix(".hexa-task-").tempdir_in(root)?;
    let tmp = stage.path();
    let mut total = 0usize;
    let mut seen = BTreeSet::new();
    for (name, b) in &draft.files {
        storage::relative(name)?;
        ensure!(
            seen.insert(name.to_lowercase())
                && !["task.toml", "origin.json"].contains(&name.to_lowercase().as_str()),
            "duplicate or reserved task destination"
        );
        total = total.checked_add(b.len()).context("size overflow")?;
        ensure!(
            total < storage::PACKAGE_BYTES && seen.len() < storage::MAX_FILES,
            "task exceeds package limits"
        );
        storage::atomic(&storage::checked(tmp, name)?, b)?;
    }
    fs::create_dir_all(storage::checked(
        tmp,
        package::dir_name(&draft.task.inputs.references)?,
    )?)?;
    if let Some(origin) = &draft.origin {
        matches_receipt(&draft.task, &draft.files, origin)?;
        let b = serde_json::to_vec_pretty(origin)?;
        draft
            .task
            .source
            .insert("receipt_sha256".into(), storage::sha(&b));
        storage::atomic(&tmp.join("origin.json"), &b)?;
    }
    storage::atomic(
        &tmp.join("task.toml"),
        toml::to_string_pretty(&draft.task)?.as_bytes(),
    )?;
    let checked = read_task(tmp, &id)?;
    if let Some(old) = old {
        // Immutable revision files are made visible by one atomic manifest replacement.
        let prefix = format!("revisions/{}", uuid::Uuid::new_v4());
        let revisions = storage::checked(&dest, "revisions")?;
        fs::create_dir_all(revisions)?;
        let next = storage::checked(&dest, &prefix)?;
        let mut task = checked.task;
        task.version = format!(
            "{}+{}",
            old.task.version.split('+').next().unwrap_or("1.0.0"),
            &prefix[10..18]
        );
        task.inputs.specification = format!("{prefix}/{}", task.inputs.specification);
        task.inputs.references = format!("{prefix}/{}", task.inputs.references);
        task.inputs.system_prompt = task.inputs.system_prompt.map(|s| format!("{prefix}/{s}"));
        let manifest = toml::to_string_pretty(&task)?;
        fs::rename(tmp, &next)?;
        storage::atomic(&dest.join("task.toml"), manifest.as_bytes())?;
    } else {
        fs::rename(tmp, &dest)?;
    }
    read_task(&dest, &id)
}
pub fn catalog(root: &Path, group: &str, dirs: bool) -> Vec<String> {
    let mut ids = Vec::new();
    if let Ok(rd) = fs::read_dir(root.join(group)) {
        for e in rd.flatten() {
            let p = e.path();
            if storage::plain(&p).is_err() {
                continue;
            }
            let id = if dirs
                && p.join(if group == "tasks" {
                    "task.toml"
                } else {
                    "protocol.toml"
                })
                .is_file()
            {
                p.file_name()
            } else if !dirs && p.extension().is_some_and(|v| v == "toml") {
                p.file_stem()
            } else {
                None
            };
            if let Some(id) = id
                .and_then(|v| v.to_str())
                .filter(|id| storage::id(id).is_ok())
            {
                ids.push(id.into());
            }
        }
    }
    ids.sort();
    ids
}
pub fn save_profile(
    root: &Path,
    group: &str,
    id: &str,
    bytes: &[u8],
    expected: Option<&str>,
) -> Result<()> {
    ensure!(
        ["models", "environments"].contains(&group),
        "invalid registry"
    );
    storage::id(id)?;
    let s = std::str::from_utf8(bytes)?;
    if group == "models" {
        let m: package::Model = toml::from_str(s)?;
        ensure!(
            m.id == id && m.schema_version == 1 && !m.version.trim().is_empty(),
            "model identity mismatch"
        );
        package::validate_model(&m)?;
        if let Some(script) = &m.script {
            storage::read_file(
                &storage::checked(root, &format!("models/{script}"))?,
                storage::PACKAGE_BYTES,
            )?;
        }
    } else {
        let e: package::Environment = toml::from_str(s)?;
        ensure!(
            e.id == id && e.schema_version == 1 && !e.version.trim().is_empty(),
            "environment identity mismatch"
        );
        package::validate_environment(&e)?;
    }
    let _guard = core::lock(root)?;
    let p = storage::checked(root, &format!("{group}/{id}.toml"))?;
    if let Some(hash) = expected {
        ensure!(
            storage::sha(&storage::read_file(&p, 1024 * 1024)?) == hash,
            "profile changed; reload"
        );
    } else {
        ensure!(!p.try_exists()?, "profile ID already exists");
    }
    storage::atomic(&p, bytes)
}
pub fn read_profile<T: serde::de::DeserializeOwned>(
    root: &Path,
    group: &str,
    id: &str,
) -> Result<T> {
    storage::id(id)?;
    let b = storage::read_file(
        &storage::checked(root, &format!("{group}/{id}.toml"))?,
        1024 * 1024,
    )?;
    Ok(toml::from_str(
        std::str::from_utf8(&b)?.trim_start_matches('\u{feff}'),
    )?)
}
pub fn trusted_root(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "choose an absolute project directory");
    for parent in path.ancestors() {
        if !parent.as_os_str().is_empty() {
            storage::plain(parent)?;
        }
    }
    Ok(path.canonicalize()?)
}
