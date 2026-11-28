use crate::{
    context::{self, Data},
    package::{Completion, Environment, Stage},
    workspace::Workspace,
};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Serialize)]
pub struct Definition {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}
pub enum Effect {
    Result(Value),
    Stage(Data),
    Finish {
        outputs: Data,
        paths: Vec<String>,
        reason: String,
    },
    Abandon(String),
}
#[async_trait]
pub trait Tool: Sync {
    fn definition(&self) -> Definition;
    async fn invoke(
        &self,
        args: &Value,
        ws: &dyn Workspace,
        s: &Stage,
        e: &Environment,
    ) -> Result<Effect>;
}
pub struct Builtin(&'static str);
const NAMES: [&str; 8] = [
    "list_files",
    "read_file",
    "write_file",
    "code_exec",
    "view_image",
    "complete_stage",
    "finish",
    "abandon",
];
pub fn lookup(name: &str) -> Option<Builtin> {
    NAMES.iter().find(|n| **n == name).map(|n| Builtin(n))
}
pub fn available(s: &Stage, e: &Environment) -> Vec<Definition> {
    e.tools
        .enabled
        .iter()
        .filter(|n| match n.as_str() {
            "finish" => s.terminal && s.completion == Completion::Explicit,
            "complete_stage" => !s.terminal && s.completion == Completion::Explicit,
            "code_exec" => e.backend == crate::package::Backend::Docker,
            _ => true,
        })
        .filter_map(|n| lookup(n).map(|t| t.definition()))
        .collect()
}
#[async_trait]
impl Tool for Builtin {
    fn definition(&self) -> Definition {
        let string = json!({"type":"string"});
        let obj = json!({"type":"object"});
        let (description, props, req) = match self.0 {
            "list_files" => (
                "List regular files under a workspace path. Omit path for all files.",
                json!({"path":string}),
                vec![],
            ),
            "read_file" => (
                "Read a UTF-8 file inside the workspace.",
                json!({"path":string}),
                vec!["path"],
            ),
            "write_file" => (
                "Write UTF-8 text to a writable relative path.",
                json!({"path":string,"text":string}),
                vec!["path", "text"],
            ),
            "code_exec" => (
                "Execute a shell command inside the isolated Linux workspace.",
                json!({"command":string}),
                vec!["command"],
            ),
            "view_image" => (
                "Return a PNG or JPEG workspace file as image input.",
                json!({"path":string}),
                vec!["path"],
            ),
            "complete_stage" => (
                "Complete the current stage with its named outputs.",
                json!({"outputs":obj}),
                vec!["outputs"],
            ),
            "finish" => (
                "Submit files or directories under the task output directory and named outputs.",
                json!({"reason":string,"paths":{"type":"array","uniqueItems":true,"items":string},"outputs":obj}),
                vec!["reason", "paths"],
            ),
            "abandon" => (
                "End the run and record the reason.",
                json!({"reason":string}),
                vec!["reason"],
            ),
            _ => unreachable!(),
        };
        Definition {
            name: self.0,
            description,
            schema: json!({"type":"object","properties":props,"required":req,"additionalProperties":false}),
        }
    }
    async fn invoke(
        &self,
        a: &Value,
        ws: &dyn Workspace,
        s: &Stage,
        e: &Environment,
    ) -> Result<Effect> {
        let d = self.definition();
        let validator = jsonschema::validator_for(&d.schema)?;
        if let Err(err) = validator.validate(a) {
            anyhow::bail!("{} argument {}: {}", self.0, err.instance_path, err);
        }
        let cap = e.limits.tool_bytes;
        let arg = |k: &str| a[k].as_str().context("expected string tool argument");
        let value = match self.0 {
            "list_files" => json!({"files":ws.list(a["path"].as_str().unwrap_or("")).await?}),
            "read_file" => json!({"text":String::from_utf8(ws.read(arg("path")?,cap).await?)?}),
            "write_file" => {
                let data = arg("text")?.as_bytes();
                ensure!(data.len() <= cap, "write exceeds tool size limit");
                ws.write(arg("path")?, data).await?;
                json!({"bytes":data.len()})
            }
            "code_exec" => ws.execute(arg("command")?, cap).await?,
            "view_image" => {
                let b = ws.read(arg("path")?, cap).await?;
                let reader =
                    image::ImageReader::new(std::io::Cursor::new(&b)).with_guessed_format()?;
                let mime = match reader.format() {
                    Some(image::ImageFormat::Png) => "image/png",
                    Some(image::ImageFormat::Jpeg) => "image/jpeg",
                    _ => anyhow::bail!("expected PNG or JPEG"),
                };
                let (width, height) = reader.into_dimensions()?;
                ensure!(
                    width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 16_000_000,
                    "invalid or oversized image dimensions"
                );
                json!({"mime":mime,"base64":STANDARD.encode(b)})
            }
            "complete_stage" => {
                return Ok(Effect::Stage(context::outputs(
                    s,
                    a["outputs"].clone(),
                    e.limits.output_bytes,
                )?));
            }
            "finish" => {
                return Ok(Effect::Finish {
                    outputs: context::outputs(
                        s,
                        a.get("outputs").cloned().unwrap_or(json!({})),
                        e.limits.output_bytes,
                    )?,
                    paths: serde_json::from_value(a["paths"].clone())?,
                    reason: arg("reason")?.into(),
                });
            }
            "abandon" => return Ok(Effect::Abandon(arg("reason")?.into())),
            _ => unreachable!(),
        };
        ensure!(
            serde_json::to_vec(&value)?.len() <= cap,
            "tool result exceeds byte limit"
        );
        Ok(Effect::Result(value))
    }
}
