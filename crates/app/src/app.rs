//! Application state and actions. Drawing lives in `views.rs`.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use anyhow::Context as _;
use eframe::egui;
use sf6_core::deploy::{default_manifest_path, plan_deploy, ConflictTarget, Deployer, GameUpdate};
use sf6_core::profile::{default_profiles_dir, profile_file_name, DEFAULT_PROFILE};
use sf6_core::reframework::{reframework_status, steam_roots_for, ReframeworkStatus};
use sf6_core::{Category, Config, GameInstall, Mod, ModId, ModLibrary, Profile, Theme};

use crate::worker::{Outcome, PickTarget, Task};

/// Which mods the list shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CategoryFilter {
    #[default]
    All,
    Only(Category),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

pub struct LogLine {
    pub level: LogLevel,
    pub text: String,
}

/// Editable copy of the settings shown in the settings window.
#[derive(Debug, Clone, Default)]
pub struct SettingsDraft {
    pub game_path: String,
    pub steam_root: String,
    pub theme: Theme,
}

impl SettingsDraft {
    fn from_config(config: &Config) -> Self {
        let show = |p: &Option<PathBuf>| {
            p.as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        };
        Self {
            game_path: show(&config.game_path),
            steam_root: show(&config.steam_root),
            theme: config.theme,
        }
    }
}

pub struct ModManagerApp {
    pub config: Config,
    pub config_path: PathBuf,
    pub game: Result<GameInstall, String>,
    pub library: ModLibrary,
    pub manifest_path: PathBuf,
    pub profile: Profile,
    pub profile_path: PathBuf,
    pub mods: Vec<Mod>,
    /// For each mod in a conflict, the other mods involved.
    pub conflicts: HashMap<ModId, BTreeSet<ModId>>,
    /// Number of conflicting targets, with a readable description each.
    pub conflict_lines: Vec<String>,
    pub filter: CategoryFilter,
    pub search: String,
    pub selected: Option<ModId>,
    pub log: Vec<LogLine>,
    pub task: Option<Task>,
    pub game_update: Option<GameUpdate>,
    pub deployed: bool,
    pub reframework: Option<ReframeworkStatus>,
    pub show_settings: bool,
    pub show_reframework: bool,
    pub settings: SettingsDraft,
    pub confirm_remove: Option<ModId>,
}

impl ModManagerApp {
    pub fn new(ctx: &egui::Context) -> anyhow::Result<Self> {
        let config_path = Config::default_path().context("locating config")?;
        let config = Config::load(&config_path).unwrap_or_else(|err| {
            tracing::warn!(%err, "using default config");
            Config::default()
        });
        let library = ModLibrary::new(ModLibrary::default_root().context("locating mod library")?);
        let manifest_path = default_manifest_path().context("locating deploy manifest")?;
        let profile_path = default_profiles_dir()
            .context("locating profiles")?
            .join(profile_file_name(DEFAULT_PROFILE));

        let mut app = Self {
            settings: SettingsDraft::from_config(&config),
            config,
            config_path,
            game: Err("not detected yet".into()),
            library,
            manifest_path,
            profile: Profile::new(DEFAULT_PROFILE),
            profile_path,
            mods: Vec::new(),
            conflicts: HashMap::new(),
            conflict_lines: Vec::new(),
            filter: CategoryFilter::All,
            search: String::new(),
            selected: None,
            log: Vec::new(),
            task: None,
            game_update: None,
            deployed: false,
            reframework: None,
            show_settings: false,
            show_reframework: false,
            confirm_remove: None,
        };
        app.apply_theme(ctx);
        match Profile::load_or_new(&app.profile_path, DEFAULT_PROFILE) {
            Ok(profile) => app.profile = profile,
            Err(err) => app.error(format!("Could not load profile: {err}")),
        }
        app.detect_game();
        app.reload_mods();
        Ok(app)
    }

    // ---- logging -------------------------------------------------------

    pub fn info(&mut self, text: impl Into<String>) {
        self.push_log(LogLevel::Info, text.into());
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.push_log(LogLevel::Warn, text.into());
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.push_log(LogLevel::Error, text.into());
    }

    fn push_log(&mut self, level: LogLevel, text: String) {
        match level {
            LogLevel::Info => tracing::info!("{text}"),
            LogLevel::Warn => tracing::warn!("{text}"),
            LogLevel::Error => tracing::error!("{text}"),
        }
        self.log.push(LogLine { level, text });
    }

    // ---- state refresh -------------------------------------------------

    pub fn apply_theme(&self, ctx: &egui::Context) {
        let preference = match self.config.theme {
            Theme::System => egui::ThemePreference::System,
            Theme::Dark => egui::ThemePreference::Dark,
            Theme::Light => egui::ThemePreference::Light,
        };
        ctx.set_theme(preference);
    }

    pub fn detect_game(&mut self) {
        self.game = sf6_core::detect_game_for_current_user(&self.config).map_err(|e| e.to_string());
        match &self.game {
            Ok(game) => {
                let text = format!("Game found at {}", game.root.display());
                self.info(text);
            }
            Err(err) => {
                let text = format!("Game not found: {err}. Set the path in Settings.");
                self.warn(text);
            }
        }
        self.refresh_deploy_state();
        self.refresh_reframework();
    }

