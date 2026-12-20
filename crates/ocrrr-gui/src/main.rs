#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

fn main() {
    if let Err(e) = ocrrr_gui::run_native() {
        eprintln!("ocrrr-gui: {e}");
        std::process::exit(1);
    }
}
