use crate::{
    adapters::{self, Adapter, Message, ToolReply, Turn},
    context::{self, Data},
    core::{Classify, Fault, Meter, Outcome, ReasonCode, Status},
    package::{self, Bindings, Completion, DataType, Mode, Package, Session, Stage},
    protocol,
    storage::{self, Files, trace::Trace},
    tools::{self, Definition, Effect, Tool},
    workspace::Workspace,
};
use anyhow::Context;
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

const IO: Status = Status::EnvironmentError;
pub struct Runtime<'a> {
    pub package: &'a Package,
    pub trace: &'a mut Trace,
    pub workspace: &'a dyn Workspace,
    pub adapter: Box<dyn Adapter>,
    pub meter: &'a mut Meter,
    history: Vec<Message>,
    outputs: BTreeMap<String, Data>,
    output_types: BTreeMap<String, DataType>,
    context_digest: String,
    pub artifacts: Vec<Value>,
    pub reason: String,
    pub(crate) cancel: tokio_util::sync::CancellationToken,
}
impl<'a> Runtime<'a> {
    pub fn new(
        package: &'a Package,
        trace: &'a mut Trace,
        workspace: &'a dyn Workspace,
        adapter: Box<dyn Adapter>,
        meter: &'a mut Meter,
    ) -> Self {
        Self {
            package,
            trace,
            workspace,
            adapter,
            meter,
            history: vec![],
            outputs: BTreeMap::new(),
            output_types: BTreeMap::new(),
            context_digest: String::new(),
            artifacts: vec![],
            reason: String::new(),
            cancel: tokio_util::sync::CancellationToken::new(),
        }
    }
    fn check_stop(&self) -> Outcome<()> {
        if self.cancel.is_cancelled() {
            return Err(Fault::new(
                Status::Cancelled,
                "operator requested cancellation",
            ));
        }
        Ok(())
    }
    fn event(&mut self, kind: &str, data: Value) -> Outcome<()> {
        self.trace.event(kind, data).at(IO)
    }
    fn usage(&mut self) -> Outcome<()> {
        let summary = self.meter.snapshot(&self.package.model);
        storage::json(&self.trace.dir.join("usage.json"), &summary).at(IO)?;
        self.event("usage", summary)
    }
    async fn begin(
        &mut self,
        id: &str,
        template: &str,
        inputs: &Bindings,
        session: &Session,
    ) -> Outcome<String> {
        let p = self.package;
        if self.meter.stages >= p.env.limits.max_stages {
            return Err(Fault::budget(ReasonCode::StageLimit));
        }
        self.meter.stages += 1;
        self.trace.stage = Some(id.into());
        self.trace.turn = 0;
        self.event("stage_started", json!({"session":session}))?;
        if *session == Session::Fresh {
            self.history.clear();
        }
        let dir = self.trace.stage_dir();
        let receipt_path = dir.join("context_receipt.json");
        let dummy = inputs.keys().map(|k| (k.clone(), Value::Null)).collect();
        let (_, refs) = context::render_counted(template, &dummy).at(Status::InvalidOutput)?;
        let mut entries = serde_json::Map::new();
        for (name, source) in inputs {
            let ty = match source.as_str() {
                "workspace.files" | "task.references" => DataType::Files,
                "task.specification_file" => DataType::File,
                s if s.starts_with("shared.") => DataType::Json,
                s if s.starts_with("stage.") => {
                    *self.output_types.get(s).unwrap_or(&DataType::Json)
                }
                _ => DataType::Text,
            };
            let refs = refs.get(name).copied().unwrap_or(0);
            entries.insert(name.clone(),json!({"id":name,"source":source,"stage_id":id,"logical_type":ty,
            "declared":true,"bound":false,"injected":false,"template_referenced":refs>0,"insertions":0,
            "value_sha256":Value::Null,"workspace_path_value":matches!(ty,DataType::File|DataType::Files)}));
        }
        let system_policy = p.protocol.context.system_prompt.unwrap_or_default();
        let mut receipt = json!({"system_context":{"declared":p.system_prompt.is_some(),"source":p.task.inputs.system_prompt,
            "bound":p.system_prompt.is_some() && if id=="__planning"{system_policy.planning}else{system_policy.execution},
            "applied_evidence":"per-turn context and serialized request"},"schema_version":1,"stage_id":id,"session":session,"inherited_messages":self.history.len(),
            "hash_encoding":"compact JSON UTF-8","template_sha256":storage::sha(template.as_bytes()),"inputs":entries});
        storage::json(&receipt_path, &receipt).at(IO)?;
        let mut values = Data::new();
        for (name, source) in inputs {
            let listing = if source == "workspace.files" {
                self.workspace.list("").await.at(IO)?
            } else {
                vec![]
            };
            let one = Bindings::from([(name.clone(), source.clone())]);
            let bound =
                context::bind(p, &one, &self.outputs, &listing).at(Status::InvalidOutput)?;
            let value = &bound[name];
            receipt["inputs"][name]["bound"] = json!(true);
            receipt["inputs"][name]["value_sha256"] =
                json!(storage::sha(&serde_json::to_vec(value).at(IO)?));
            values.extend(bound);
            storage::json(&receipt_path, &receipt).at(IO)?;
        }
        let (text, counts) =
            context::render_counted(template, &values).at(Status::InvalidOutput)?;
        for (name, count) in counts {
            receipt["inputs"][&name]["injected"] = json!(true);
            receipt["inputs"][&name]["insertions"] = json!(count);
        }
        receipt["rendered_sha256"] = json!(storage::sha(text.as_bytes()));
        let bytes = serde_json::to_vec_pretty(&receipt).at(IO)?;
        self.context_digest = storage::sha(&bytes);
        storage::atomic(&receipt_path, &bytes).at(IO)?;
        storage::json(
            &dir.join("inputs.json"),
            &json!({"bindings":inputs,"values":values}),
        )
        .at(IO)?;
        storage::atomic(&dir.join("prompts/template.md"), template.as_bytes()).at(IO)?;
        storage::atomic(&dir.join("prompts/rendered.md"), text.as_bytes()).at(IO)?;
        Ok(text)
    }
    async fn call(&mut self, tools: &[Definition]) -> Outcome<(Turn, Value)> {
        let p = self.package;
        let l = &p.env.limits;
        self.meter.check(l, &p.model, true)?;
        if self.meter.calls >= l.model_calls {
            return Err(Fault::budget(ReasonCode::ModelCallLimit));
        }
        self.trace.turn += 1;
        let n = self.trace.turn;
        let dir = self.trace.stage_dir();
        let mut body = self.adapter.request(&self.history, tools);
        let policy = p.protocol.context.system_prompt.unwrap_or_default();
        let enabled = if self.trace.stage.as_deref() == Some("__planning") {
            policy.planning
        } else {
            policy.execution
        };
        let (system_field, applied_hash) = context::attach_system(
            p.model.provider,
            &mut body,
            p.system_prompt.as_deref().filter(|_| enabled),
        );
        let limit = l
            .context_bytes
            .min(p.model.max_request_bytes.unwrap_or(l.context_bytes));
        if applied_hash.is_some()
            && p.model.context_window_tokens == Some(u64::from(p.model.max_output_tokens))
        {
            return Err(Fault::new(
                Status::ContextLimit,
                "no input capacity after output reservation",
            ));
        }
        let bytes = serde_json::to_vec(&body).at(IO)?;
        if bytes.len() > limit {
            return Err(Fault::new(
                Status::ContextLimit,
                format!("request is {} bytes, limit {}", bytes.len(), limit),
            ));
        }
        storage::atomic(&dir.join(format!("prompts/turn-{n:04}.json")), &bytes).at(IO)?;
        let direct = matches!(self.history.last(), Some(Message::Prompt(_)));
        let prompt = self.history.iter().rev().find_map(|m| {
            if let Message::Prompt(s) = m {
                Some(s)
            } else {
                None
            }
        });
        storage::json(&dir.join(format!("prompts/turn-{n:04}.context.json")),&json!({
            "stage_id":self.trace.stage,"turn":n,"context_receipt_sha256":self.context_digest,
            "system_context":{"declared":p.system_prompt.is_some(),"enabled_by_policy":enabled,"role_field":system_field,
                "applied":applied_hash.is_some(),"applied_sha256":applied_hash,"source_file":p.task.inputs.system_prompt,"provider":p.model.provider,"model":p.model.model_id,
                "placeholder":"literal","policy":policy},"new_stage_prompt":direct,"stage_prompt_sha256":prompt.map(|s|storage::sha(s.as_bytes())),
            "request_sha256":storage::sha(&bytes),"request_file":format!("turn-{n:04}.json")
        })).at(IO)?;
        self.meter.calls += 1;
        self.usage()?;
        self.event(
            "model_request",
            json!({"api":self.adapter.version(),"bytes":bytes.len()}),
        )?;
        self.check_stop()?;
        let packet = self.adapter.send(&body).await.at(Status::ApiError)?;
        storage::atomic(
            &dir.join(format!("responses/turn-{n:04}.body")),
            &packet.body,
        )
        .at(IO)?;
        self.event("model_response",json!({"http_status":packet.status,"bytes":packet.body.len(),"sha256":storage::sha(&packet.body)}))?;
        if packet.credential_redacted {
            self.event(
                "credential_redacted",
                json!({"scope":"response_body","stored_digest":"after_redaction"}),
            )?;
        }
        let decoded = serde_json::from_slice::<Value>(&packet.body);
        if let Ok(raw) = &decoded {
            let (reported, input, output) = adapters::reported_usage(p.model.provider, raw);
            self.meter.record(input, output);
            storage::json(
                &dir.join(format!("responses/turn-{n:04}.usage.json")),
                &json!({"provider_usage":reported,"input_tokens":input,"output_tokens":output}),
            )
            .at(IO)?;
            self.usage()?;
        }
        if !(200..300).contains(&packet.status) {
            let msg = String::from_utf8_lossy(&packet.body).to_lowercase();
            let status = if [
                "context_length_exceeded",
                "context window",
                "prompt is too long",
                "input token count exceeds",
            ]
            .iter()
            .any(|k| msg.contains(k))
            {
                Status::ContextLimit
            } else {
                Status::ApiError
            };
            return Err(Fault::new(
                status,
                format!(
                    "provider HTTP {}; see responses/turn-{n:04}.body",
                    packet.status
                ),
            ));
        }
        let raw = decoded.at(Status::ApiError)?;
        let turn = self.adapter.parse(&raw).at(Status::ApiError)?;

        storage::json(&dir.join(format!("responses/turn-{n:04}.json")),&json!({"model_id":turn.model,"response_id":turn.id,"stop_reason":turn.reason,"provider_usage":turn.usage,"input_tokens":turn.input,"output_tokens":turn.output,"calls":turn.calls})).at(IO)?;
        self.meter.check(l, &p.model, false)?;
        if !turn.accepted {
            return Err(Fault::new(
                Status::InvalidOutput,
                format!("non-completing provider stop: {}", turn.reason),
            ));
        }
        adapters::validate_calls(&turn.calls).at(Status::ApiError)?;
        self.history.push(Message::Reply(raw.clone()));
        Ok((turn, raw))
    }
    pub async fn execute(&mut self) -> Outcome<()> {
        let p = self.package;
        let dynamic = p.protocol.execution.mode == Mode::PlanThenExecute;
        let stages = if dynamic {
            self.plan().await?
        } else {
            protocol::ordered(p, &p.protocol.stages, false).at(Status::InvalidPackage)?
        };
        for stage in &stages {
            let template = if dynamic {
                &stage.prompt
            } else {
                &p.templates[&stage.prompt]
            };
            let text = self
                .begin(&stage.id, template, &stage.inputs, &stage.session)
                .await?;
            let instruction = if stage.completion == Completion::Response {
                if stage.outputs.len() == 1
                    && stage.outputs.values().next() == Some(&DataType::Text)
                {
                    "Return the single text output directly."
                } else {
                    "Return a JSON object keyed by the declared output names."
                }
            } else if stage.terminal {
                "Use finish to submit under the specified output directory."
            } else {
                "Use complete_stage with the named outputs."
            };
            let prompt = format!(
                "{text}\n\n[Harness submission contract]\n{instruction}\nDeclared outputs: {}\nOutput directory: {}\nWorkspace inputs: inputs/specification.md and inputs/references/ (read-only).",
                serde_json::to_string(&stage.outputs).at(IO)?,
                p.task.output.directory
            );
            let prompt = if stage.output_schemas.is_empty() {
                prompt
            } else {
                format!(
                    "{prompt}\nOutput schemas: {}",
                    serde_json::to_string(&stage.output_schemas).at(IO)?
                )
            };
            self.history.push(Message::Prompt(prompt));
            let out = self.stage_loop(stage).await?;
            if !stage.terminal {
                self.persist_outputs(stage, &out).await?;
            }
            for (name, ty) in &stage.outputs {
                self.output_types
                    .insert(format!("stage.{}.{name}", stage.id), *ty);
            }
            self.outputs.insert(stage.id.clone(), out);
            self.end_stage()?;
        }
        Ok(())
    }
    fn end_stage(&mut self) -> Outcome<()> {
        storage::json(
            &self.trace.stage_dir().join("stage_result.json"),
            &json!({"status":"COMPLETED","turns":self.trace.turn}),
        )
        .at(IO)?;
        self.event("stage_ended", json!({"status":"COMPLETED"}))
    }
    async fn plan(&mut self) -> Outcome<Vec<Stage>> {
        let p = self.package;
        let spec = p.protocol.planning.as_ref().unwrap();
        let rendered = self
            .begin(
                "__planning",
                &p.templates[&spec.prompt],
                &spec.inputs,
                &Session::Fresh,
            )
            .await?;
        let dir = self.trace.dir.join("plan");
        for attempt in 0..=spec.max_regenerations {
            self.history.clear();
            self.history.push(Message::Prompt(format!(
                "{rendered}\n\nReturn only a JSON plan conforming to this schema:\n{}",
                protocol::PLAN_SCHEMA
            )));
            let (turn, _) = self.call(&[]).await?;
            storage::atomic(
                &dir.join(format!("attempt-{attempt}.txt")),
                turn.text.as_bytes(),
            )
            .at(IO)?;
            let parsed = if turn.calls.is_empty() {
                protocol::generated(p, &turn.text)
            } else {
                Err(anyhow::anyhow!("planner called a tool"))
            };
            match parsed {
                Ok(stages) => {
                    storage::atomic(&dir.join("generated_plan.json"), turn.text.as_bytes())
                        .at(IO)?;
                    let value = json!({"stages":stages});
                    let bytes = serde_json::to_vec_pretty(&value).at(IO)?;
                    storage::atomic(&dir.join("validated_plan.json"), &bytes).at(IO)?;
                    let verdict = json!({"valid":true,"attempt":attempt,"sha256":storage::sha(&bytes),"generated_sha256":storage::sha(turn.text.as_bytes())});
                    storage::json(&dir.join("validation.json"), &verdict).at(IO)?;
                    storage::json(&self.trace.stage_dir().join("outputs.json"), &value).at(IO)?;
                    let mut event = verdict;
                    event["stages"] = json!(stages.iter().map(|s| &s.id).collect::<Vec<_>>());
                    self.event("plan_fixed", event)?;
                    self.end_stage()?;
                    self.history.clear();
                    return Ok(stages);
                }
                Err(e) => {
                    let reason = e.to_string();
                    let verdict = json!({"valid":false,"attempt":attempt,"reason":reason});
                    storage::json(&dir.join(format!("rejected-{attempt}.json")), &verdict)
                        .at(IO)?;
                    storage::json(&dir.join("validation.json"), &verdict).at(IO)?;
                    self.event("plan_rejected", verdict)?;
                    if attempt == spec.max_regenerations {
                        return Err(Fault::new(Status::InvalidPlan, reason));
                    }
                }
            }
        }
        unreachable!()
    }
    async fn stage_loop(&mut self, s: &Stage) -> Outcome<Data> {
        let p = self.package;
        let defs = tools::available(s, &p.env);
        loop {
            let (turn, _) = self.call(&defs).await?;
            if turn.calls.is_empty() {
                if s.completion == Completion::Explicit {
                    return Err(Fault::new(
                        Status::InvalidOutput,
                        "explicit completion requires a termination tool",
                    ));
                }
                let data = context::response(s, &turn.text, p.env.limits.output_bytes)
                    .at(Status::InvalidOutput)?;
                if s.terminal {
                    self.submit(s, &[], &data).await?;
                    self.reason = "terminal response accepted".into();
                }
                return Ok(data);
            }
            let terminals = turn
                .calls
                .iter()
                .filter(|c| matches!(c.name.as_str(), "finish" | "abandon" | "complete_stage"))
                .count();
            let mut replies = Vec::new();
            let mut finished = None;
            for (i, c) in turn.calls.iter().enumerate() {
                if self.meter.tools >= p.env.limits.tool_calls {
                    return Err(Fault::budget(ReasonCode::ToolCallLimit));
                }
                self.meter.tools += 1;
                let num = self.meter.tools;
                self.event("tool_request", json!({"number":num,"call":c}))?;
                self.check_stop()?;
                let terminal = matches!(c.name.as_str(), "finish" | "abandon" | "complete_stage");
                let enabled = defs.iter().any(|d| d.name == c.name);
                let deadline =
                    tokio::time::Instant::now() + Duration::from_secs(p.env.limits.tool_seconds);
                let mut terminal_error = None;
                let action = if !enabled {
                    Err(anyhow::anyhow!("tool unavailable in this stage"))
                } else if terminal && (terminals != 1 || i + 1 != turn.calls.len()) {
                    Err(anyhow::anyhow!(
                        "only one termination request, last in the response, is accepted"
                    ))
                } else {
                    match tokio::time::timeout_at(
                        deadline,
                        tools::lookup(&c.name)
                            .unwrap()
                            .invoke(&c.args, self.workspace, s, &p.env),
                    )
                    .await
                    {
                        Ok(v) => v,
                        Err(_) => {
                            terminal_error =
                                Some(Fault::new(Status::Timeout, "tool deadline expired"));
                            Err(anyhow::anyhow!("tool deadline expired"))
                        }
                    }
                };
                let (result, error) = match action {
                    Ok(Effect::Result(v)) => (v, false),
                    Ok(Effect::Stage(v)) => {
                        finished = Some(v);
                        (json!({"accepted":true}), false)
                    }
                    Ok(Effect::Finish {
                        outputs,
                        paths,
                        reason,
                    }) => match tokio::time::timeout_at(deadline, self.submit(s, &paths, &outputs))
                        .await
                        .unwrap_or_else(|_| {
                            Err(Fault::new(Status::Timeout, "submission deadline expired"))
                        }) {
                        Ok(()) => {
                            self.reason = reason;
                            finished = Some(outputs);
                            (json!({"accepted":true}), false)
                        }
                        Err(e) => {
                            let reason = e.reason.clone();
                            terminal_error = Some(e);
                            (json!({"error":reason}), true)
                        }
                    },
                    Ok(Effect::Abandon(reason)) => {
                        terminal_error = Some(Fault::new(Status::Abandoned, reason));
                        (json!({"accepted":true}), false)
                    }
                    Err(e) => {
                        let reason = e.to_string();
                        if terminal_error.is_none() && enabled && c.name == "code_exec" {
                            terminal_error = Some(Fault::new(Status::ToolError, &reason));
                        } else if terminal_error.is_none()
                            && enabled
                            && terminal
                            && terminals == 1
                            && i + 1 == turn.calls.len()
                        {
                            terminal_error = Some(Fault::new(Status::InvalidOutput, &reason));
                        }
                        (json!({"error":reason}), true)
                    }
                };
                let reply = ToolReply {
                    call: c.clone(),
                    result,
                    error,
                };
                storage::json(
                    &self.trace.stage_dir().join(format!("tools/{num:04}.json")),
                    &reply,
                )
                .at(IO)?;
                self.event("tool_result",json!({"number":num,"name":c.name,"id":c.id,"error":error,"file":format!("tools/{num:04}.json")}))?;
                self.usage()?;
                if let Some(e) = terminal_error {
                    return Err(e);
                }
                replies.push(reply);
            }
            self.history.push(Message::Results(replies));
            if let Some(out) = finished {
                return Ok(out);
            }
        }
    }
    async fn persist_outputs(&self, s: &Stage, data: &Data) -> Outcome<()> {
        let mut paths = Vec::new();
        for (name, ty) in &s.outputs {
            match ty {
                DataType::File => paths.push(data[name].as_str().unwrap().into()),
                DataType::Files => paths.extend(
                    data[name]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_str().unwrap().to_owned()),
                ),
                _ => (),
            }
        }
        let dir = self.trace.stage_dir();
        if !paths.is_empty() {
            for path in &paths {
                self.workspace
                    .read(path, self.package.env.limits.artifact_bytes)
                    .await
                    .at(Status::InvalidOutput)?;
            }
            let files = self
                .workspace
                .collect_artifacts(&paths, self.package.env.limits.artifact_bytes)
                .await
                .at(Status::InvalidOutput)?;
            let m = storage::publish(&dir.join("files"), &files).at(IO)?;
            storage::json(&dir.join("file_manifest.json"), &m).at(IO)?;
        }
        storage::json(&dir.join("outputs.json"), data).at(IO)
    }
    async fn submit(&mut self, s: &Stage, paths: &[String], data: &Data) -> Outcome<()> {
        let p = self.package;
        let base = package::dir_name(&p.task.output.directory).at(Status::InvalidPackage)?;
        for path in paths {
            storage::relative(path).at(Status::InvalidSubmission)?;
            if path != base && !path.starts_with(&format!("{base}/")) {
                return Err(Fault::new(
                    Status::InvalidSubmission,
                    "submitted path is outside the task output directory",
                ));
            }
        }
        self.event(
            "artifact_collection_started",
            json!({"submitted_paths":paths}),
        )?;
        self.check_stop()?;
        let barrier = self.workspace.seal().await.at(Status::InvalidSubmission)?;
        storage::json(&self.trace.dir.join("collection_barrier.json"), &barrier).at(IO)?;
        self.event("workspace_sealed", barrier)?;
        let files = self
            .workspace
            .collect_artifacts(paths, p.env.limits.artifact_bytes)
            .await
            .at(Status::InvalidSubmission)?;
        let mut result = Files::new();
        for (name, b) in files {
            let n = name
                .strip_prefix(&format!("{base}/"))
                .context("submission must be inside output directory")
                .at(Status::InvalidSubmission)?;
            result.insert(n.to_owned(), b);
        }
        if result.is_empty() {
            if p.task.output.requires_files {
                return Err(Fault::new(
                    Status::InvalidSubmission,
                    "task requires at least one file",
                ));
            }
            let b = serde_json::to_vec_pretty(data).at(IO)?;
            if b.len() > p.env.limits.artifact_bytes {
                return Err(Fault::new(
                    Status::InvalidSubmission,
                    "structured artifact exceeds limit",
                ));
            }
            result.insert("result.json".into(), b);
        }
        if let Some(ext) = &p.task.output.required_extension
            && !result.keys().any(|n| {
                std::path::Path::new(n)
                    .extension()
                    .and_then(|v| v.to_str())
                    .is_some_and(|v| v.eq_ignore_ascii_case(ext))
            })
        {
            return Err(Fault::new(
                Status::InvalidSubmission,
                format!("submission requires at least one .{ext} file"),
            ));
        }
        self.persist_outputs(s, data).await?;
        self.event("artifacts_collected", json!({"count":result.len()}))?;
        self.check_stop()?;
        self.artifacts = storage::publish(&self.trace.dir.join("artifacts"), &result)
            .at(Status::InvalidSubmission)?;
        storage::json(
            &self.trace.dir.join("artifact_manifest.json"),
            &self.artifacts,
        )
        .at(IO)
    }
}