    pub fn refresh_deploy_state(&mut self) {
        self.game_update = None;
        self.deployed = false;
        let Ok(game) = &self.game else { return };
        let deployer = Deployer::new(game, &self.library, self.manifest_path.clone());
        match deployer.manifest() {
            Ok(manifest) => self.deployed = manifest.is_some(),
            Err(err) => {
                self.error(format!("Deploy manifest is unreadable: {err}"));
                return;
            }
        }
        match deployer.check_game_update() {
            Ok(update) => self.game_update = update,
            Err(err) => self.error(format!("Could not check for game updates: {err}")),
        }
    }

    pub fn refresh_reframework(&mut self) {
        self.reframework = match (&self.game, directories::BaseDirs::new()) {
            (Ok(game), Some(dirs)) => {
                let roots = steam_roots_for(self.config.steam_root.as_deref(), dirs.home_dir());
                Some(reframework_status(game, &roots))
            }
            _ => None,
        };
    }

    pub fn reload_mods(&mut self) {
        match self.library.list() {
            Ok(mods) => self.mods = mods,
            Err(err) => self.error(format!("Could not read the mod library: {err}")),
        }
        if self.profile.sync(&self.mods) {
            self.save_profile();
        }
        if let Some(id) = &self.selected {
            if !self.mods.iter().any(|m| &m.id == id) {
                self.selected = None;
            }
        }
        self.refresh_conflicts();
    }

    pub fn refresh_conflicts(&mut self) {
        self.conflicts.clear();
        self.conflict_lines.clear();
        let enabled = self.profile.enabled_mods(&self.mods);
        let plan = match plan_deploy(&self.library, &enabled) {
            Ok(plan) => plan,
            Err(err) => {
                self.error(format!("Could not check conflicts: {err}"));
                return;
            }
        };
        for conflict in &plan.conflicts {
            for id in &conflict.mods {
                let others = self.conflicts.entry(id.clone()).or_default();
                others.extend(conflict.mods.iter().filter(|o| *o != id).cloned());
            }
            let target = match &conflict.target {
                ConflictTarget::PakEntry {
                    path: Some(path), ..
                } => path.clone(),
                ConflictTarget::PakEntry { hash, path: None } => format!("asset {hash}"),
                ConflictTarget::File(path) => path.display().to_string(),
            };
            self.conflict_lines.push(format!(
                "{target}: {} (winner: {})",
                conflict
                    .mods
                    .iter()
                    .map(|m| self.mod_name(m))
                    .collect::<Vec<_>>()
                    .join(", "),
                self.mod_name(conflict.winner())
            ));
        }
    }

