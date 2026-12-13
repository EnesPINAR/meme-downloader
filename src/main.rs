#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod downloader;
mod parser;
mod telegram;
mod ui;

use eframe::egui;
use ui::MemeDownloaderApp;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([860.0, 680.0])
            .with_min_inner_size([680.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Meme Downloader",
        options,
        Box::new(|cc| Ok(Box::new(MemeDownloaderApp::new(cc)))),
    )
}
