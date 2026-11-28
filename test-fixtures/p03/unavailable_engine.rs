// Synthetic CLI used only by negative acceptance trials. Never contacts a daemon.
fn main() {
    if std::env::args().any(|arg|arg=="container") {
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
    eprintln!("P03 fixture: local engine unavailable");
    std::process::exit(1);
}
