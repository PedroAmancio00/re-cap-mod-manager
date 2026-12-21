//! GUI entry point for the mod manager.

mod app;
mod views;
mod worker;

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
            .with_app_id("sf6-mod-manager")
            // Fits the Steam Deck screen (1280x800) in Desktop Mode.
            .with_inner_size([1200.0, 740.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            let app = app::ModManagerApp::new(&cc.egui_ctx)?;
            Ok(Box::new(app))
        }),
    )
    .map_err(|err| anyhow::anyhow!("failed to start the GUI: {err}"))
}