    pub fn mod_name(&self, id: &ModId) -> String {
        self.mods
            .iter()
            .find(|m| &m.id == id)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| id.to_string())
    }

    pub fn save_profile(&mut self) {
        if let Err(err) = self.profile.save(&self.profile_path) {
            self.error(format!("Could not save profile: {err}"));
        }
    }

    // ---- user actions --------------------------------------------------

    pub fn set_enabled(&mut self, id: &ModId, enabled: bool) {
        if let Some(entry) = self.profile.entries.iter_mut().find(|e| &e.mod_id == id) {
            entry.enabled = enabled;
        }
        self.save_profile();
        self.refresh_conflicts();
    }

    /// Applies a new load order given as mod ids.
    pub fn reorder(&mut self, order: &[ModId]) {
        let mut entries = Vec::with_capacity(self.profile.entries.len());
        for id in order {
            if let Some(entry) = self.profile.entries.iter().find(|e| &e.mod_id == id) {
                entries.push(entry.clone());
            }
        }
        if entries.len() == self.profile.entries.len() && entries != self.profile.entries {
            self.profile.entries = entries;
            self.save_profile();
            self.refresh_conflicts();
        }
    }

    pub fn remove_mod(&mut self, id: &ModId) {
        let name = self.mod_name(id);
        match self.library.remove(id) {
            Ok(()) => self.info(format!("Removed {name} from the library")),
            Err(err) => self.error(format!("Could not remove {name}: {err}")),
        }
        self.reload_mods();
    }

    pub fn busy(&self) -> bool {
        self.task.is_some()
    }

    pub fn start_deploy(&mut self, ctx: &egui::Context) {
        let Ok(game) = self.game.clone() else { return };
        let mods = self.profile.enabled_mods(&self.mods);
        let library = self.library.clone();
        let manifest = self.manifest_path.clone();
        self.info(format!("Deploying {} enabled mod(s)...", mods.len()));
        self.task = Some(Task::spawn(ctx, "Deploying", move || {
            Outcome::Deployed(
                Deployer::new(&game, &library, manifest)
                    .deploy(&mods)
                    .map_err(|e| e.to_string()),
            )
        }));
    }

    pub fn start_restore(&mut self, ctx: &egui::Context) {
        let Ok(game) = self.game.clone() else { return };
        let library = self.library.clone();
        let manifest = self.manifest_path.clone();
        self.info("Restoring vanilla...");
        self.task = Some(Task::spawn(ctx, "Restoring vanilla", move || {
            Outcome::Restored(
                Deployer::new(&game, &library, manifest)
                    .restore_vanilla()
                    .map_err(|e| e.to_string()),
            )
        }));
    }

    pub fn start_import(&mut self, ctx: &egui::Context, folder: bool) {
        let library = self.library.clone();
        self.task = Some(Task::spawn(ctx, "Importing", move || {
            let picked: Vec<PathBuf> = if folder {
                rfd::FileDialog::new()
                    .set_title("Import mod folder")
                    .pick_folder()
                    .into_iter()
                    .collect()
            } else {
                rfd::FileDialog::new()
                    .set_title("Import mod archives")
                    .add_filter("Mod archives", &["zip", "7z"])
                    .pick_files()
                    .unwrap_or_default()
            };
            Outcome::Imported(
                picked
                    .iter()
                    .map(|path| {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        (name, library.import(path).map_err(|e| e.to_string()))
                    })
                    .collect(),
            )
        }));
    }

    pub fn start_pick(&mut self, ctx: &egui::Context, target: PickTarget) {
        self.task = Some(Task::spawn(ctx, "Choosing folder", move || {
            Outcome::Picked(target, rfd::FileDialog::new().pick_folder())
        }));
    }

    pub fn open_mods_folder(&mut self) {
        let root = self.library.root().to_path_buf();
        if let Err(err) = std::fs::create_dir_all(&root) {
            self.error(format!("Could not create {}: {err}", root.display()));
            return;
        }
        if let Err(err) = std::process::Command::new("xdg-open").arg(&root).spawn() {
            self.error(format!("Could not open {}: {err}", root.display()));
        }
    }

    pub fn save_settings(&mut self, ctx: &egui::Context) {
        let parse = |s: &str| {
            let s = s.trim();
            (!s.is_empty()).then(|| PathBuf::from(s))
        };
        self.config.game_path = parse(&self.settings.game_path);
        self.config.steam_root = parse(&self.settings.steam_root);
        self.config.theme = self.settings.theme;
        match self.config.save(&self.config_path) {
            Ok(()) => self.info("Settings saved"),
            Err(err) => self.error(format!("Could not save settings: {err}")),
        }
        self.apply_theme(ctx);
        self.detect_game();
    }

    /// Handles a finished background task, if any.
    pub fn poll_task(&mut self) {
        let Some(outcome) = self.task.as_ref().and_then(Task::poll) else {
            return;
        };
        self.task = None;
        match outcome {
            Outcome::Deployed(Ok(report)) => {
                if let Some(previous) = &report.previous {
                    self.info(format!(
                        "Removed previous deploy ({} file(s))",
                        previous.removed.len()
                    ));
                }
                match &report.pak_file {
                    Some(pak) => self.info(format!(
                        "Wrote {} asset(s) to {}",
                        report.pak_entries,
                        pak.display()
                    )),
                    None => self.info("No PAK or loose-file mods enabled; no patch PAK written"),
                }
                if report.copied_files > 0 {
                    self.info(format!(
                        "Copied {} REFramework file(s)",
                        report.copied_files
                    ));
                }
                if !report.conflicts.is_empty() {
                    self.warn(format!(
                        "{} conflict(s); later mods in the list win",
                        report.conflicts.len()
                    ));
                }
                if !report.unreachable_patches.is_empty() {
                    self.warn(format!(
                        "Patch PAK number(s) {:?} come after a gap and are not loaded by the game",
                        report.unreachable_patches
                    ));
                }
                self.info("Deploy finished");
            }
            Outcome::Deployed(Err(err)) => self.error(format!("Deploy failed: {err}")),
            Outcome::Restored(Ok(report)) => {
                self.info(format!(
                    "Removed {} file(s) created by this tool",
                    report.undeploy.removed.len()
                ));
                for path in &report.undeploy.modified {
                    self.warn(format!(
                        "Kept {} because it changed since deploy (a game update may have replaced it)",
                        path.display()
                    ));
                }
                if report.suggest_verify {
                    self.warn(
                        "Something looks off. Run Steam's \"Verify integrity of game files\" to be sure the game is vanilla.",
                    );
                } else {
                    self.info("The game is back to vanilla");
                }
            }
            Outcome::Restored(Err(err)) => self.error(format!("Restore failed: {err}")),
            Outcome::Imported(results) => {
                for (source, result) in results {
                    match result {
                        Ok(mods) => {
                            for m in mods {
                                self.info(format!("Imported {} from {source}", m.name));
                            }
                        }
                        Err(err) => self.error(format!("Could not import {source}: {err}")),
                    }
                }
                self.reload_mods();
            }
            Outcome::Picked(target, Some(path)) => {
                let text = path.display().to_string();
                match target {
                    PickTarget::GamePath => self.settings.game_path = text,
                    PickTarget::SteamRoot => self.settings.steam_root = text,
                }
            }
            Outcome::Picked(_, None) => {}
        }
        self.refresh_deploy_state();
    }
}

impl eframe::App for ModManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_task();
        self.draw(ui);
    }
}
