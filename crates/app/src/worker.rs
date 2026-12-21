//! Background tasks, so the UI never blocks on disk work or file dialogs.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use sf6_core::deploy::{DeployReport, VanillaReport};
use sf6_core::Mod;

/// Which settings field a folder picker fills in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickTarget {
    GamePath,
    SteamRoot,
}

/// Result of a finished task.
pub enum Outcome {
    Deployed(Result<DeployReport, String>),
    Restored(Result<VanillaReport, String>),
    /// One entry per picked source: its file name and the import result.
    Imported(Vec<(String, Result<Vec<Mod>, String>)>),
    Picked(PickTarget, Option<PathBuf>),
}

/// A running background task.
pub struct Task {
    pub label: String,
    rx: Receiver<Outcome>,
}

impl Task {
    /// Runs `job` on a new thread and repaints the UI when it finishes.
    pub fn spawn(
        ctx: &eframe::egui::Context,
        label: impl Into<String>,
        job: impl FnOnce() -> Outcome + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let outcome = job();
            // The receiver is gone only if the app is closing.
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
        Self {
            label: label.into(),
            rx,
        }
    }

    /// The outcome, once the task has finished.
    pub fn poll(&self) -> Option<Outcome> {
        match self.rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Outcome::Imported(vec![(
                self.label.clone(),
                Err("background task stopped unexpectedly".into()),
            )])),
        }
    }
}
