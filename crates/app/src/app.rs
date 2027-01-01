//! Application state and actions. Drawing lives in `views.rs`.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use anyhow::Context as _;
use eframe::egui;
use sf6_core::deploy::{
    plan_deploy, ConflictTarget, Deployer, GameUpdate, VanillaReport, MANIFEST_FILE,
};
use sf6_core::games::data_root;
use sf6_core::library::MODS_DIR;
use sf6_core::profile::{DEFAULT_PROFILE, PROFILES_DIR};
use sf6_core::reframework::install::{self as ref_install, Channel, InstallRecord, Installer};
use sf6_core::reframework::{reframework_status, steam_roots_for, ReframeworkStatus};
use sf6_core::running::{RunningCheck, RunningGame};
use sf6_core::{
    Category, Config, GameDefinition, GameId, GameInstall, Mod, ModId, ModLibrary, Profile,
    ProfileStore, Theme,
};

use crate::worker::{FileCheck, Outcome, PickTarget, Task};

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

/// A pending profile operation and the name typed for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileDialog {
    New(String),
    Rename(String),
    Duplicate(String),
    Delete,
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
            game_path: show(&config.game(config.active_game).game_path),
            steam_root: show(&config.steam_root),
            theme: config.theme,
        }
    }
}

pub struct ModManagerApp {
    pub config: Config,
    pub config_path: PathBuf,
    /// The game being managed; `game` is where it is installed.
    pub definition: &'static GameDefinition,
    /// The app's data directory; each game has its own part of it.
    data_root: PathBuf,
    pub game: Result<GameInstall, String>,
    pub library: ModLibrary,
    pub manifest_path: PathBuf,
    pub profile: Profile,
    pub profiles: ProfileStore,
    pub profile_names: Vec<String>,
    pub profile_dialog: Option<ProfileDialog>,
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
    /// The last "check files against the game" result: mod and its files
    /// that no game PAK has.
    pub file_check: Option<(ModId, Vec<String>)>,
    /// Set while the managed game is running; game files are then left alone.
    pub game_running: Option<RunningGame>,
    running_check: Option<RunningCheck>,
    last_running_check: Option<std::time::Instant>,
    /// REFramework as installed by this tool, if it was.
    pub reframework_record: Option<InstallRecord>,
    pub reframework_channel: Channel,
    pub show_settings: bool,
    pub show_reframework: bool,
    pub settings: SettingsDraft,
    pub confirm_remove: Option<ModId>,
}

impl ModManagerApp {
    pub fn new(ctx: &egui::Context) -> anyhow::Result<Self> {
        let config_path = Config::default_path().context("locating config")?;
        let data_root = data_root().context("could not determine the user's data directory")?;
        Ok(Self::with_paths(ctx, config_path, data_root))
    }

    fn with_paths(ctx: &egui::Context, config_path: PathBuf, data_root: PathBuf) -> Self {
        let config = Config::load(&config_path).unwrap_or_else(|err| {
            tracing::warn!(%err, "using default config");
            Config::default()
        });
        let definition = config.active_game.definition();
        let data_dir = definition.data_dir_in(&data_root);

        let mut app = Self {
            settings: SettingsDraft::from_config(&config),
            config,
            config_path,
            definition,
            game: Err("not detected yet".into()),
            library: ModLibrary::new(data_dir.join(MODS_DIR), definition),
            manifest_path: data_dir.join(MANIFEST_FILE),
            profile: Profile::new(DEFAULT_PROFILE),
            profiles: ProfileStore::new(data_dir.join(PROFILES_DIR)),
            data_root,
            profile_names: Vec::new(),
            profile_dialog: None,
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
            file_check: None,
            game_running: None,
            running_check: running_check(definition),
            last_running_check: None,
            reframework_record: None,
            reframework_channel: Channel::default(),
            show_settings: false,
            show_reframework: false,
            confirm_remove: None,
        };
        app.apply_theme(ctx);
        app.load_active_profile();
        app.detect_game();
        app.reload_mods();
        app
    }

