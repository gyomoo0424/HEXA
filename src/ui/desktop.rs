use super::*;
use super::{history::History, profiles::ProfileEditor};
use crate::{
    registry::{self, Details},
    research::{Experiment, Project},
    storage::{self, Files},
};
use anyhow::{Context, ensure};
use std::collections::BTreeMap;

const PAGES: [&str; 7] = [
    "New Run",
    "Tasks",
    "Protocols",
    "Models",
    "Environments",
    "Runs",
    "Settings",
];
#[derive(Default)]
pub(super) struct TaskForm {
    pub id: String,
    name: String,
    description: String,
    user: String,
    system: String,
    refs: Files,
    required: bool,
    ext: String,
    edit: Option<String>,
}
impl TaskForm {
    fn from(d: &Details, copy: bool) -> Self {
        Self {
            id: if copy {
                format!("{}-copy", d.task.id)
            } else {
                d.task.id.clone()
            },
            name: d
                .task
                .display_name
                .clone()
                .unwrap_or_else(|| d.task.id.clone()),
            description: d.task.description.clone().unwrap_or_default(),
            user: d.user.clone(),
            system: d.system.clone().unwrap_or_default(),
            refs: d.refs.clone(),
            required: d.task.output.requires_files,
            ext: d.task.output.required_extension.clone().unwrap_or_default(),
            edit: (!copy).then(|| d.revision.clone()),
        }
    }
    fn references(&mut self, paths: &[PathBuf]) -> Result<()> {
        let mut added = Files::new();
        let mut cap =
            storage::PACKAGE_BYTES.saturating_sub(self.refs.values().map(Vec::len).sum::<usize>());
        for p in paths {
            let n = p
                .file_name()
                .and_then(|s| s.to_str())
                .context("invalid file name")?;
            storage::component(n)?;
            ensure!(
                !self
                    .refs
                    .keys()
                    .chain(added.keys())
                    .any(|k| k.eq_ignore_ascii_case(n)),
                "duplicate reference {n}"
            );
            let b = storage::read_file(p, cap)?;
            cap -= b.len();
            added.insert(n.to_owned(), b);
        }
        self.refs.extend(added);
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Project,
    User,
    System,
    References,
}
struct Picker {
    kind: Pick,
    dir: PathBuf,
    input: String,
    selected: Vec<PathBuf>,
    error: String,
}
#[derive(Default)]
pub(super) struct Desktop {
    pub page: usize,
    pub project: Option<Project>,
    pub project_scope: bool,
    pub class: String,
    pub used_repetitions: std::collections::BTreeSet<u64>,
    pub keys: BTreeMap<String, String>,
    key_provider: String,
    key_input: String,
    project_path: String,
    scenario: String,
    import_ext: String,
    import_id: String,
    pub form: TaskForm,
    task_selection: String,
    pub details: Option<Details>,
    pub preview_task: Option<Details>,
    pub summary: String,
    pub selection_hash: Option<String>,
    pub stages: Vec<String>,
    pub recent_tool: String,
    pub live: bool,
    pub provider: String,
    pub consent: bool,
    pub pending: Option<Experiment>,
    pub note: Notice,
    picker: Option<Picker>,
    pub profiles: ProfileEditor,
    pub history: History,
    pub protocol: String,
    pub raw: Option<(String, String)>,
}
#[derive(Default)]
pub(super) struct Notice {
    text: String,
    error: bool,
}
impl Notice {
    pub(super) fn error(&mut self, text: String) {
        self.text = text;
        self.error = true;
    }
    pub(super) fn message(&mut self, text: String) {
        self.text = text;
        self.error = false;
    }
}
impl Desktop {
    pub(super) fn new() -> Self {
        Self {
            class: "Development".into(),
            ..Default::default()
        }
    }
}
pub(super) fn combo(
    ui: &mut egui::Ui,
    id: &str,
    current: &mut String,
    choices: impl IntoIterator<Item = String>,
) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(if current.is_empty() {
            tr(ui, "Select…")
        } else {
            if id == "run class" {
                tr(ui, current)
            } else {
                current.as_str()
            }
        })
        .width(230.)
        .show_ui(ui, |ui| {
            for s in choices {
                changed |= ui
                    .selectable_value(
                        current,
                        s.clone(),
                        if id == "run class" { tr(ui, &s) } else { &s },
                    )
                    .changed();
            }
        });
    changed
}
pub(super) fn line(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.horizontal(|ui| {
        ui.label(tr(ui, label));
        ui.add(egui::TextEdit::singleline(value).desired_width(310.));
    });
}
fn prompt_info(ui: &mut egui::Ui, name: &str, text: &str, raw: &mut Option<(String, String)>) {
    ui.horizontal(|ui| {
        ui.strong(localized!(
            Language::active(ui),
            TextSize,
            tr(ui, name),
            text.len()
        ));
        if ui.small_button(tr(ui, "View full text")).clicked() {
            *raw = Some((name.into(), text.to_owned()));
        }
    });
    ui.label(text.chars().take(240).collect::<String>());
}
impl Console {
    pub(super) fn refresh(&mut self) {
        self.lists = [
            registry::catalog(&self.root, "tasks", true),
            registry::catalog(&self.root, "protocols", true),
            registry::catalog(&self.root, "environments", false),
            registry::catalog(&self.root, "models", false),
        ];
        if self.desk.project_scope
            && let Some(p) = &self.desk.project
        {
            self.lists[0].retain(|id| {
                registry::details(&self.root, id)
                    .ok()
                    .and_then(|d| d.origin)
                    .is_some_and(|o| o.project == p.name && o.allowlist_sha256 == p.hash)
            });
        }
    }
    fn picker(&mut self, kind: Pick) {
        let dir = self
            .desk
            .project
            .as_ref()
            .map(|p| p.root.clone())
            .unwrap_or_else(|| self.root.clone());
        self.desk.picker = Some(Picker {
            kind,
            input: dir.display().to_string().trim_start_matches(r"\\?\").into(),
            dir,
            selected: vec![],
            error: String::new(),
        });
    }
    fn open_project(&mut self, path: &str) -> Result<()> {
        let project = Project::open(Path::new(path))?;
        self.desk.scenario = project.scenarios.keys().next().cloned().unwrap_or_default();
        self.desk.import_id = self.desk.scenario.clone();
        self.desk.import_ext.clear();
        self.desk.project_path = project
            .root
            .display()
            .to_string()
            .trim_start_matches(r"\\?\")
            .into();
        self.desk.project = Some(project);
        self.desk.project_scope = false;
        self.refresh();
        self.desk.consent = false;
        self.desk
            .note
            .message("Project opened. Choose a scenario to register.".into());
        Ok(())
    }
    fn pick_result(&mut self, kind: Pick, paths: &[PathBuf]) -> Result<()> {
        let p = paths.first().context("choose a file or folder")?;
        match kind {
            Pick::Project => self.open_project(p.to_str().context("invalid path")?)?,
            Pick::User | Pick::System => {
                let text = String::from_utf8(storage::read_file(p, storage::PACKAGE_BYTES)?)?;
                if kind == Pick::User {
                    self.desk.form.user = text
                } else {
                    self.desk.form.system = text
                }
            }
            Pick::References => self.desk.form.references(paths)?,
        }
        Ok(())
    }
    pub(super) fn overlays(&mut self, ctx: &egui::Context) {
        if let Some(mut p) = self.desk.picker.take() {
            let mut finish = None;
            let mut cancel = false;
            egui::Window::new(self.lang.text("Choose files or folder"))
                .collapsible(false)
                .default_width(580.)
                .show(ctx, |ui| {
                    ui.label(tr(ui, "Location or full file path"));
                    ui.text_edit_singleline(&mut p.input);
                    ui.horizontal(|ui| {
                        if ui.button(tr(ui, "Browse location")).clicked() {
                            let d = PathBuf::from(&p.input);
                            if d.is_dir() {
                                p.dir = d;
                                p.error.clear()
                            } else {
                                p.error = "Choose an existing directory.".into()
                            }
                        }
                        if ui.button(tr(ui, "Parent folder")).clicked()
                            && let Some(up) = p.dir.parent()
                        {
                            p.dir = up.into();
                            p.input = p.dir.display().to_string();
                        }
                    });
                    let mut entries = fs::read_dir(&p.dir)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|e| e.path())
                        .filter(|path| storage::plain(path).is_ok())
                        .collect::<Vec<_>>();
                    entries.sort_by_key(|e| {
                        (
                            !e.is_dir(),
                            e.file_name().unwrap_or_default().to_ascii_lowercase(),
                        )
                    });
                    egui::ScrollArea::vertical()
                        .id_salt("picker folders")
                        .max_height(245.)
                        .show(ui, |ui| {
                            for path in entries {
                                let name = path.file_name().unwrap_or_default().to_string_lossy();
                                if path.is_dir() {
                                    if ui.selectable_label(false, format!("[ {name} ]")).clicked() {
                                        p.dir = path.clone();
                                        p.input = path.display().to_string();
                                    }
                                } else if p.kind != Pick::Project
                                    && ui
                                        .selectable_label(p.selected.contains(&path), name.as_ref())
                                        .clicked()
                                {
                                    if p.kind == Pick::References {
                                        if let Some(i) = p.selected.iter().position(|v| v == &path)
                                        {
                                            p.selected.remove(i);
                                        } else {
                                            p.selected.push(path);
                                        }
                                    } else {
                                        p.input = path.display().to_string();
                                        p.selected = vec![path];
                                    }
                                }
                            }
                        });
                    self.lang.notice(
                        ui,
                        &p.error,
                        "Check the project allowlist, file path and access permissions.",
                    );
                    ui.horizontal(|ui| {
                        if ui.button(tr(ui, "Use selection")).clicked() {
                            finish =
                                Some(if p.kind == Pick::References && !p.selected.is_empty() {
                                    p.selected.clone()
                                } else {
                                    vec![PathBuf::from(&p.input)]
                                });
                        }
                        if ui.button(tr(ui, "Cancel")).clicked() {
                            cancel = true;
                        }
                    });
                });
            if let Some(paths) = finish {
                if let Err(e) = self.pick_result(p.kind, &paths) {
                    p.error = format!("{e:#}");
                    self.desk.picker = Some(p);
                }
            } else if !cancel {
                self.desk.picker = Some(p)
            }
        }
        if let Some((name, text)) = &self.desk.raw {
            let mut open = true;
            egui::Window::new(self.lang.text(name))
                .open(&mut open)
                .default_size([690., 480.])
                .show(ctx, |ui| {
                    ui.label(localized!(self.lang, UtfSize, text.len()));
                    egui::ScrollArea::both().show(ui, |ui| {
                        let mut s = text.as_str();
                        ui.add(
                            egui::TextEdit::multiline(&mut s)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(650.),
                        );
                    });
                });
            if !open {
                self.desk.raw = None;
            }
        }
    }
    pub(super) fn navigation(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("navigation").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, title) in PAGES.iter().enumerate() {
                    if ui
                        .selectable_value(&mut self.desk.page, i, tr(ui, title))
                        .changed()
                    {
                        self.desk.note.text.clear();
                        if i == 5 {
                            self.desk.history.refresh(&self.root);
                        }
                        if [3, 4].contains(&i) {
                            self.desk.profiles = Default::default();
                        }
                    }
                }
            });
        });
    }
    pub(super) fn management(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("page", self.desk.page))
                .show(ui, |ui| {
                    ui.heading(tr(ui, PAGES[self.desk.page]));
                    if !self.desk.note.text.is_empty() {
                        if self.desk.note.error {
                            self.lang.notice(
                                ui,
                                &self.desk.note.text,
                                "Check the project allowlist, file path and access permissions.",
                            );
                        } else {
                            ui.label(self.lang.text(&self.desk.note.text));
                        }
                    }
                    ui.add_enabled_ui(!self.busy || self.desk.page == 5, |ui| {
                        match self.desk.page {
                            1 => self.tasks(ui),
                            2 => self.protocols(ui),
                            3 | 4 => self.profiles(ui),
                            5 => self.history(ui),
                            6 => self.settings(ui),
                            _ => {}
                        }
                    });
                });
        });
    }
    fn project_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(tr(ui, "Research project folder"));
            ui.add(egui::TextEdit::singleline(&mut self.desk.project_path).desired_width(320.));
            if ui.button(tr(ui, "Browse…")).clicked() {
                self.picker(Pick::Project);
            }
            if ui.button(tr(ui, "Open project")).clicked() {
                let path = self.desk.project_path.clone();
                if let Err(e) = self.open_project(&path) {
                    self.desk.note.error(format!("{e:#}"));
                }
            }
        });
        if let Some(p) = &self.desk.project {
            ui.label(localized!(self.lang, Project, p.name, p.scenarios.len()));
            ui.monospace(&p.hash);
        }
    }
    fn import_controls(&mut self, ui: &mut egui::Ui) {
        self.project_controls(ui);
        let Some(p) = &self.desk.project else { return };
        if combo(
            ui,
            "scenario",
            &mut self.desk.scenario,
            p.scenarios.keys().cloned(),
        ) {
            self.desk.import_id = self.desk.scenario.clone();
            self.desk.import_ext.clear();
        }
        if let Some(s) = p.scenarios.get(&self.desk.scenario) {
            egui::CollapsingHeader::new(localized!(
                self.lang,
                Approved,
                s.approved_generation_files.len()
            ))
            .show(ui, |ui| {
                for f in &s.approved_generation_files {
                    ui.label(format!(
                        "{} · {} → {} · {} B",
                        f.role, f.path, f.destination, f.bytes
                    ));
                    ui.monospace(&f.sha256);
                }
            });
        }
        line(ui, "Register as Task ID", &mut self.desk.import_id);
        line(ui, "Required output extension", &mut self.desk.import_ext);
        if ui.button(tr(ui, "Verify & register scenario")).clicked() {
            let id = self.desk.import_id.clone();
            let ext = self.desk.import_ext.trim().trim_start_matches('.');
            let result = p
                .draft(
                    &self.desk.scenario,
                    &id,
                    &self.desk.scenario,
                    (!ext.is_empty()).then(|| ext.to_lowercase()),
                )
                .and_then(|d| registry::publish(&self.root, d, None));
            self.register_result(result);
        }
    }
    fn register_result(&mut self, result: Result<Details>) {
        match result {
            Ok(d) => {
                self.desk.task_selection = d.task.id.clone();
                self.desk.note.message(localized!(
                    self.lang,
                    Registered,
                    d.task.id,
                    &d.revision[..12]
                ));
                self.desk.details = Some(d);
                self.desk.form = Default::default();
                self.refresh();
                self.preview();
            }
            Err(e) => self.desk.note.error(format!("{e:#}")),
        }
    }
    fn tasks(&mut self, ui: &mut egui::Ui) {
        ui.collapsing(tr(ui, "Import from research project"), |ui| {
            self.import_controls(ui)
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(tr(ui, "Registered tasks"));
            if combo(
                ui,
                "task browse",
                &mut self.desk.task_selection,
                self.lists[0].clone(),
            ) || self.desk.details.is_none() && !self.desk.task_selection.is_empty()
            {
                match registry::details(&self.root, &self.desk.task_selection) {
                    Ok(d) => self.desk.details = Some(d),
                    Err(e) => {
                        self.desk.details = None;
                        self.desk.note.error(format!("{e:#}"));
                    }
                }
            }
        });
        if let Some(d) = &self.desk.details {
            ui.label(localized!(
                self.lang,
                TaskInfo,
                d.task.id,
                d.task.display_name.as_deref().unwrap_or(&d.task.id),
                d.user.len(),
                d.system.as_ref().map_or(0, String::len),
                d.refs.len(),
                submission(self.lang, &d.task)
            ));
            ui.label(
                d.origin
                    .as_ref()
                    .map(|o| localized!(self.lang, Origin, o.project, o.scenario))
                    .unwrap_or_else(|| self.lang.text("Registry task").into()),
            );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(d.origin.is_none(), egui::Button::new(tr(ui, "Edit task")))
                    .clicked()
                {
                    self.desk.form = TaskForm::from(d, false);
                }
                if ui.button(tr(ui, "Copy as new task")).clicked() {
                    self.desk.form = TaskForm::from(d, true);
                }
                if ui.button(tr(ui, "New task")).clicked() {
                    self.desk.form = TaskForm::default();
                }
            });
        }
        ui.separator();
        ui.strong(if self.desk.form.edit.is_some() {
            tr(ui, "Edit registered task")
        } else {
            tr(ui, "Register a task")
        });
        ui.add_enabled_ui(self.desk.form.edit.is_none(), |ui| {
            line(ui, "Task ID", &mut self.desk.form.id)
        });
        line(ui, "Display name", &mut self.desk.form.name);
        line(ui, "Description", &mut self.desk.form.description);
        ui.horizontal(|ui| {
            ui.label(tr(ui, "User prompt"));
            if ui.button(tr(ui, "Choose prompt file")).clicked() {
                self.picker(Pick::User);
            }
        });
        ui.add(
            egui::TextEdit::multiline(&mut self.desk.form.user)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            ui.label(tr(ui, "System prompt (optional)"));
            if ui.button(tr(ui, "Choose system file")).clicked() {
                self.picker(Pick::System);
            }
        });
        ui.add(
            egui::TextEdit::multiline(&mut self.desk.form.system)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            if ui.button(tr(ui, "Add reference files")).clicked() {
                self.picker(Pick::References);
            }
            ui.weak(tr(ui, "Or drop files here."));
        });
        let dropped = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect::<Vec<_>>()
        });
        if !dropped.is_empty()
            && let Err(e) = self.desk.form.references(&dropped)
        {
            self.desk.note.error(format!("{e:#}"));
        }
        let mut remove = None;
        for (name, b) in &self.desk.form.refs {
            ui.horizontal(|ui| {
                ui.label(localized!(self.lang, RefSize, name, b.len()));
                if ui.small_button(tr(ui, "Remove")).clicked() {
                    remove = Some(name.clone());
                }
            });
        }
        if let Some(n) = remove {
            self.desk.form.refs.remove(&n);
        }
        ui.checkbox(
            &mut self.desk.form.required,
            tr(ui, "Require submitted file"),
        );
        line(ui, "Output extension (optional)", &mut self.desk.form.ext);
        if ui.button(tr(ui, "Save task")).clicked() {
            let f = &self.desk.form;
            let ext = f.ext.trim().trim_start_matches('.');
            let r = registry::manual(
                &f.id,
                &f.name,
                &f.description,
                &f.user,
                (!f.system.is_empty()).then_some(f.system.as_str()),
                &f.refs,
                f.required || !ext.is_empty(),
                (!ext.is_empty()).then(|| ext.to_lowercase()),
            )
            .and_then(|d| registry::publish(&self.root, d, f.edit.as_deref()));
            self.register_result(r);
        }
    }
    fn settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong(tr(ui, "Display language"));
            for (choice, title) in [(Language::Korean, "한국어"), (Language::English, "English")]
            {
                if ui.selectable_label(self.lang == choice, title).clicked() && self.lang != choice
                {
                    match choice.save(&self.root) {
                        Ok(()) => {
                            self.lang = choice;
                            choice.install(ui.ctx());
                            if let Some(cfg) = self.cfg.clone()
                                && let Ok(p) = package::load(&self.root, cfg)
                            {
                                self.describe(&p);
                            }
                            ui.ctx().request_repaint();
                        }
                        Err(e) => self.desk.note.error(e.to_string()),
                    }
                }
            }
        });
        ui.separator();
        self.project_controls(ui);
        ui.separator();
        ui.heading(tr(ui, "Provider credentials"));
        if self.desk.key_provider.is_empty() {
            self.desk.key_provider = "openai".into();
        }
        if combo(
            ui,
            "credential provider",
            &mut self.desk.key_provider,
            ["openai", "anthropic", "gemini"].map(str::to_owned),
        ) {
            self.desk.key_input.clear();
        }
        let p = self.desk.key_provider.clone();
        let env_name = match p.as_str() {
            "openai" => "OPENAI_API_KEY",
            "anthropic" => "ANTHROPIC_API_KEY",
            _ => "GEMINI_API_KEY",
        };
        ui.label(localized!(
            self.lang,
            Credential,
            if self.desk.keys.contains_key(&p) {
                self.lang.text("set")
            } else {
                self.lang.text("empty")
            },
            env_name,
            if std::env::var_os(env_name).is_some() {
                self.lang.text("available")
            } else {
                self.lang.text("not set")
            }
        ));
        ui.add(
            egui::TextEdit::singleline(&mut self.desk.key_input)
                .password(true)
                .hint_text(tr(ui, "API key for this session")),
        );
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.desk.key_input.trim().is_empty(),
                    egui::Button::new(tr(ui, "Set / replace key")),
                )
                .clicked()
            {
                self.desk
                    .keys
                    .insert(p.clone(), std::mem::take(&mut self.desk.key_input));
                self.preview();
                self.desk
                    .note
                    .message("Session key set. Provider authentication untested.".into());
            }
            if ui.button(tr(ui, "Remove session key")).clicked() {
                self.desk.keys.remove(&p);
                self.desk.key_input.clear();
                self.desk.note.message("Session key removed.".into());
                self.preview();
            }
        });
        ui.weak(tr(ui, "The selected provider uses its session key first, then the environment variable named in its model profile. Closing HEXA clears session keys."));
    }
    fn protocols(&mut self, ui: &mut egui::Ui) {
        if self.desk.protocol.is_empty() {
            self.desk.protocol = self.lists[1].first().cloned().unwrap_or_default();
        }
        combo(
            ui,
            "protocol browser",
            &mut self.desk.protocol,
            self.lists[1].clone(),
        );
        let id = &self.desk.protocol;
        let result = (|| -> Result<package::Protocol> {
            let p = storage::checked(&self.root, &format!("protocols/{id}/protocol.toml"))?;
            Ok(toml::from_str(std::str::from_utf8(&storage::read_file(
                &p,
                1024 * 1024,
            )?)?)?)
        })();
        match result {
            Ok(p) => {
                let policy = p.context.system_prompt.unwrap_or_default();
                ui.label(localized!(
                    self.lang,
                    Protocol,
                    p.version,
                    self.lang.text(&format!("{:?}", p.execution.mode)),
                    p.execution.workspace_scope
                ));
                ui.label(localized!(
                    self.lang,
                    Policy,
                    self.lang
                        .text(if policy.planning { "true" } else { "false" }),
                    self.lang
                        .text(if policy.execution { "true" } else { "false" })
                ));
                if let Some(plan) = p.planning {
                    ui.label(localized!(
                        self.lang,
                        Planning,
                        plan.prompt,
                        plan.max_regenerations
                    ));
                }
                for s in p.stages {
                    ui.label(localized!(
                        self.lang,
                        Stage,
                        s.id,
                        self.lang.text(&format!("{:?}", s.session)),
                        self.lang.text(&format!("{:?}", s.completion))
                    ));
                }
                if ui.button(tr(ui, "Use in New Run")).clicked()
                    && let Some(c) = &mut self.cfg
                {
                    c.run.protocol = id.clone();
                    self.desk.page = 0;
                    self.preview();
                    self.suggest();
                }
            }
            Err(e) => {
                self.lang.notice(
                    ui,
                    &e.to_string(),
                    "Check the package selection, input files and field values.",
                );
            }
        }
    }
    pub(super) fn run_summary(&mut self, ui: &mut egui::Ui) {
        ui.collapsing(tr(ui, "Inputs, provenance and budget"), |ui| {
            if ui.button(tr(ui, "Refresh inputs")).clicked() {
                self.preview();
            }
            ui.label(&self.desk.summary);
            if let Some(d) = &self.desk.preview_task {
                prompt_info(ui, "User prompt", &d.user, &mut self.desk.raw);
                if let Some(s) = &d.system {
                    prompt_info(ui, "System prompt", s, &mut self.desk.raw);
                }
                for (n, b) in &d.refs {
                    ui.label(format!("{n} · {} B", b.len()));
                }
            }
        });
        if self.desk.live {
            ui.checkbox(
                &mut self.desk.consent,
                tr(ui, "I accept possible provider charges for this run"),
            );
        }
    }
    pub(super) fn scope(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui
                .selectable_value(&mut self.desk.project_scope, false, tr(ui, "Registry"))
                .changed();
            if self.desk.project.is_some() {
                changed |= ui
                    .selectable_value(
                        &mut self.desk.project_scope,
                        true,
                        tr(ui, "Research project"),
                    )
                    .changed();
            }
        });
        if changed {
            self.refresh();
            if self.desk.project_scope
                && let Some(c) = &mut self.cfg
            {
                c.run.task = self.lists[0].first().cloned().unwrap_or_default();
            }
            self.preview();
            self.suggest();
        }
        if self.desk.project_scope {
            ui.label(tr(ui, "Experiment type"));
            if self.desk.live {
                if combo(
                    ui,
                    "run class",
                    &mut self.desk.class,
                    ["Development", "Pilot", "Main"].map(str::to_owned),
                ) {
                    self.suggest();
                }
            } else {
                ui.label(tr(ui, "Mock runs are recorded as Development."));
            }
        }
    }
    pub(super) fn experiment(&self) -> Option<Experiment> {
        if !self.desk.live
            || !self.desk.project_scope
            || !matches!(self.desk.class.as_str(), "Pilot" | "Main")
        {
            return None;
        }
        let d = self.desk.preview_task.as_ref()?;
        Some(Experiment {
            project: self.desk.project.clone()?,
            scenario: d.origin.as_ref()?.scenario.clone(),
            class: self.desk.class.clone(),
        })
    }
    pub(super) fn suggest(&mut self) {
        if let Some(c) = &self.cfg {
            let r = &c.run;
            self.desk.history.refresh(&self.root);
            self.label = format!("{} · {} · {}", r.task, r.protocol, r.model);
            let project = self
                .desk
                .project
                .as_ref()
                .filter(|_| self.desk.project_scope);
            let root = project.map(Project::identity);
            let origin = self
                .desk
                .preview_task
                .as_ref()
                .and_then(|d| d.origin.as_ref());
            let scope = root.as_deref().zip(origin.map(|o| o.scenario.as_str()));
            let class = if self.desk.live && scope.is_some() {
                self.desk.class.as_str()
            } else {
                "Development"
            };
            let mut used = self.desk.history.repetitions(r, scope, class);
            if let Some(e) = self.experiment() {
                match e.indexed_repetitions(&self.root, r) {
                    Ok(indexed) => used.extend(indexed),
                    Err(error) => {
                        self.feedback = error.to_string();
                        self.repeat.clear();
                        self.desk.used_repetitions.clear();
                        return;
                    }
                }
            }
            self.repeat = used
                .last()
                .copied()
                .unwrap_or(0)
                .checked_add(1)
                .map(|n| n.to_string())
                .unwrap_or_default();
            self.desk.used_repetitions = used;
        }
    }
}
pub(super) fn submission(lang: Language, t: &package::Task) -> String {
    match (&t.output.required_extension, t.output.requires_files) {
        (Some(x), _) => localized!(lang, Submit, x),
        (None, true) => lang.text("Submit one or more files").into(),
        _ => lang.text("File submission optional").into(),
    }
}
