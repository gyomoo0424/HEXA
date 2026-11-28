use crate::package::{Bindings, DataType, Package, Stage};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub type Data = BTreeMap<String, Value>;
pub fn bind(
    p: &Package,
    inputs: &Bindings,
    previous: &BTreeMap<String, Data>,
    workspace: &[String],
) -> Result<Data> {
    inputs
        .iter()
        .map(|(name, source)| {
            let v = match source.as_str() {
                "task.id" => json!(p.task.id),
                "task.specification" => json!(std::str::from_utf8(&p.inputs["specification.md"])?),
                "task.specification_file" => json!("inputs/specification.md"),
                "task.references" => json!(
                    p.inputs
                        .keys()
                        .filter(|k| k.starts_with("references/"))
                        .map(|k| format!("inputs/{k}"))
                        .collect::<Vec<_>>()
                ),
                "workspace.output_directory" => {
                    json!(crate::package::dir_name(&p.task.output.directory)?)
                }
                "workspace.files" => json!(workspace),
                s if s.starts_with("shared.") => p
                    .protocol
                    .shared
                    .get(&s[7..])
                    .context("missing shared value")?
                    .clone(),
                s if s.starts_with("stage.") => {
                    let (id, out) = s[6..].split_once('.').context("invalid upstream binding")?;
                    previous
                        .get(id)
                        .and_then(|v| v.get(out))
                        .with_context(|| format!("unavailable upstream value {s}"))?
                        .clone()
                }
                _ => bail!("unknown binding {source}"),
            };
            Ok((name.clone(), v))
        })
        .collect()
}
pub fn render(template: &str, inputs: &Data) -> Result<String> {
    render_counted(template, inputs).map(|(text, _)| text)
}
pub fn render_counted(
    mut template: &str,
    inputs: &Data,
) -> Result<(String, BTreeMap<String, usize>)> {
    let mut counts = BTreeMap::new();
    let mut out = String::new();
    while let Some((before, rest)) = template.split_once("{{") {
        ensure!(
            !before.contains("}}"),
            "unexpected closing template delimiter"
        );
        out.push_str(before);
        let (key, tail) = rest.split_once("}}").context("unclosed input binding")?;
        let name = key
            .trim()
            .strip_prefix("inputs.")
            .context("only inputs.<name> is supported")?;
        let v = inputs
            .get(name)
            .with_context(|| format!("undefined template variable {key}"))?;
        *counts.entry(name.to_owned()).or_insert(0) += 1;
        if let Some(s) = v.as_str() {
            out.push_str(s)
        } else {
            out.push_str(&serde_json::to_string(v)?)
        }
        template = tail;
    }
    ensure!(
        !template.contains("}}"),
        "unexpected closing template delimiter"
    );
    out.push_str(template);
    Ok((out, counts))
}
pub fn outputs(stage: &Stage, v: Value, limit: usize) -> Result<Data> {
    ensure!(
        serde_json::to_vec(&v)?.len() <= limit,
        "stage output size exceeded"
    );
    let map = v.as_object().context("outputs must be a named object")?;
    ensure!(
        map.len() == stage.outputs.len(),
        "output keys do not match declarations"
    );
    for (k, t) in &stage.outputs {
        let x = map
            .get(k)
            .with_context(|| format!("required output {k} missing"))?;
        let valid = match t {
            DataType::Json => true,
            DataType::Text => x.is_string(),
            DataType::File => x
                .as_str()
                .is_some_and(|s| crate::storage::relative(s).is_ok()),
            DataType::Files => x.as_array().is_some_and(|a| {
                a.iter().all(|v| {
                    v.as_str()
                        .is_some_and(|s| crate::storage::relative(s).is_ok())
                })
            }),
        };
        ensure!(valid, "output {k} must be {t:?}");
        if let Some(schema) = stage.output_schemas.get(k) {
            let validator = jsonschema::validator_for(schema)?;
            if let Err(e) = validator.validate(x) {
                bail!("output {k} at {}: {}", e.instance_path, e);
            }
        }
    }
    Ok(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}
pub fn response(stage: &Stage, text: &str, limit: usize) -> Result<Data> {
    ensure!(text.len() <= limit, "response exceeds output limit");
    let value = if stage.outputs.is_empty() {
        Value::Object(Map::new())
    } else if stage.outputs.len() == 1 && stage.outputs.values().next() == Some(&DataType::Text) {
        json!({stage.outputs.keys().next().unwrap():text})
    } else {
        serde_json::from_str(text).context("expected a JSON object keyed by output name")?
    };
    outputs(stage, value, limit)
}
pub mod schema;

/// Only byte limits and configured output reservations are exact before a response.
pub fn preflight_size(p: &Package) -> Result<Value> {
    let policy = p.protocol.context.system_prompt.unwrap_or_default();
    let applies = policy.execution || (policy.planning && p.protocol.planning.is_some());
    let bytes = p
        .system_prompt
        .as_ref()
        .filter(|_| applies)
        .map_or(0, String::len);
    let limit = p
        .model
        .max_request_bytes
        .unwrap_or(p.env.limits.context_bytes)
        .min(p.env.limits.context_bytes);
    ensure!(
        bytes <= limit,
        "system prompt alone is {bytes} bytes; request limit is {limit} bytes"
    );
    if bytes > 0
        && let Some(window) = p.model.context_window_tokens
    {
        ensure!(
            u64::from(p.model.max_output_tokens) < window,
            "no context left for input after maximum output reservation"
        );
    }
    Ok(
        json!({"system_utf8_bytes":bytes,"request_byte_limit":limit,"context_window_tokens":p.model.context_window_tokens,
        "max_output_tokens":p.model.max_output_tokens,"run_token_budget":p.env.limits.tokens,"system_only_token_estimate":bytes.div_ceil(4),
        "estimate_method":"UTF-8 bytes / 4, heuristic only; excludes history, user, tools and output","exact_token_fit":"UNVERIFIED","placeholder":"literal"}),
    )
}
pub fn attach_system(
    provider: crate::package::Provider,
    body: &mut Value,
    text: Option<&str>,
) -> (&'static str, Option<String>) {
    use crate::package::Provider;
    let (field, pointer) = match provider {
        Provider::Openai => ("instructions", "/instructions"),
        Provider::Anthropic | Provider::Mock => ("system", "/system"),
        Provider::Gemini => ("systemInstruction", "/systemInstruction/parts/0/text"),
    };
    if let Some(t) = text {
        body[field] = if provider == Provider::Gemini {
            json!({"parts":[{"text":t}]})
        } else {
            json!(t)
        };
    }
    (
        field,
        body.pointer(pointer)
            .and_then(Value::as_str)
            .map(|t| crate::storage::sha(t.as_bytes())),
    )
}