    /// Switches to managing another game. Only this app's view changes;
    /// nothing in either game's folder is touched.
    pub fn switch_game(&mut self, id: GameId) {
        if id == self.definition.id || self.busy() {
            return;
        }
        let definition = id.definition();
        self.save_profile();

        self.config.active_game = id;
        self.save_config();
        self.settings = SettingsDraft::from_config(&self.config);

        let data_dir = definition.data_dir_in(&self.data_root);
        self.definition = definition;
        self.library = ModLibrary::new(data_dir.join(MODS_DIR), definition);
        self.manifest_path = data_dir.join(MANIFEST_FILE);
        self.profiles = ProfileStore::new(data_dir.join(PROFILES_DIR));
        self.profile = Profile::new(DEFAULT_PROFILE);
        self.profile_dialog = None;
        self.mods.clear();
        self.filter = CategoryFilter::All;
        self.search.clear();
        self.selected = None;
        self.confirm_remove = None;
        self.file_check = None;
        self.reframework_channel = Channel::default();
        // Check at the next frame whether the new game is running.
        self.game_running = None;
        self.running_check = running_check(definition);
        self.last_running_check = None;

        self.info(format!("Now managing {}", definition.name));
        self.load_active_profile();
        self.detect_game();
        self.reload_mods();
    }

    fn save_config(&mut self) {
        if let Err(err) = self.config.save(&self.config_path) {
            self.error(format!("Could not save settings: {err}"));
        }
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
        self.game = sf6_core::detect_game_for_current_user(self.definition, &self.config)
            .map_err(|e| e.to_string());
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
        self.reframework_record = match self.reframework_installer() {
            Some(installer) => match installer.record() {
                Ok(record) => record,
                Err(err) => {
                    self.warn(format!(
                        "Could not read the REFramework install record: {err}"
                    ));
                    None
                }
            },
            None => None,
        };
        if let Some(record) = &self.reframework_record {
            self.reframework_channel = record.channel;
        }
    }

    /// Puts a plain-text report of the game folder and last deploy on the
    /// clipboard, and also writes it to the log file output.
    pub fn copy_diagnostics(&mut self, ctx: &egui::Context) {
        let Ok(game) = self.game.clone() else {
            self.warn("Locate the game first");
            return;
        };
        let manifest = Deployer::new(&game, &self.library, self.manifest_path.clone())
            .manifest()
            .ok()
            .flatten();
        let text = sf6_core::diagnostics::report(&game, manifest.as_ref(), &self.mods);
        tracing::info!("diagnostics:\n{text}");
        ctx.copy_text(text);
        self.info("Diagnostics copied to the clipboard");
    }

    fn reframework_installer(&self) -> Option<Installer> {
        let game = self.game.as_ref().ok()?;
        Some(Installer::new(
            game,
            self.definition.data_dir_in(&self.data_root),
        ))
    }

    /// Downloads the latest REFramework of the chosen channel from GitHub and
    /// installs it. This is the only place the app uses the network.
    pub fn start_reframework_install(&mut self, ctx: &egui::Context) {
        if self.refuse_while_running("install REFramework") {
            return;
        }
        let Some(installer) = self.reframework_installer() else {
            return;
        };
        let definition = self.definition;
        let channel = self.reframework_channel;
        self.info(format!(
            "Downloading the latest {} REFramework from github.com/{}...",
            channel.label().to_lowercase(),
            channel.repository()
        ));
        self.task = Some(Task::spawn_with_progress(
            ctx,
            "Downloading REFramework",
            move |progress| {
                let result = (|| {
                    let agent = ref_install::http_agent();
                    let release = ref_install::fetch_latest(
                        &agent,
                        ref_install::GITHUB_API,
                        definition,
                        channel,
                    )?;
                    let archive = ref_install::download(&agent, &release, &mut |done, total| {
                        progress.set(done, total)
                    })?;
                    let dll = ref_install::extract_dll(&archive)?;
                    installer.install(&release, &dll)
                })();
                Outcome::ReframeworkInstalled(result.map_err(|e| e.to_string()))
            },
        ));
    }

    pub fn start_reframework_uninstall(&mut self, ctx: &egui::Context) {
        if self.refuse_while_running("remove REFramework") {
            return;
        }
        let Some(installer) = self.reframework_installer() else {
            return;
        };
        self.task = Some(Task::spawn(ctx, "Removing REFramework", move || {
            Outcome::ReframeworkRemoved(installer.uninstall().map_err(|e| e.to_string()))
        }));
    }

