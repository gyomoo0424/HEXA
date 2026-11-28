use crate::{
    package::{self, Completion, Mode, Package, Stage},
    storage,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const PLAN_SCHEMA: &str = include_str!("plan.schema.json");
pub fn validate_protocol(p: &Package) -> Result<()> {
    match p.protocol.execution.mode {
        Mode::Static => {
            ensure!(
                p.protocol.planning.is_none(),
                "static protocol cannot include planner"
            );
            ordered(p, &p.protocol.stages, false)?;
        }
        Mode::PlanThenExecute => {
            ensure!(
                p.protocol.stages.is_empty(),
                "generated protocol cannot also supply static stages"
            );
            let plan = p
                .protocol
                .planning
                .as_ref()
                .context("planning settings required")?;
            ensure!(
                plan.max_regenerations <= 3 && p.env.limits.max_stages >= 2,
                "invalid planner limits"
            );
            for (k, v) in &plan.inputs {
                storage::id(k)?;
                base_ref(p, v)?;
            }
            package::check_template(&p.templates[&plan.prompt], &plan.inputs)?;
        }
    }
    Ok(())
}
fn base_ref(p: &Package, v: &str) -> Result<()> {
    if let Some(k) = v.strip_prefix("shared.") {
        ensure!(
            p.protocol.shared.contains_key(k),
            "unknown shared input {v}"
        );
    } else {
        ensure!(
            matches!(
                v,
                "task.id"
                    | "task.specification"
                    | "task.specification_file"
                    | "task.references"
                    | "workspace.output_directory"
                    | "workspace.files"
            ),
            "unknown input {v}"
        );
    }
    Ok(())
}
pub fn generated(p: &Package, raw: &str) -> Result<Vec<Stage>> {
    ensure!(
        raw.len() <= p.env.limits.plan_bytes,
        "plan exceeds byte limit"
    );
    let v: Value = serde_json::from_str(raw).context("planner response must be a JSON object")?;
    let schema: Value = serde_json::from_str(PLAN_SCHEMA)?;
    let validator = jsonschema::validator_for(&schema)?;
    if let Err(e) = validator.validate(&v) {
        bail!("plan schema at {}: {}", e.instance_path, e);
    }
    let stages: Vec<Stage> = serde_json::from_value(v["stages"].clone())?;
    ordered(p, &stages, true)
}
pub fn ordered(p: &Package, stages: &[Stage], dynamic: bool) -> Result<Vec<Stage>> {
    ensure!(
        !stages.is_empty() && stages.len() + usize::from(dynamic) <= p.env.limits.max_stages,
        "stage count exceeds budget or is empty"
    );
    let mut names = BTreeSet::new();
    let mut defs = BTreeMap::new();
    for s in stages {
        storage::id(&s.id)?;
        ensure!(
            s.id != "__planning" && names.insert(s.id.to_lowercase()),
            "duplicate or reserved stage id {}",
            s.id
        );
        defs.insert(&s.id, s);
    }
    let finals: Vec<_> = stages.iter().filter(|s| s.terminal).collect();
    ensure!(finals.len() == 1, "exactly one terminal stage required");
    let final_id = &finals[0].id;
    let mut deps = BTreeMap::new();
    for s in stages {
        let mut dep: BTreeSet<String> = s.depends_on.iter().cloned().collect();
        ensure!(
            dep.len() == s.depends_on.len(),
            "repeated dependency in {}",
            s.id
        );
        for (k, v) in &s.inputs {
            storage::id(k)?;
            if let Some(link) = v.strip_prefix("stage.") {
                let (id, out) = link
                    .split_once('.')
                    .context("expected stage.<id>.<output>")?;
                let src = defs
                    .get(&id.to_owned())
                    .with_context(|| format!("unknown stage {id}"))?;
                ensure!(src.outputs.contains_key(out), "undefined output {v}");
                dep.insert(id.to_owned());
            } else {
                base_ref(p, v)?;
            }
        }
        for k in s.outputs.keys() {
            storage::id(k)?;
        }
        for (name, schema) in &s.output_schemas {
            ensure!(
                s.outputs.contains_key(name),
                "schema refers to undefined output {name}"
            );
            ensure!(
                serde_json::to_vec(schema)?.len() <= p.env.limits.output_bytes,
                "output schema exceeds limit"
            );
            crate::context::schema::validate_declaration(schema, 0)?;
        }
        ensure!(
            dep.iter().all(|n| defs.contains_key(n)),
            "undefined dependency for {}",
            s.id
        );
        let prompt = if dynamic {
            &s.prompt
        } else {
            p.templates.get(&s.prompt).context("missing prompt")?
        };
        ensure!(
            !prompt.trim().is_empty() && prompt.len() <= p.env.limits.context_bytes,
            "invalid prompt size"
        );
        package::check_template(prompt, &s.inputs)?;
        if s.completion == Completion::Explicit {
            let tool = if s.terminal {
                "finish"
            } else {
                "complete_stage"
            };
            ensure!(
                p.env.tools.enabled.iter().any(|v| v == tool),
                "{} requires tool {tool}",
                s.id
            );
        } else if s.terminal {
            ensure!(
                !p.task.output.requires_files,
                "file submission requires an explicit terminal stage"
            );
        }
        if s.terminal {
            dep.extend(
                stages
                    .iter()
                    .filter(|other| other.id != *final_id)
                    .map(|other| other.id.clone()),
            );
        }
        deps.insert(s.id.clone(), dep);
    }
    let mut done = BTreeSet::new();
    let mut sorted = Vec::new();
    while sorted.len() < stages.len() {
        let next = stages
            .iter()
            .find(|s| !done.contains(&s.id) && deps[&s.id].is_subset(&done))
            .context("cyclic dependencies (including terminal ordering)")?;
        done.insert(next.id.clone());
        sorted.push(next.clone());
    }
    Ok(sorted)
}
