#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod agent_code;
mod autocompact;
mod chat;
mod code;
mod compact;
mod config;
mod diff;
mod done_check;
mod goal;
mod goal_check;
mod history;
mod html;
mod learn;
mod llm;
mod mcp;
mod mcp_import;
mod memory;
mod pause;
mod pinned;
mod plan;
mod prefill;
mod prompts;
mod python;
mod questions;
mod recovery;
mod review;
mod speech;
mod subagent;
mod theme;
mod thinking;
mod tool_choice;
mod tools;
mod touched;
mod ui;
mod unfinished;
mod update;
mod usage;
mod web;

fn main() -> eframe::Result<()> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/logo-256.png"
    )))
    .expect("bundled logo is a valid PNG");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("GoodAgent")
            .with_icon(icon)
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "GoodAgent",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
