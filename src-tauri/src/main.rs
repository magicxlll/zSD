#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().any(|a| a == "--mcp") {
        zsd::run_mcp();
        return;
    }
    zsd::run();
}