    fn log_restore(&mut self, restored: Result<VanillaReport, String>) {
        let report = match restored {
            Ok(report) => report,
            Err(err) => return self.error(format!("Restore failed: {err}")),
        };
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

    fn log_reframework_removal(&mut self, report: &ref_install::UninstallReport) {
        if report.removed {
            self.info("Removed REFramework (dinput8.dll)");
        }
        if report.kept_modified {
            self.warn("Kept dinput8.dll because it changed after this tool installed it");
        }
        if report.restored_backup {
            self.info("Put back the dinput8.dll that was there before");
        }
        if let Some(path) = &report.backup_left {
            self.warn(format!(
                "The dinput8.dll that was there before is saved at {}",
                path.display()
            ));
        }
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
        if let Err(err) = self.profiles.save(&self.profile) {
            self.error(format!("Could not save profile: {err}"));
        }
    }

    fn refresh_profile_names(&mut self) {
        match self.profiles.list() {
            Ok(list) => self.profile_names = list.into_iter().map(|p| p.name).collect(),
            Err(err) => self.error(format!("Could not list profiles: {err}")),
        }
    }

    /// Loads the profile named in the config, falling back to the first one.
    fn load_active_profile(&mut self) {
        self.refresh_profile_names();
        let wanted = self
            .config
            .game(self.definition.id)
            .active_profile
            .filter(|name| self.profile_names.contains(name))
            .or_else(|| self.profile_names.first().cloned())
            .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
        match self.profiles.load(&wanted) {
            Ok(profile) => self.profile = profile,
            Err(err) => self.error(format!("Could not load profile {wanted}: {err}")),
        }
    }

    fn remember_active_profile(&mut self) {
        self.config.game_mut(self.definition.id).active_profile = Some(self.profile.name.clone());
        self.save_config();
    }

    /// Switches profile; if mods are deployed, redeploys with the new set.
    pub fn switch_profile(&mut self, ctx: &egui::Context, name: &str) {
        if name == self.profile.name || self.busy() || self.refuse_while_running("switch profiles")
        {
            return;
        }
        self.save_profile();
        self.activate_profile(ctx, name);
    }

    /// Loads `name` without saving the current profile first.
    fn activate_profile(&mut self, ctx: &egui::Context, name: &str) {
        let profile = match self.profiles.load(name) {
            Ok(profile) => profile,
            Err(err) => {
                self.error(format!("Could not load profile {name}: {err}"));
                return;
            }
        };
        self.profile = profile;
        if self.profile.sync(&self.mods) {
            self.save_profile();
        }
        self.remember_active_profile();
        self.refresh_conflicts();
        self.info(format!("Switched to profile \"{name}\""));

        if self.deployed && self.game.is_ok() {
            if self.profile.enabled_mods(&self.mods).is_empty() {
                self.start_restore(ctx);
            } else {
                self.start_deploy(ctx);
            }
        }
    }

    /// Runs the confirmed profile dialog.
    pub fn apply_profile_dialog(&mut self, ctx: &egui::Context, dialog: ProfileDialog) {
        // Everything but a rename switches profile, which may redeploy.
        if !matches!(dialog, ProfileDialog::Rename(_))
            && self.refuse_while_running("change profiles")
        {
            return;
        }
        let current = self.profile.name.clone();
        let result = match &dialog {
            ProfileDialog::New(name) => self.profiles.create(name).map(|p| Some(p.name)),
            ProfileDialog::Duplicate(name) => {
                self.save_profile();
                self.profiles
                    .duplicate(&current, name)
                    .map(|p| Some(p.name))
            }
            ProfileDialog::Rename(name) => {
                self.save_profile();
                self.profiles.rename(&current, name).map(|p| {
                    self.profile.name = p.name;
                    None
                })
            }
            ProfileDialog::Delete => self.profiles.delete(&current).map(|()| None),
        };
        match result {
            Ok(switch_to) => {
                self.refresh_profile_names();
                match dialog {
                    ProfileDialog::Rename(_) => {
                        self.remember_active_profile();
                        self.info(format!("Renamed profile to \"{}\"", self.profile.name));
                    }
                    ProfileDialog::Delete => {
                        self.info(format!("Deleted profile \"{current}\""));
                        // The current profile is gone, so it must not be saved again.
                        let first = self.profile_names.first().cloned().unwrap_or_default();
                        self.activate_profile(ctx, &first);
                    }
                    _ => {
                        if let Some(name) = switch_to {
                            self.switch_profile(ctx, &name);
                        }
                    }
                }
            }
            Err(err) => self.error(format!("Profile action failed: {err}")),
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

    /// Turns one option of a mod on or off. Turning a variant on turns off
    /// the variants it replaces.
    pub fn set_option(&mut self, id: &ModId, option: &str, on: bool) {
        let Some(m) = self.mods.iter().find(|m| &m.id == id).cloned() else {
            return;
        };
        self.profile.set_option(&m, option, on);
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

    /// Whether actions that write to the game folder are allowed now.
    pub fn can_change_game(&self) -> bool {
        !self.busy() && self.game.is_ok() && self.game_running.is_none()
    }

    /// Re-checks every two seconds whether the game is running.
    pub fn poll_game_running(&mut self, ctx: &egui::Context) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(2);
        let due = self.last_running_check.is_none_or(|t| t.elapsed() >= EVERY);
        if due {
            self.last_running_check = Some(std::time::Instant::now());
            let now = self.running_check.as_ref().and_then(RunningCheck::detect);
            if now.is_some() != self.game_running.is_some() {
                if now.is_some() {
                    self.warn(format!(
                        "{} is running: deploy, restore and REFramework changes are paused",
                        self.definition.name
                    ));
                } else {
                    self.info(format!("{} closed", self.definition.name));
                }
            }
            self.game_running = now;
        }
        ctx.request_repaint_after(EVERY);
    }

    /// Logs and returns true when the game is running, so the caller stops.
    fn refuse_while_running(&mut self, action: &str) -> bool {
        if self.game_running.is_some() {
            self.warn(format!(
                "Close {} first: cannot {action} while it is running",
                self.definition.name
            ));
            return true;
        }
        false
    }

    pub fn start_deploy(&mut self, ctx: &egui::Context) {
        if self.refuse_while_running("deploy") {
            return;
        }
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

    /// Leaves one file of a mod out of deploys, or puts it back.
    pub fn set_file_excluded(&mut self, id: &ModId, option: &str, file: &str, excluded: bool) {
        self.profile.set_file_excluded(id, option, file, excluded);
        self.save_profile();
        self.refresh_conflicts();
    }

    /// Excludes or includes every file of a mod that matches `pick`.
    pub fn set_files_excluded_where(
        &mut self,
        id: &ModId,
        pick: impl Fn(&str) -> bool,
        excluded: bool,
    ) {
        let Some(m) = self.mods.iter().find(|m| &m.id == id).cloned() else {
            return;
        };
        for option in &m.options {
            for file in option.files.iter().filter(|f| pick(&f.0)) {
                self.profile
                    .set_file_excluded(id, &option.id, &file.0, excluded);
            }
        }
        self.save_profile();
        self.refresh_conflicts();
    }

    /// Checks a mod's loose files against the game's own PAKs in the
    /// background. Reads only.
    pub fn start_file_check(&mut self, ctx: &egui::Context, id: &ModId) {
        let Ok(game) = self.game.clone() else { return };
        let Some(m) = self.mods.iter().find(|m| &m.id == id).cloned() else {
            return;
        };
        let ours: Vec<PathBuf> = Deployer::new(&game, &self.library, self.manifest_path.clone())
            .manifest()
            .ok()
            .flatten()
            .map(|manifest| manifest.created_files.into_iter().map(|f| f.path).collect())
            .unwrap_or_default();
        self.task = Some(Task::spawn(
            ctx,
            "Checking files against the game",
            move || {
                let index = sf6_core::diagnostics::GameIndex::load(&game, &ours);
                let check = FileCheck {
                    loose_files: m
                        .options
                        .iter()
                        .flat_map(|o| &o.files)
                        .filter(|f| f.0.starts_with("natives/"))
                        .count(),
                    missing: index.missing_files(&m),
                    complete: index.is_complete(),
                    unreadable: index.unreadable.clone(),
                };
                Outcome::FilesChecked(m.id.clone(), check)
            },
        ));
    }

    /// Deploys one mod by itself (with its enabled options), to find out
    /// whether it is the one that breaks the game. The profile is unchanged;
    /// a normal Deploy puts the full set back.
    pub fn start_deploy_only(&mut self, ctx: &egui::Context, id: &ModId) {
        if self.refuse_while_running("deploy") {
            return;
        }
        let Ok(game) = self.game.clone() else { return };
        let Some(m) = self.mods.iter().find(|m| &m.id == id) else {
            return;
        };
        let Some(only) = self.profile.narrow(m) else {
            self.warn("Nothing to deploy: every option or file of this mod is turned off");
            return;
        };
        let library = self.library.clone();
        let manifest = self.manifest_path.clone();
        self.info(format!(
            "Deploying only \"{}\" to test it. Press Deploy to go back to the full profile.",
            only.name
        ));
        self.task = Some(Task::spawn(ctx, "Deploying", move || {
            Outcome::Deployed(
                Deployer::new(&game, &library, manifest)
                    .deploy(&[only])
                    .map_err(|e| e.to_string()),
            )
        }));
    }

    /// Warns about deployed mods that ship UI layout files, the usual cause
    /// of a game that hangs after an update.
    fn warn_about_ui_layouts(&mut self, deployed: &[ModId]) {
        let risky: Vec<String> = self
            .mods
            .iter()
            .filter(|m| deployed.contains(&m.id) && m.ui_layout_files() > 0)
            .map(
                |m| match sf6_core::library::nexus_upload_date(&m.source_archive) {
                    Some(date) => format!("{} (uploaded {date})", m.name),
                    None => m.name.clone(),
                },
            )
            .collect();
        if !risky.is_empty() {
            self.warn(format!(
                "These mods replace UI layout files, which often break after game updates: {}. \
                 If the game hangs, use \"Deploy only this mod\" to test each one.",
                risky.join(", ")
            ));
        }
    }

    pub fn start_restore(&mut self, ctx: &egui::Context) {
        if self.refuse_while_running("restore vanilla") {
            return;
        }
        let Ok(game) = self.game.clone() else { return };
        let library = self.library.clone();
        let manifest = self.manifest_path.clone();
        self.info("Restoring vanilla...");
        let installer = self.reframework_installer();
        self.task = Some(Task::spawn(ctx, "Restoring vanilla", move || {
            let restored = Deployer::new(&game, &library, manifest)
                .restore_vanilla()
                .map_err(|e| e.to_string());
            // REFramework counts as something this tool created.
            let reframework = match installer {
                Some(installer) => installer.uninstall().map_err(|e| e.to_string()),
                None => Ok(Default::default()),
            };
            Outcome::Restored(restored, reframework)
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
                    .add_filter("Mod archives", &["zip", "7z", "rar"])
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
        self.config.game_mut(self.definition.id).game_path = parse(&self.settings.game_path);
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
                self.warn_about_ui_layouts(&report.mods);
                if !report.unreachable_patches.is_empty() {
                    self.warn(format!(
                        "Patch PAK number(s) {:?} come after a gap and are not loaded by the game",
                        report.unreachable_patches
                    ));
                }
                self.info("Deploy finished");
            }
            Outcome::Deployed(Err(err)) => self.error(format!("Deploy failed: {err}")),
            Outcome::Restored(restored, reframework) => {
                match reframework {
                    Ok(report) => self.log_reframework_removal(&report),
                    Err(err) => self.error(format!("Could not remove REFramework: {err}")),
                }
                self.refresh_reframework();
                self.log_restore(restored);
            }
            Outcome::ReframeworkInstalled(Ok(record)) => {
                self.info(format!(
                    "Installed REFramework {} ({}) into the game folder",
                    record.tag, record.asset_name
                ));
                if record.backed_up {
                    self.info("The previous dinput8.dll was backed up and comes back on uninstall");
                }
                self.refresh_reframework();
            }
            Outcome::ReframeworkInstalled(Err(err)) => {
                self.error(format!("REFramework install failed: {err}"));
                self.refresh_reframework();
            }
            Outcome::ReframeworkRemoved(Ok(report)) => {
                self.log_reframework_removal(&report);
                self.refresh_reframework();
            }
            Outcome::ReframeworkRemoved(Err(err)) => {
                self.error(format!("Could not remove REFramework: {err}"));
            }
            Outcome::FilesChecked(id, check) => {
                for (name, err) in &check.unreadable {
                    self.warn(format!("Could not read {name}: {err}"));
                }
                if !check.complete {
                    // A file could be in a PAK that was not read, so nothing
                    // can be called missing.
                    self.warn("Not every game PAK could be read, so the files were not checked");
                    self.file_check = None;
                    self.refresh_deploy_state();
                    return;
                }
                if check.missing.is_empty() {
                    self.info(format!(
                        "All {} loose file(s) of {} exist in the game",
                        check.loose_files,
                        self.mod_name(&id)
                    ));
                } else {
                    self.warn(format!(
                        "{} of {} loose file(s) of {} do not exist in the game (made for \
                         another game version, or a wrong path). They are marked in the file list.",
                        check.missing.len(),
                        check.loose_files,
                        self.mod_name(&id)
                    ));
                }
                self.file_check = Some((id, check.missing));
            }
            Outcome::Imported(results) => {
                for (source, result) in results {
                    match result {
                        Ok(mods) => {
                            for m in mods {
                                if m.has_options() {
                                    self.info(format!(
                                        "Imported {} ({} options) from {source}",
                                        m.name,
                                        m.options.len()
                                    ));
                                } else {
                                    self.info(format!("Imported {} from {source}", m.name));
                                }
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

fn running_check(game: &'static GameDefinition) -> Option<RunningCheck> {
    directories::BaseDirs::new().map(|dirs| RunningCheck::system(game, dirs.home_dir()))
}

impl eframe::App for ModManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_task();
        let ctx = ui.ctx().clone();
        self.poll_game_running(&ctx);
        self.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    /// A Steam root with both games installed.
    fn fake_steam(root: &Path) {
        let steamapps = root.join("steamapps");
        for id in GameId::ALL {
            let game = id.definition();
            let dir = steamapps.join("common").join(game.name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(game.executable), b"").unwrap();
            fs::write(
                steamapps.join(format!("appmanifest_{}.acf", game.steam_app_id)),
                format!(
                    r#""AppState" {{ "appid" "{}" "installdir" "{}" "buildid" "1" }}"#,
                    game.steam_app_id, game.name
                ),
            )
            .unwrap();
        }
        fs::write(
            steamapps.join("libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "0" {{ "path" "{}" "apps" {{ }} }} }}"#,
                root.display()
            ),
        )
        .unwrap();
    }

    fn open(dir: &Path) -> ModManagerApp {
        ModManagerApp::with_paths(
            &egui::Context::default(),
            dir.join("config.toml"),
            dir.join("data"),
        )
    }

    fn import(app: &mut ModManagerApp, dir: &Path, name: &str) {
        let source = dir.join("src").join(name);
        fs::create_dir_all(source.join("natives/stm")).unwrap();
        fs::write(source.join("natives/stm/a.tex.1"), name).unwrap();
        app.library.import(&source).unwrap();
        app.reload_mods();
    }

    fn mod_names(app: &ModManagerApp) -> Vec<&str> {
        app.mods.iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn switching_games_keeps_their_mods_and_settings_apart() {
        let dir = tempfile::tempdir().unwrap();
        fake_steam(&dir.path().join("steam"));
        let mut config = Config {
            steam_root: Some(dir.path().join("steam")),
            ..Config::default()
        };
        config.game_mut(GameId::Sf6).active_profile = Some("Default".into());
        config.save(&dir.path().join("config.toml")).unwrap();

        let mut app = open(dir.path());
        assert_eq!(app.game.as_ref().unwrap().game.id, GameId::Sf6);
        import(&mut app, dir.path(), "Ryu Gi");
        let ryu = app.mods[0].id.clone();
        app.set_enabled(&ryu, true);
        app.selected = Some(ryu.clone());

        app.switch_game(GameId::Re4);
        assert_eq!(app.game.as_ref().unwrap().game.id, GameId::Re4);
        assert!(app.mods.is_empty());
        assert_eq!(app.selected, None);
        assert!(app.profile.entries.is_empty());
        import(&mut app, dir.path(), "Ada Dress");
        assert_eq!(mod_names(&app), ["Ada Dress"]);
        assert!(dir.path().join("data/games/re4/mods/ada-dress").is_dir());

        // The choice is remembered, and SF6 is as it was left.
        let mut app = open(dir.path());
        assert_eq!(app.definition.id, GameId::Re4);
        assert_eq!(mod_names(&app), ["Ada Dress"]);
        app.switch_game(GameId::Sf6);
        assert_eq!(mod_names(&app), ["Ryu Gi"]);
        assert!(app.profile.is_enabled(&ryu));
        assert!(dir.path().join("data/mods/ryu-gi").is_dir());
    }
}
