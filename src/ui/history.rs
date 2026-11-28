use super::desktop::combo;
use super::*;
use crate::{package::Selection, storage};
#[derive(Default)]
pub(super) struct History {
    rows: Vec<Row>,
    filter: String,
    selected: String,
    record: Option<Record>,
    file: String,
    artifact: String,
}
struct Row {
    id: String,
    dir: PathBuf,
    ids: Value,
    metadata: Value,
    live: bool,
    time: u64,
    status: String,
}
struct Record {
    dir: PathBuf,
    summary: String,
    raw: Vec<String>,
    artifacts: Vec<String>,
}
fn read(dir: &Path, name: &str) -> Option<Value> {
    let p = storage::checked(dir, name).ok()?;
    serde_json::from_slice(&storage::read_file(&p, storage::PACKAGE_BYTES).ok()?).ok()
}
fn strv(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}
impl History {
    pub(super) fn refresh(&mut self, root: &Path) {
        self.rows.clear();
        for group in ["runs", "test-runs"] {
            let Ok(dir) = storage::checked(root, group) else {
                continue;
            };
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                let d = e.path();
                let id = e.file_name().to_string_lossy().to_string();
                if !id.starts_with("RUN-") || storage::plain(&d).is_err() {
                    continue;
                }
                let m = read(&d, "manifest.json").unwrap_or_default();
                let result = read(&d, "result.json").unwrap_or_default();
                self.rows.push(Row {
                    id,
                    dir: d,
                    live: crate::research::live_manifest(&m),
                    ids: m["selection"]["run"].clone(),
                    metadata: m["selection"]["metadata"].clone(),
                    time: m["start_unix_ms"].as_u64().unwrap_or(0),
                    status: result["status"].as_str().unwrap_or("INCOMPLETE").into(),
                });
            }
        }
        self.rows
            .sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
    }
    pub(super) fn repetitions(
        &self,
        s: &Selection,
        project: Option<(&str, &str)>,
        class: &str,
    ) -> std::collections::BTreeSet<u64> {
        self.rows
            .iter()
            .filter(|r| {
                let scope = match project {
                    Some((root, scenario)) => {
                        r.metadata["research_project_root"] == root
                            && r.metadata["research_scenario"] == scenario
                    }
                    None => {
                        r.metadata["research_project_root"].is_null() && r.ids["task"] == s.task
                    }
                };
                let kind = if r.live {
                    r.metadata["experiment_type"]
                        .as_str()
                        .unwrap_or("Development")
                } else {
                    "Development"
                };
                scope
                    && kind == class
                    && r.ids["protocol"] == s.protocol
                    && r.ids["model"] == s.model
                    && r.ids["environment"] == s.environment
            })
            .filter_map(|r| r.metadata["repetition"].as_u64())
            .collect()
    }
    fn select(&mut self, dir: PathBuf) -> Result<()> {
        let mut summaries = vec![];
        for name in [
            "result.json",
            "usage.json",
            "cleanup.json",
            "environment/cleanup.json",
        ] {
            if let Some(v) = read(&dir, name) {
                summaries.push(format!("{name}\n{}", serde_json::to_string_pretty(&v)?));
            }
        }
        let mut raw = vec![];
        let mut artifacts = vec![];
        for n in storage::list(&dir, "")? {
            if n.starts_with("artifacts/")
                || n.starts_with("partial_artifacts/")
                || n.starts_with("partial-artifacts/")
            {
                artifacts.push(n);
            } else if n.ends_with(".json") || n.ends_with(".jsonl") || n.ends_with(".body") {
                raw.push(n);
            }
        }
        self.file = if raw.iter().any(|x| x == "manifest.json") {
            "manifest.json".into()
        } else {
            raw.first().cloned().unwrap_or_default()
        };
        self.artifact = artifacts.first().cloned().unwrap_or_default();
        self.record = Some(Record {
            dir,
            summary: summaries.join("\n\n"),
            raw,
            artifacts,
        });
        Ok(())
    }
}
impl Console {
    pub(super) fn history(&mut self, ui: &mut egui::Ui) {
        let h = &mut self.desk.history;
        ui.horizontal(|ui| {
            ui.label(tr(ui, "Filter records"));
            ui.text_edit_singleline(&mut h.filter);
            if ui.button(tr(ui, "Refresh records")).clicked() {
                h.refresh(&self.root);
            }
        });
        ui.weak(tr(ui, "Search by UUID, task, protocol, model, environment, label, repetition, UTC Unix milliseconds or status."));
        let q = h.filter.to_lowercase();
        let mut open = None;
        egui::ScrollArea::vertical()
            .id_salt("run rows")
            .max_height(185.)
            .show(ui, |ui| {
                for r in &h.rows {
                    let text = localized!(
                        self.lang,
                        Record,
                        r.id,
                        self.lang.text(&r.status),
                        strv(&r.ids["task"]),
                        strv(&r.ids["protocol"]),
                        strv(&r.ids["model"]),
                        strv(&r.ids["environment"]),
                        strv(&r.metadata["label"]),
                        r.metadata["repetition"],
                        r.time
                    );
                    if q.split_whitespace()
                        .all(|w| text.to_lowercase().contains(w))
                        && ui
                            .selectable_value(&mut h.selected, r.id.clone(), text)
                            .clicked()
                    {
                        open = Some(r.dir.clone());
                    }
                }
            });
        if let Some(dir) = open
            && let Err(e) = h.select(dir)
        {
            self.desk.note.error(format!("{e:#}"));
        }
        let Some(rec) = &h.record else { return };
        let dir = rec.dir.clone();
        ui.separator();
        ui.strong(&h.selected);
        ui.label(tr(ui, "COMPLETED records a structural submission. Artifact quality requires separate evaluation."));
        let mut browse = None;
        ui.horizontal(|ui| {
            if ui.button(tr(ui, "Open Run Folder")).clicked() {
                browse = Some(dir.clone());
            }
            if ui
                .add_enabled(
                    dir.join("artifacts").is_dir(),
                    egui::Button::new(tr(ui, "Open Artifacts Folder")),
                )
                .clicked()
            {
                browse = Some(dir.join("artifacts"));
            }
        });
        ui.horizontal(|ui| {
            combo(ui, "artifacts", &mut h.artifact, rec.artifacts.clone());
            if ui
                .add_enabled(
                    !h.artifact.is_empty(),
                    egui::Button::new(tr(ui, "Open Selected Artifact")),
                )
                .clicked()
            {
                browse = storage::checked(&dir, &h.artifact).ok();
            }
        });
        if ui.button(tr(ui, "View Execution Summary")).clicked() {
            self.desk.raw = Some(("Execution summary".into(), rec.summary.clone()));
        }
        ui.horizontal(|ui| {
            combo(ui, "raw record", &mut h.file, rec.raw.clone());
            if ui.button(tr(ui, "View Raw Execution Data")).clicked() {
                match storage::checked(&dir, &h.file)
                    .and_then(|p| storage::read_file(&p, storage::PACKAGE_BYTES))
                {
                    Ok(b) => {
                        self.desk.raw =
                            Some((h.file.clone(), String::from_utf8_lossy(&b).into_owned()))
                    }
                    Err(e) => self.desk.note.error(format!("{e:#}")),
                }
            }
        });
        if let Some(p) = browse {
            self.folder(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repetition_scope_is_project_scenario_class_protocol_model_environment() {
        let tmp = tempfile::tempdir().unwrap();
        let config =
            package::config(&Path::new(env!("CARGO_MANIFEST_DIR")).join("configs/single.toml"))
                .unwrap();
        let s = config.run;
        for (i, project, scenario, class, protocol, model, environment, transport) in [
            (
                3,
                "A",
                "S",
                "Pilot",
                &*s.protocol,
                &*s.model,
                &*s.environment,
                "provider_https",
            ),
            (
                8,
                "B",
                "S",
                "Pilot",
                &*s.protocol,
                &*s.model,
                &*s.environment,
                "provider_https",
            ),
            (
                9,
                "A",
                "T",
                "Pilot",
                &*s.protocol,
                &*s.model,
                &*s.environment,
                "provider_https",
            ),
            (
                10,
                "A",
                "S",
                "Main",
                &*s.protocol,
                &*s.model,
                &*s.environment,
                "provider_https",
            ),
            (
                11,
                "A",
                "S",
                "Pilot",
                "other",
                &*s.model,
                &*s.environment,
                "provider_https",
            ),
            (
                12,
                "A",
                "S",
                "Pilot",
                &*s.protocol,
                "other",
                &*s.environment,
                "provider_https",
            ),
            (
                13,
                "A",
                "S",
                "Pilot",
                &*s.protocol,
                &*s.model,
                "other",
                "provider_https",
            ),
            (
                14,
                "A",
                "S",
                "Pilot",
                &*s.protocol,
                &*s.model,
                &*s.environment,
                "loopback_http_mock",
            ),
        ] {
            let dir = tmp
                .path()
                .join("runs")
                .join(format!("RUN-{}", uuid::Uuid::new_v4()));
            storage::json(&dir.join("manifest.json"),&json!({"provider":"openai","transport":transport,"model_id":"actual","selection":{"run":{"task":"alias","protocol":protocol,"model":model,"environment":environment},"metadata":{"research_project_root":project,"research_scenario":scenario,"experiment_type":class,"repetition":i}}})).unwrap();
        }
        let mut h = History::default();
        h.refresh(tmp.path());
        for (class, expected) in [("Pilot", 3), ("Main", 10), ("Development", 14)] {
            assert_eq!(
                h.repetitions(&s, Some(("A", "S")), class)
                    .into_iter()
                    .collect::<Vec<_>>(),
                [expected]
            );
        }
    }
}
