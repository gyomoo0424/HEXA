use crate::{core, package, ui};
use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(
    name = "hexa-cli",
    version,
    about = "Execute and inspect declarative LLM task packages"
)]
struct Args {
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Action>,
}
#[derive(Subcommand)]
enum Action {
    Validate(PackageArgs),
    Preflight(PackageArgs),
    Run {
        #[command(flatten)]
        package: PackageArgs,
        #[arg(long)]
        events: bool,
    },
    Inspect {
        directory: PathBuf,
    },
    Gui {
        #[arg(long)]
        config: Option<PathBuf>,
    },
}
#[derive(clap::Args)]
struct PackageArgs {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    task_file: Option<PathBuf>,
    #[arg(long)]
    protocol_file: Option<PathBuf>,
    #[arg(long)]
    environment_file: Option<PathBuf>,
    #[arg(long)]
    model_file: Option<PathBuf>,
}
impl PackageArgs {
    fn resolve(self, root: &Path) -> Result<package::Config> {
        let mut cfg = package::config(&root.join(self.config))?;
        let s = &mut cfg.run;
        for (file, dir, manifest, id) in [
            (self.task_file, "tasks", Some("task.toml"), &mut s.task),
            (
                self.protocol_file,
                "protocols",
                Some("protocol.toml"),
                &mut s.protocol,
            ),
            (
                self.environment_file,
                "environments",
                None,
                &mut s.environment,
            ),
            (self.model_file, "models", None, &mut s.model),
        ] {
            let Some(file) = file else { continue };
            let path = root
                .join(&file)
                .canonicalize()
                .with_context(|| format!("package file {}", file.display()))?;
            let rel = path
                .strip_prefix(root.join(dir))
                .with_context(|| format!("expected a registered file in {dir}"))?;
            let candidate = if let Some(name) = manifest {
                ensure!(
                    rel.components().count() == 2 && rel.file_name().is_some_and(|v| v == name),
                    "expected {dir}/<id>/{name}"
                );
                rel.parent().and_then(Path::file_name)
            } else {
                ensure!(
                    rel.components().count() == 1 && rel.extension().is_some_and(|v| v == "toml"),
                    "expected {dir}/<id>.toml"
                );
                rel.file_stem()
            };
            let name = candidate
                .and_then(|v| v.to_str())
                .context("invalid package id")?;
            crate::storage::id(name)?;
            *id = name.to_owned();
        }
        Ok(cfg)
    }
}
pub fn project_root(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(r) = explicit {
        return core::root_from(r);
    }
    let exe = std::env::current_exe()?;
    if let Some(root) = exe.parent().filter(|p| {
        p.join("VERSION.json").is_file() && p.join("tasks").is_dir() && p.join("protocols").is_dir()
    }) {
        return core::root_from(root);
    }
    for base in [std::env::current_dir()?, exe] {
        for p in base.ancestors() {
            if p.join("tasks").is_dir() && p.join("protocols").is_dir() {
                return core::root_from(p);
            }
        }
    }
    anyhow::bail!("supply --root with the package registry directory")
}
fn print(v: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}
pub fn main_entry() -> Result<bool> {
    let args = Args::parse();
    if let Some(Action::Inspect { directory }) = &args.command {
        print(&core::inspect(directory)?)?;
        return Ok(true);
    }
    let root = project_root(args.root.as_deref())?;
    let path = |p: PathBuf| if p.is_absolute() { p } else { root.join(p) };
    match args.command {
        Some(Action::Validate(input)) => {
            let p = package::load(&root, input.resolve(&root)?)?;
            print(
                &serde_json::json!({"valid":true,"selection":p.config.run,"snapshot_files":p.snapshot.len()}),
            )?;
        }
        Some(Action::Preflight(input)) => {
            let p = package::load(&root, input.resolve(&root)?)?;
            let rt = tokio::runtime::Runtime::new()?;
            let observer: core::Observer = Arc::new(|_| {});
            print(&rt.block_on(core::check_registered_environment(&root, &p, &observer))?)?;
        }
        Some(Action::Run { package, events }) => {
            let cfg = package.resolve(&root);
            let token = CancellationToken::new();
            let stop = token.clone();
            let rt = tokio::runtime::Runtime::new()?;
            let result = rt.block_on(async {
                let watcher = tokio::spawn(async move {
                    if tokio::signal::ctrl_c().await.is_ok() {
                        stop.cancel();
                    }
                });
                let result = core::run(
                    &root,
                    cfg,
                    token,
                    Arc::new(move |e| {
                        if events {
                            eprintln!("{e}");
                        }
                    }),
                )
                .await;
                watcher.abort();
                result
            })?;
            print(&result)?;
            return Ok(result.status == core::Status::Completed);
        }
        Some(Action::Gui { config }) => ui::launch(root.clone(), config.map(path))?,
        None => ui::launch(root, None)?,
        Some(Action::Inspect { .. }) => unreachable!(),
    }
    Ok(true)
}
