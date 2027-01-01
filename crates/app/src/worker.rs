//! Background tasks, so the UI never blocks on disk work or file dialogs.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use sf6_core::deploy::{DeployReport, VanillaReport};
use sf6_core::reframework::install::{InstallRecord, UninstallReport};
use sf6_core::{Mod, ModId};

/// Result of checking a mod's loose files against the game's own PAKs.
pub struct FileCheck {
    pub loose_files: usize,
    /// Loose files no game PAK has.
    pub missing: Vec<String>,
    /// Whether every game PAK was read; otherwise `missing` proves nothing.
    pub complete: bool,
    /// Game PAKs that could not be read, with the reason.
    pub unreadable: Vec<(String, String)>,
}

/// Which settings field a folder picker fills in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickTarget {
    GamePath,
    SteamRoot,
}

/// Result of a finished task.
pub enum Outcome {
    Deployed(Result<DeployReport, String>),
    /// The vanilla restore, and removing REFramework if this tool installed it.
    Restored(
        Result<VanillaReport, String>,
        Result<UninstallReport, String>,
    ),
    ReframeworkInstalled(Result<InstallRecord, String>),
    ReframeworkRemoved(Result<UninstallReport, String>),
    /// A mod's files checked against the game's own PAKs.
    FilesChecked(ModId, FileCheck),
    /// One entry per picked source: its file name and the import result.
    Imported(Vec<(String, Result<Vec<Mod>, String>)>),
    Picked(PickTarget, Option<PathBuf>),
}

/// Byte progress a task reports: (done, total).
#[derive(Clone)]
pub struct Progress {
    state: Arc<Mutex<Option<(u64, u64)>>>,
    ctx: eframe::egui::Context,
}

impl Progress {
    pub fn set(&self, done: u64, total: u64) {
        if let Ok(mut state) = self.state.lock() {
            *state = Some((done, total));
        }
        self.ctx.request_repaint();
    }
}

/// A running background task.
pub struct Task {
    pub label: String,
    rx: Receiver<Outcome>,
    progress: Arc<Mutex<Option<(u64, u64)>>>,
}

impl Task {
    /// Runs `job` on a new thread and repaints the UI when it finishes.
    pub fn spawn(
        ctx: &eframe::egui::Context,
        label: impl Into<String>,
        job: impl FnOnce() -> Outcome + Send + 'static,
    ) -> Self {
        Self::spawn_with_progress(ctx, label, move |_| job())
    }

    /// Like [`Task::spawn`], with a handle the job reports progress through.
    pub fn spawn_with_progress(
        ctx: &eframe::egui::Context,
        label: impl Into<String>,
        job: impl FnOnce(Progress) -> Outcome + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(None));
        let progress = Progress {
            state: Arc::clone(&state),
            ctx: ctx.clone(),
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let outcome = job(progress);
            // The receiver is gone only if the app is closing.
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
        Self {
            label: label.into(),
            rx,
            progress: state,
        }
    }

    /// Fraction done, when the task reports byte progress.
    pub fn fraction(&self) -> Option<f32> {
        let (done, total) = (*self.progress.lock().ok()?)?;
        (total > 0).then(|| (done as f32 / total as f32).min(1.0))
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
