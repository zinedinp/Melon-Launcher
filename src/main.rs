// Release builds on Windows are a GUI program, so no console window opens next to the launcher.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod authlib;
mod catalog;
mod cdn;
mod client_apis;
mod content;
mod download;
mod java_play;
mod java_runtime;
mod lang;
mod launcher;
mod loaders;
mod play;
mod self_update;
mod store;
mod toolchain;
mod ui;
mod web;

fn main() -> anyhow::Result<()> {
    let validation = std::env::args().any(|a| a == "--vulkan-validation");
    launcher::run(validation)
}
