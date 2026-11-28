#![cfg_attr(windows, windows_subsystem = "windows")]
fn main() -> anyhow::Result<()> {
    hexa_harness::ui::launch(hexa_harness::cli::project_root(None)?, None)
}
