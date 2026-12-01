#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Agents that launch a program (stdio) get a bridge to the running app instead.
    if std::env::args().skip(1).any(|a| a == "--mcp") {
        riars_desktop::run_mcp_bridge();
        return;
    }
    riars_desktop::run();
}
