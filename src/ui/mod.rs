#[macro_use]
mod templates;
pub(crate) mod i18n;
use i18n::{Language, tr};
mod desktop;
mod history;
mod profiles;
use crate::registry::catalog;
use crate::{
    core::{self, RunResult},
    package::{self, Config},
};
use anyhow::Result;
use eframe::egui::{self, Color32, RichText};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

enum Update {
    Event(Value),
    Checked(Result<Value, String>),
    Done(Result<RunResult, String>),
}
pub fn launch(root: PathBuf, config: Option<PathBuf>) -> Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("HEXA")
            .with_inner_size([1160., 800.])
            .with_min_inner_size([780., 540.]),
        ..Default::default()
    };
    eframe::run_native(
        "HEXA",
        opts,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::light());
            #[cfg(windows)]
            if let Some(font) = std::env::var_os("WINDIR").and_then(|w| {
                let folder = PathBuf::from(w).join("Fonts");
                ["malgun.ttf", "gulim.ttc", "batang.ttc"]
                    .iter()
                    .find_map(|f| fs::read(folder.join(f)).ok())
            }) {
                let mut fonts = egui::FontDefinitions::default();
                fonts
                    .font_data
                    .insert("korean".into(), egui::FontData::from_owned(font).into());
                for f in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    fonts.families.entry(f).or_default().push("korean".into());
                }
                cc.egui_ctx.set_fonts(fonts);
            }
            Ok(Box::new(Console::new(root, config)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
struct Console {
    lang: Language,
    desk: desktop::Desktop,
    root: PathBuf,
    path: String,
    cfg: Option<Config>,
    lists: [Vec<String>; 4],
    versions: String,
    label: String,
    repeat: String,
    feedback: String,
    phase: String,
    cleanup: String,
    package_valid: bool,
    preflight_failed: bool,
    tx: mpsc::Sender<Update>,
    rx: mpsc::Receiver<Update>,
    busy: bool,
    token: Option<CancellationToken>,
    closing: bool,
    run: String,
    stage: String,
    turn: u64,
    elapsed: u64,
    tick: Instant,
    usage: Value,
    events: VecDeque<String>,
    result: Option<RunResult>,
}
impl Console {
    fn new(root: PathBuf, config: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let lists = [
            catalog(&root, "tasks", true),
            catalog(&root, "protocols", true),
            catalog(&root, "environments", false),
            catalog(&root, "models", false),
        ];
        let path = config
            .unwrap_or_else(|| PathBuf::from("configs/static.toml"))
            .display()
            .to_string();
        let mut app = Self {
            lang: Language::read(&root).unwrap_or_default(),
            desk: desktop::Desktop::new(),
            root,
            path,
            cfg: None,
            lists,
            versions: String::new(),
            label: String::new(),
            repeat: String::new(),
            feedback: String::new(),
            phase: "Preflight not checked".into(),
            cleanup: String::new(),
            package_valid: false,
            preflight_failed: false,
            tx,
            rx,
            busy: false,
            token: None,
            closing: false,
            run: String::new(),
            stage: String::new(),
            turn: 0,
            elapsed: 0,
            tick: Instant::now(),
            usage: Value::Null,
            events: VecDeque::new(),
            result: None,
        };
        app.load();
        app.suggest();
        app
    }
    fn load(&mut self) {
        match package::config(&self.root.join(&self.path)) {
            Ok(cfg) => {
                self.label = cfg
                    .metadata
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into();
                self.repeat = cfg
                    .metadata
                    .get("repetition")
                    .and_then(Value::as_u64)
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                self.cfg = Some(cfg);
                self.preview();
            }
            Err(e) => {
                self.cfg = None;
                self.package_valid = false;
                self.versions.clear();
                self.phase = "Invalid package".into();
                self.feedback = format!("{e:#}");
            }
        }
    }
    fn preview(&mut self) {
        if !self.busy {
            self.run.clear();
            self.stage.clear();
            self.turn = 0;
            self.elapsed = 0;
            self.cleanup.clear();
            self.events.clear();
            self.usage = Value::Null;
            self.result = None;
            self.desk.recent_tool.clear();
        }
        self.package_valid = false;
        self.preflight_failed = false;
        self.desk.consent = false;
        self.desk.live = false;
        self.desk.summary.clear();
        self.desk.preview_task = None;
        self.desk.selection_hash = None;
        self.desk.stages.clear();
        if let Some(cfg) = self.cfg.clone() {
            match package::load(&self.root, cfg) {
                Ok(p) => {
                    self.package_valid = true;
                    self.desk.selection_hash = Some(p.selection_hash());
                    self.phase = "Preflight not checked".into();
                    self.desk.live = p.model.provider != package::Provider::Mock;
                    self.desk.provider = serde_json::to_value(p.model.provider)
                        .unwrap_or_default()
                        .as_str()
                        .unwrap_or("")
                        .into();
                    let d = crate::registry::details(&self.root, &p.task.id);
                    self.desk.stages = p.protocol.stages.iter().map(|s| s.id.clone()).collect();
                    let fit = crate::context::preflight_size(&p);
                    self.describe(&p);
                    self.desk.preview_task = d.ok();
                    self.feedback.clear();
                    if let Err(e) = fit {
                        self.package_valid = false;
                        self.phase = "Input limit exceeded".into();
                        self.feedback = format!("{e:#}");
                    }
                }
                Err(e) => {
                    self.phase = "Invalid package".into();
                    self.versions.clear();
                    self.feedback = format!("{e:#}");
                }
            }
        }
    }
    fn describe(&mut self, p: &package::Package) {
        self.versions = localized!(
            self.lang,
            Versions,
            p.task.version,
            p.protocol.version,
            p.env.version,
            p.model.version
        );

        let policy = p.protocol.context.system_prompt.unwrap_or_default();
        let credential = if !self.desk.live {
            "not required"
        } else if self.desk.keys.contains_key(&self.desk.provider) {
            "session"
        } else if p
            .model
            .api_key_env
            .as_deref()
            .is_some_and(|k| std::env::var_os(k).is_some())
        {
            "environment"
        } else {
            "missing"
        };
        self.desk.summary = localized!(
            self.lang,
            Budget,
            p.task.display_name.as_deref().unwrap_or(&p.task.id),
            p.task.id,
            desktop::submission(self.lang, &p.task),
            p.model.id,
            p.model.model_id,
            self.lang.text(credential),
            p.env.id,
            self.lang.text(&format!("{:?}", p.env.backend)),
            p.task
                .source
                .get("project")
                .map(String::as_str)
                .unwrap_or(self.lang.text("registry")),
            self.lang
                .text(if policy.planning { "true" } else { "false" }),
            self.lang
                .text(if policy.execution { "true" } else { "false" }),
            p.env.limits.seconds,
            p.env.limits.model_calls,
            p.env.limits.tool_calls,
            p.env
                .limits
                .tokens
                .map_or_else(|| self.lang.text("unlimited").into(), |n| n.to_string()),
            p.env.limits.cost_usd.map_or_else(
                || self.lang.text("no configured cap").into(),
                |n| n.to_string()
            ),
            p.model.max_output_tokens,
            p.model
                .context_window_tokens
                .map_or_else(|| self.lang.text("unconfirmed").into(), |n| n.to_string()),
            p.model
                .max_request_bytes
                .unwrap_or(p.env.limits.context_bytes)
                .min(p.env.limits.context_bytes),
            p.system_prompt.as_ref().map_or(0, String::len).div_ceil(4)
        );
        if p.env.limits.tokens.is_some_and(|budget| {
            p.system_prompt.as_ref().map_or(0, String::len).div_ceil(4) as u64 > budget
        }) {
            self.desk.summary.push('\n');
            self.desk.summary.push_str(self.lang.text("Estimated system input alone exceeds the entire run token budget. Exact token use remains unverified."));
        }
    }
    fn start(&mut self, preflight: bool) {
        let Some(mut cfg) = self.cfg.clone() else {
            return;
        };
        if self.busy || !self.package_valid || (!preflight && self.preflight_failed) {
            return;
        }
        if self.label.is_empty() {
            cfg.metadata.remove("label");
        } else {
            cfg.metadata.insert("label".into(), json!(self.label));
        }
        if self.repeat.is_empty() {
            cfg.metadata.remove("repetition");
        } else if let Ok(n) = self.repeat.parse::<u64>() {
            cfg.metadata.insert("repetition".into(), json!(n));
        } else {
            self.feedback = "Repetition must be a nonnegative integer.".into();
            return;
        }
        if self.desk.live && !preflight && !self.desk.consent {
            self.feedback = "Confirm possible provider charges.".into();
            return;
        }
        if self.desk.project_scope {
            let verification = (|| -> Result<()> {
                let src = self
                    .desk
                    .project
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("Select a research project"))?;
                let d = crate::registry::details(&self.root, &cfg.run.task)?;
                let o = d
                    .origin
                    .ok_or_else(|| anyhow::anyhow!("Choose a registered project task"))?;
                anyhow::ensure!(
                    o.project == src.name && o.allowlist_sha256 == src.hash,
                    "registered origin differs from selected project"
                );
                cfg.metadata
                    .insert("research_project_root".into(), json!(src.identity()));
                cfg.metadata
                    .insert("research_scenario".into(), json!(o.scenario));
                let original = src.draft(
                    &o.scenario,
                    &d.task.id,
                    &d.task.id,
                    d.task.output.required_extension.clone(),
                )?;
                anyhow::ensure!(
                    original
                        .origin
                        .is_some_and(|source| source.files == o.files),
                    "registered file list differs from approved project sources"
                );
                anyhow::ensure!(
                    !self.desk.live
                        || self.desk.class == "Development"
                        || cfg
                            .metadata
                            .get("repetition")
                            .and_then(Value::as_u64)
                            .is_some(),
                    "Pilot/Main requires a repetition number"
                );
                Ok(())
            })();
            if let Err(e) = verification {
                self.feedback = format!("{e:#}");
                return;
            }
        }
        cfg.metadata.insert(
            "experiment_type".into(),
            json!(if self.desk.live && self.desk.project_scope {
                self.desk.class.as_str()
            } else {
                "Development"
            }),
        );
        self.desk.pending = if preflight { None } else { self.experiment() };
        let key = self.desk.keys.get(&self.desk.provider).cloned();
        self.desk.consent = false;
        self.desk.recent_tool.clear();
        cfg.desktop_selection = self.desk.selection_hash.clone();
        self.busy = true;
        self.feedback.clear();
        self.cleanup.clear();
        self.phase = if preflight { "Checking" } else { "Starting" }.into();
        let root = self.root.clone();
        let tx = self.tx.clone();
        let token = CancellationToken::new();
        if !preflight {
            self.token = Some(token.clone());
            self.events.clear();
            self.result = None;
            self.run.clear();
            self.stage.clear();
            self.turn = 0;
            self.usage = Value::Null;
            self.elapsed = 0;
            self.tick = Instant::now();
        }
        std::thread::spawn(move || {
            let result = tokio::runtime::Runtime::new();
            let update = if preflight {
                Update::Checked(
                    (|| -> Result<Value> {
                        let p = package::load(&root, cfg)?;
                        let channel = tx.clone();
                        let sink: core::Observer = Arc::new(move |e| {
                            let _ = channel.send(Update::Event(e));
                        });
                        result?.block_on(core::check_with_key(&root, &p, &sink, key.as_deref()))
                    })()
                    .map_err(|e| format!("{e:#}")),
                )
            } else {
                let channel = tx.clone();
                Update::Done(
                    (|| -> Result<RunResult> {
                        result?.block_on(core::run_with_key(
                            &root,
                            Ok(cfg),
                            token,
                            Arc::new(move |e| {
                                let _ = channel.send(Update::Event(e));
                            }),
                            key.as_deref(),
                        ))
                    })()
                    .map_err(|e| format!("{e:#}")),
                )
            };
            let _ = tx.send(update);
        });
    }
    fn receive(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Update::Checked(r) => {
                    self.busy = false;
                    self.preflight_failed = r.is_err();
                    match r {
                        Ok(v) => {
                            self.phase = "Preflight passed".into();
                            self.feedback = localized!(
                                self.lang,
                                Ready,
                                v["model"].as_str().unwrap_or("model"),
                                v["environment"]["backend"].as_str().unwrap_or("Docker")
                            );
                        }
                        Err(e) => {
                            self.phase = "Preflight failed".into();
                            self.feedback = e;
                        }
                    }
                }
                Update::Done(r) => {
                    self.busy = false;
                    self.token = None;
                    match r {
                        Ok(v) => {
                            self.phase = serde_json::to_value(v.status)
                                .unwrap()
                                .as_str()
                                .unwrap()
                                .into();
                            self.elapsed = v.elapsed_ms;
                            // A preflight/price failure can precede the first streaming usage event.
                            if let Ok(raw) =
                                crate::storage::read_file(&v.directory.join("usage.json"), 65536)
                                && let Ok(summary) = serde_json::from_slice(&raw)
                            {
                                self.usage = summary;
                            }
                            self.feedback = match v.reason_code {
                                Some(c) => {
                                    let code = serde_json::to_value(c).unwrap();
                                    let label = code.as_str().unwrap();
                                    if label == v.reason {
                                        label.to_owned()
                                    } else {
                                        format!("{label} · {}", v.reason)
                                    }
                                }
                                None => v.reason.clone(),
                            };
                            if let Some(index) = self.desk.pending.take() {
                                match index.index(&v.directory) {
                                    Ok(path) => self
                                        .feedback
                                        .push_str(&format!("  |  Index: {}", path.display())),
                                    Err(e) => self.feedback.push_str(&format!(
                                        "  |  Index failed independently: {e:#}"
                                    )),
                                }
                            }
                            self.desk.history.refresh(&self.root);
                            self.result = Some(v);
                            self.suggest();
                        }
                        Err(e) => {
                            self.phase = if self.cleanup == "BLOCKED" {
                                "Run blocked"
                            } else {
                                "Error"
                            }
                            .into();
                            self.feedback = e;
                        }
                    }
                }
                Update::Event(e) => {
                    self.run = e["run_id"].as_str().unwrap_or("").into();
                    self.stage = e["stage"].as_str().unwrap_or("").into();
                    self.turn = e["turn"].as_u64().unwrap_or(0);
                    self.elapsed = e["elapsed_ms"].as_u64().unwrap_or(0);
                    self.tick = Instant::now();
                    if self.token.as_ref().is_some_and(|t| t.is_cancelled()) {
                        self.phase = "Stopping".into();
                    } else {
                        self.phase = "Running".into();
                    }
                    match e["event"].as_str() {
                        Some("previous_cleanup_pending") => {
                            self.cleanup = "Previous run · PENDING".into();
                            self.phase = "Checking previous cleanup".into();
                        }
                        Some("previous_cleanup_blocked") => {
                            self.cleanup = "BLOCKED".into();
                            self.phase = "Run blocked".into();
                        }
                        Some("plan_fixed") => {
                            if let Some(list) = e["detail"]["stages"].as_array() {
                                self.desk.stages = list
                                    .iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect();
                            }
                        }
                        Some("tool_request") | Some("tool_result") => {
                            if let Some(name) = e["detail"]["name"]
                                .as_str()
                                .or_else(|| e["detail"]["call"]["name"].as_str())
                            {
                                self.desk.recent_tool = name.into();
                            }
                        }
                        Some("run_started") => self.cleanup = "NOT_STARTED".into(),
                        Some("preflight") => self.cleanup = "PENDING".into(),
                        Some("cleanup_started") => {
                            self.cleanup = "PENDING".into();
                            self.phase = "Cleaning up".into();
                        }
                        Some("cleanup_state") => {
                            self.cleanup = e["detail"]["state"].as_str().unwrap_or("UNKNOWN").into()
                        }
                        _ => (),
                    }
                    if e["event"] == "usage" {
                        self.usage = e["detail"].clone();
                    } else {
                        let extra = e["detail"]["name"]
                            .as_str()
                            .or_else(|| e["detail"]["call"]["name"].as_str())
                            .unwrap_or("");
                        self.events.push_back(format!(
                            "{:>3}   {:>7.2}s   {:<14}  {}  {}",
                            e["seq"].as_u64().unwrap_or(0),
                            self.elapsed as f64 / 1000.,
                            self.stage,
                            self.lang.text(e["event"].as_str().unwrap_or("")),
                            extra
                        ));
                        if self.events.len() > 300 {
                            self.events.pop_front();
                        }
                    }
                }
            }
        }
    }
    fn metric(&self, ui: &mut egui::Ui, label: &str, key: &str) {
        ui.vertical(|ui| {
            ui.weak(tr(ui, label));
            let text = match self.usage.get(key) {
                Some(v) if v.is_number() => v.to_string(),
                _ => "—".into(),
            };
            ui.label(RichText::new(text).size(19.).strong());
        });
    }
    fn folder(&mut self, path: &Path) {
        #[cfg(windows)]
        let program = "explorer.exe";
        #[cfg(not(windows))]
        let program = "xdg-open";
        let path = path.display().to_string();
        if let Err(e) = std::process::Command::new(program)
            .arg(path.trim_start_matches(r"\\?\"))
            .spawn()
        {
            self.feedback = e.to_string();
        }
    }
}
impl eframe::App for Console {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.lang.install(ctx);
        self.receive();
        if self.busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.busy {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
            if let Some(t) = &self.token {
                t.cancel();
            }
        }
        if self.closing && !self.busy {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let teal = Color32::from_rgb(18, 102, 94);
        egui::TopBottomPanel::top("heading").show(ctx, |ui| {
            ui.add_space(8.);
            ui.horizontal(|ui| {
                ui.heading("HEXA");
                ui.separator();
                ui.label(tr(ui, "Research workspace"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(self.lang.text(&self.phase))
                            .strong()
                            .color(teal),
                    );
                });
            });
            ui.add_space(8.);
        });
        self.navigation(ctx);
        self.overlays(ctx);
        if self.desk.page != 0 {
            self.management(ctx);
            return;
        }
        egui::SidePanel::left("controls")
            .resizable(false)
            .exact_width(288.)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(10.);
                    ui.heading(tr(ui, "Run configuration"));
                    ui.add_space(8.);
                    ui.add_enabled_ui(!self.busy, |ui| {
                        self.scope(ui);
                        ui.collapsing(tr(ui, "Load saved configuration"),|ui|{
                        ui.label(tr(ui, "Configuration file"));
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(208.));
                            if ui.button(tr(ui, "Load")).clicked() {
                                self.load();
                            }
                        });
                        });
                        ui.add_space(6.);
                        let mut changed = false;
                        if let Some(cfg) = &mut self.cfg {
                            let r = &mut cfg.run;
                            for ((label, value), items) in [
                                ("Task", &mut r.task),
                                ("Protocol", &mut r.protocol),
                                ("Environment", &mut r.environment),
                                ("Model", &mut r.model),
                            ]
                            .into_iter()
                            .zip(&self.lists)
                            {
                                ui.label(tr(ui, label));
                                egui::ComboBox::from_id_salt(label)
                                    .selected_text(value.as_str())
                                    .width(261.)
                                    .show_ui(ui, |ui| {
                                        for item in items {
                                            changed |= ui
                                                .selectable_value(value, item.clone(), item)
                                                .changed();
                                        }
                                    });
                                ui.add_space(4.);
                            }
                        }
                        if changed {
                            self.preview();self.suggest();
                        }
                        ui.label(RichText::new(&self.versions).small().weak());
                        ui.add_space(7.);
                        ui.label(tr(ui, "Run label"));
                        ui.add(egui::TextEdit::singleline(&mut self.label).desired_width(258.));
                        ui.label(tr(ui, "Repetition"));
                        ui.add(egui::TextEdit::singleline(&mut self.repeat).desired_width(75.));
                        if ui.small_button(tr(ui, "Suggest label and repetition")).clicked(){self.suggest();}
                        if let Ok(n)=self.repeat.parse() && self.desk.used_repetitions.contains(&n){ui.label(tr(ui, "This repetition already exists in this experiment. Each run has a new UUID."));}
                        self.run_summary(ui);
                        ui.add_space(9.);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    self.package_valid,
                                    egui::Button::new(tr(ui, "Preflight check")),
                                )
                                .clicked()
                            {
                                self.start(true);
                            }
                            if ui
                                .add_enabled(
                                    self.package_valid && !self.preflight_failed && (!self.desk.live || self.desk.consent),
                                    egui::Button::new(
                                        RichText::new(tr(ui, "Start run")).color(Color32::WHITE),
                                    )
                                    .fill(teal),
                                )
                                .clicked()
                            {
                                self.start(false);
                            }
                        });
                    });
                    ui.add_space(4.);
                    if ui
                        .add_enabled(self.token.is_some(), egui::Button::new(tr(ui, "Stop run")))
                        .clicked()
                        && let Some(t) = &self.token
                    {
                        t.cancel();
                        self.phase = "Stopping".into();
                    }
                });
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("monitor")
                .show(ui, |ui| {
                    ui.add_space(10.);
                    ui.heading(tr(ui, "Execution monitor"));
                    ui.add_space(8.);
                    egui::Grid::new("identity")
                        .spacing([18., 5.])
                        .show(ui, |ui| {
                            for (k, v) in [
                                ("Run", self.run.clone()),
                                ("Stage", self.stage.clone()),
                                ("Stage order", self.desk.stages.join(" → ")),
                                ("Recent tool", self.desk.recent_tool.clone()),
                                ("Environment cleanup", self.lang.text(&self.cleanup).to_owned()),
                                (
                                    "Turn",
                                    if self.turn == 0 {
                                        String::new()
                                    } else {
                                        self.turn.to_string()
                                    },
                                ),
                            ] {
                                ui.weak(tr(ui, k));
                                ui.monospace(if v.is_empty() { "—".into() } else { v });
                                ui.end_row();
                            }
                        });
                    ui.add_space(7.);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 18.;
                        for (label, key) in [
                            ("Model calls", "model_calls"),
                            ("Tool calls", "tool_calls"),
                            ("Input tokens", "input_tokens"),
                            ("Output tokens", "output_tokens"),
                            ("Estimated USD", "cost_usd"),
                        ] {
                            self.metric(ui, label, key);
                        }
                        ui.vertical(|ui| {
                            ui.weak(tr(ui, "Elapsed"));
                            let ms = self.elapsed
                                + if self.token.is_some() && !self.run.is_empty() {
                                    self.tick.elapsed().as_millis() as u64
                                } else {
                                    0
                                };
                            ui.label(
                                RichText::new(format!("{:.2}s", ms as f64 / 1000.))
                                    .size(19.)
                                    .strong(),
                            );
                        });
                    });
                    ui.separator();
                    ui.add_space(8.);
                    ui.heading(tr(ui, "Event log"));
                    ui.add_space(5.);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::both()
                            .id_salt("events")
                            .stick_to_bottom(true)
                            .max_height(205.)
                            .min_scrolled_height(124.)
                            .show(ui, |ui| {
                                if self.events.is_empty() {
                                    ui.weak(tr(ui, "Waiting for run events."));
                                }
                                for l in &self.events {
                                    ui.monospace(l);
                                }
                            });
                    });
                    ui.add_space(12.);
                    ui.heading(tr(ui, "Result"));
                    ui.add_space(4.);
                    if !self.feedback.is_empty() {
                        if self.phase == "Preflight passed" {ui.label(&self.feedback);} else {self.lang.notice(ui, &self.feedback, match self.phase.as_str() { "Preflight failed" => "Check the Docker engine, registered image and credential settings.", "Invalid package" | "Input limit exceeded" => "Check the package selection, input files and field values.", _ => "Review the details below." });}
                    }
                    if let Some(r) = self.result.clone() {
                        for f in &r.artifacts {
                            ui.monospace(localized!(self.lang, Bytes, f["path"].as_str().unwrap_or(""),
                                f["bytes"]
                            ));
                        }
                        ui.horizontal(|ui| {
                            let path = r.directory.join("artifacts");
                            if ui
                                .add_enabled(path.is_dir(), egui::Button::new(tr(ui, "Open artifacts")))
                                .clicked()
                            {
                                self.folder(&path);
                            }
                            if ui.button(tr(ui, "Open run record")).clicked() {
                                self.folder(&r.directory);
                            }
                        });
                    }
                });
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_model_after_preview_cannot_enter_a_run() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let tmp = tempfile::tempdir().unwrap();
        for folder in [
            "tasks/inventory",
            "protocols/single",
            "models",
            "environments",
            "configs",
        ] {
            for name in crate::storage::list(root, folder).unwrap() {
                crate::storage::atomic(
                    &tmp.path().join(&name),
                    &fs::read(root.join(name)).unwrap(),
                )
                .unwrap();
            }
        }
        let mut desk = Console::new(tmp.path().to_owned(), Some("configs/single.toml".into()));
        desk.run = "prior synthetic UUID".into();
        desk.usage = json!({"model_calls":5});
        desk.events.push_back("previous".into());
        desk.preview();
        assert!(desk.run.is_empty() && desk.events.is_empty() && desk.usage.is_null());
        let mut c = package::config(&tmp.path().join("configs/single.toml")).unwrap();
        let p = package::load(tmp.path(), c.clone()).unwrap();
        c.desktop_selection = Some(p.selection_hash());
        c.metadata
            .insert("label".into(), json!("permitted label edit"));
        assert!(package::load(tmp.path(), c.clone()).is_ok());
        let f = tmp.path().join("models/mock-single.toml");
        let text = fs::read_to_string(&f).unwrap();
        fs::write(&f, format!("{text}\n# external change\n")).unwrap();
        assert!(
            package::load(tmp.path(), c)
                .err()
                .unwrap()
                .to_string()
                .contains("changed after preview")
        );
    }
    #[test]
    fn final_meter_shows_zero_calls_and_unknown_cost_without_streaming_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut ui = Console::new(dir.path().to_owned(), None);
        let usage = json!({"model_calls":0,"tool_calls":0,"input_tokens":0,"output_tokens":0,"cost_usd":null});
        crate::storage::json(&dir.path().join("usage.json"), &usage).unwrap();
        ui.tx
            .send(Update::Done(Ok(RunResult {
                run_id: "test".into(),
                status: core::Status::BudgetExceeded,
                reason: "COST_UNAVAILABLE".into(),
                reason_code: Some(core::ReasonCode::CostUnavailable),
                elapsed_ms: 1,
                directory: dir.path().to_owned(),
                artifacts: vec![],
            })))
            .unwrap();
        ui.receive();
        assert_eq!(ui.usage, usage);
        assert_eq!(ui.feedback, "COST_UNAVAILABLE");
    }
}
