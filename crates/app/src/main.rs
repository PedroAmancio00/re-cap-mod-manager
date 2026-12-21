//! GUI entry point for the mod manager.

use eframe::egui;

const APP_TITLE: &str = "RE:CAP Mod Manager";

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("starting {APP_TITLE}");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_TITLE)
            .with_inner_size([1100.0, 700.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(|_cc| Ok(Box::<ModManagerApp>::default())),
    )
    .map_err(|err| anyhow::anyhow!("failed to start the GUI: {err}"))
}

#[derive(Default)]
struct ModManagerApp;

impl eframe::App for ModManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(APP_TITLE);
            ui.label(format!(
                "Street Fighter 6 (Steam app {}) mod manager for Linux.",
                sf6_core::SF6_APP_ID
            ));
        });
    }
}
