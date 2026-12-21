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
        Box::new(|_cc| Ok(Box::new(ModManagerApp::new()))),
    )
    .map_err(|err| anyhow::anyhow!("failed to start the GUI: {err}"))
}

struct ModManagerApp {
    /// Human-readable result of game detection.
    game_status: String,
}

impl ModManagerApp {
    fn new() -> Self {
        Self {
            game_status: detect_game_status(),
        }
    }
}

fn detect_game_status() -> String {
    let config = match sf6_core::Config::default_path().and_then(|p| sf6_core::Config::load(&p)) {
        Ok(config) => config,
        Err(err) => {
            tracing::warn!(%err, "using default config");
            sf6_core::Config::default()
        }
    };
    match sf6_core::detect_game_for_current_user(&config) {
        Ok(install) => format!(
            "Game found: {} (build {})",
            install.root.display(),
            install.version_hint.as_deref().unwrap_or("unknown")
        ),
        Err(err) => {
            tracing::warn!(%err, "game detection failed");
            format!("Game not found: {err}")
        }
    }
}

impl eframe::App for ModManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(APP_TITLE);
            ui.label(format!(
                "Street Fighter 6 (Steam app {}) mod manager for Linux.",
                sf6_core::SF6_APP_ID
            ));
            ui.separator();
            ui.label(&self.game_status);
        });
    }
}
