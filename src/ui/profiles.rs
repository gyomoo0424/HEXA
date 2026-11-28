use super::desktop::{combo, line};
use super::*;
use crate::{registry, storage};
use anyhow::Context;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct ProfileEditor {
    source: String,
    revision: String,
    fields: BTreeMap<String, String>,
    template: Option<toml::Value>,
}
enum Kind {
    Text,
    Integer,
    Decimal,
}
use Kind::*;
const MODEL: &[(&str, &str, Kind)] = &[
    ("id", "Registry ID", Text),
    ("display_name", "Display name", Text),
    ("version", "Profile version", Text),
    ("provider", "Provider", Text),
    ("model_id", "API model identifier", Text),
    ("api_key_env", "Credential environment variable", Text),
    ("max_output_tokens", "Maximum output tokens", Integer),
    ("temperature", "Temperature", Decimal),
    ("reasoning_effort", "OpenAI reasoning effort", Text),
    (
        "context_window_tokens",
        "Confirmed context window (tokens)",
        Integer,
    ),
    (
        "max_request_bytes",
        "Confirmed request limit (bytes)",
        Integer,
    ),
    (
        "pricing.input_usd_per_million",
        "Input USD / million",
        Decimal,
    ),
    (
        "pricing.output_usd_per_million",
        "Output USD / million",
        Decimal,
    ),
    ("pricing.source", "Price source", Text),
    ("pricing.effective_date", "Price date", Text),
    ("script", "Mock replay file", Text),
];
const ENV: &[(&str, &str, Kind)] = &[
    ("id", "Registry ID", Text),
    ("version", "Profile version", Text),
    ("docker.image", "Pinned image and digest", Text),
    ("docker.cpus", "CPUs", Integer),
    ("docker.memory_mb", "Memory (MiB)", Integer),
    ("docker.pids", "Process limit", Integer),
    ("docker.disk_mb", "Workspace (MiB)", Integer),
    ("limits.seconds", "Run time (seconds)", Integer),
    ("limits.tool_seconds", "Tool time (seconds)", Integer),
    ("limits.max_stages", "Maximum stages", Integer),
    ("limits.model_calls", "Model calls", Integer),
    ("limits.tool_calls", "Tool calls", Integer),
    ("limits.tokens", "Run token budget", Integer),
    ("limits.cost_usd", "Run cost budget (USD)", Decimal),
    ("limits.artifact_bytes", "Artifact limit (bytes)", Integer),
    ("limits.context_bytes", "Request limit (bytes)", Integer),
    ("limits.output_bytes", "Response limit (bytes)", Integer),
    ("limits.tool_bytes", "Tool output limit (bytes)", Integer),
    ("limits.plan_bytes", "Plan limit (bytes)", Integer),
];
type Fields = &'static [(&'static str, &'static str, Kind)];
fn fields(group: &str) -> Fields {
    if group == "models" { MODEL } else { ENV }
}
fn field<'a>(v: &'a toml::Value, key: &str) -> Option<&'a toml::Value> {
    let mut v = v;
    for k in key.split('.') {
        v = v.get(k)?;
    }
    Some(v)
}
impl ProfileEditor {
    fn load(&mut self, root: &Path, group: &str, id: &str) -> Result<()> {
        let raw = storage::read_file(
            &storage::checked(root, &format!("{group}/{id}.toml"))?,
            1024 * 1024,
        )?;
        let v: toml::Value =
            toml::from_str(std::str::from_utf8(&raw)?.trim_start_matches('\u{feff}'))?;
        self.fields = fields(group)
            .iter()
            .map(|(k, _, _)| {
                (
                    k.to_string(),
                    field(&v, k)
                        .map(|val| {
                            val.as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| val.to_string())
                        })
                        .unwrap_or_default(),
                )
            })
            .collect();
        self.revision = storage::sha(&raw);
        self.template = Some(v);
        self.source = id.into();
        Ok(())
    }
    fn save(&self, root: &Path, group: &str) -> Result<String> {
        let mut value = self
            .template
            .clone()
            .context("select an existing profile as a starting point")?;
        for (k, label, kind) in fields(group) {
            let v = self.fields[*k].trim();
            let table = value.as_table_mut().context("invalid profile")?;
            let (dest, key) = if let Some((parent, child)) = k.split_once('.') {
                if !table.contains_key(parent) && v.is_empty() {
                    continue;
                }
                (
                    table
                        .entry(parent)
                        .or_insert_with(|| toml::Value::Table(Default::default()))
                        .as_table_mut()
                        .context("invalid profile section")?,
                    child,
                )
            } else {
                (table, *k)
            };
            if v.is_empty() {
                dest.remove(key);
                continue;
            }
            let parsed = match kind {
                Text => toml::Value::String(v.into()),
                Integer => toml::Value::Integer(
                    v.parse()
                        .with_context(|| format!("{label} must be an integer"))?,
                ),
                Decimal => toml::Value::Float(
                    v.parse()
                        .with_context(|| format!("{label} must be a number"))?,
                ),
            };
            dest.insert(key.into(), parsed);
        }
        if value
            .get("pricing")
            .and_then(toml::Value::as_table)
            .is_some_and(|v| v.is_empty())
        {
            value.as_table_mut().unwrap().remove("pricing");
        }
        let id = self.fields["id"].trim();
        registry::save_profile(
            root,
            group,
            id,
            toml::to_string_pretty(&value)?.as_bytes(),
            (id == self.source).then_some(self.revision.as_str()),
        )?;
        Ok(id.into())
    }
}
impl Console {
    pub(super) fn profiles(&mut self, ui: &mut egui::Ui) {
        let model = self.desk.page == 3;
        let (group, ls) = if model {
            ("models", 3)
        } else {
            ("environments", 2)
        };
        let ed = &mut self.desk.profiles;
        let mut selected = ed.source.clone();
        if selected.is_empty() {
            selected = self.lists[ls].first().cloned().unwrap_or_default();
        }
        if (combo(
            ui,
            "profile selection",
            &mut selected,
            self.lists[ls].clone(),
        ) || ed.template.is_none())
            && let Err(e) = ed.load(&self.root, group, &selected)
        {
            self.desk.note.error(format!("{e:#}"));
            return;
        }
        if model {
            ui.weak(tr(
                ui,
                "Prices are estimates. Leave unconfirmed context and price fields empty.",
            ));
        } else if let Some(v) = &ed.template {
            ui.label(localized!(
                self.lang,
                Backend,
                v.get("backend").and_then(|v| v.as_str()).unwrap_or("?")
            ));
            ui.label(tr(ui, "Research libraries and XR compatibility are unverified. Usage is metered after each response."));
        }
        let mut saved = false;
        ui.horizontal(|ui| {
            if ui.button(tr(ui, "Duplicate as new profile")).clicked() {
                ed.fields.insert("id".into(), format!("{}-copy", selected));
            }
            if ui.button(tr(ui, "Save profile")).clicked() {
                match ed.save(&self.root, group) {
                    Ok(id) => {
                        self.desk.note.message(localized!(self.lang, Saved, id));
                        let _ = ed.load(&self.root, group, &id);
                        saved = true;
                        self.lists[ls] = registry::catalog(&self.root, group, false);
                    }
                    Err(e) => self.desk.note.error(format!("{e:#}")),
                }
            }
        });
        for (k, label, _) in fields(group) {
            if k.starts_with("docker.")
                && ed
                    .template
                    .as_ref()
                    .is_some_and(|v| v.get("docker").is_none())
            {
                continue;
            }
            let v = ed.fields.entry(k.to_string()).or_default();
            if *k == "provider" {
                ui.horizontal(|ui| {
                    ui.label(tr(ui, label));
                    combo(
                        ui,
                        "profile provider",
                        v,
                        ["mock", "openai", "anthropic", "gemini"].map(str::to_owned),
                    );
                });
            } else {
                line(ui, label, v);
            }
        }
        if ui.button(tr(ui, "Use saved profile in New Run")).clicked()
            && let Some(c) = &mut self.cfg
        {
            if model {
                c.run.model = ed.source.clone();
            } else {
                c.run.environment = ed.source.clone();
            }
            self.refresh();
            self.desk.page = 0;
            self.preview();
            self.suggest();
        }
        if saved {
            self.preview();
        }
    }
}
