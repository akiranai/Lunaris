#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let euid = unsafe { libc::geteuid() };
    if let Err(msg) = lunaris_lib::startup_check(euid) {
        eprintln!("{msg}");
        std::process::exit(2);
    }
    // Lunaris itself starts this one, to read Flatpak's list in a process of its own (no window, nothing written).
    if std::env::args().nth(1).as_deref() == Some(lunaris_lib::flatparts::FLAG) {
        std::process::exit(lunaris_lib::flatparts::print());
    }
    if std::env::args().any(|a| a == "--print-sample") {
        lunaris_lib::print_sample();
        return;
    }
    if let Err(msg) = lunaris_lib::paths::Paths::try_from_env() {
        eprintln!("{msg}");
        std::process::exit(2);
    }
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--test-alert") {
        let name = args.get(i + 1).map_or("disk", String::as_str);
        if let Err(e) = lunaris_lib::test_alert_cli(name) {
            eprintln!("{e}");
            std::process::exit(2);
        }
        return;
    }
    let hidden = lunaris_lib::parse_hidden(std::env::args().skip(1));
    lunaris_lib::run(hidden);
}
