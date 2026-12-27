//! Drawing the main window, panels and dialogs.

use eframe::egui::{self, Color32, RichText};
use egui_dnd::dnd;
use sf6_core::reframework::install::Channel;
use sf6_core::reframework::{LaunchOptionsStatus, RECOMMENDED_LAUNCH_OPTIONS, REFRAMEWORK_DLL};
use sf6_core::running::RunningGame;
use sf6_core::{Category, GameId, Mod, ModId, ModKind, ModOption, OptionRole, Theme};

use crate::app::{CategoryFilter, LogLevel, ModManagerApp, ProfileDialog};
use crate::worker::PickTarget;

const WARN: Color32 = Color32::from_rgb(230, 170, 40);
const ERROR: Color32 = Color32::from_rgb(230, 80, 70);

/// Things the mod list asks for while it is being drawn.
enum ListAction {
    Toggle(ModId, bool),
    ToggleOption(ModId, String, bool),
    Select(ModId),
}

impl ModManagerApp {
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.top_bar(ui, &ctx);
        self.bottom_panel(ui);
        egui::Panel::left("categories")
            .resizable(true)
            .default_size(180.0)
            .min_size(140.0)
            .show(ui, |ui| self.category_panel(ui));
        egui::Panel::right("details")
            .resizable(true)
            .default_size(330.0)
            .min_size(240.0)
            .show(ui, |ui| self.details_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| self.mod_list(ui));

        self.settings_window(&ctx);
        self.reframework_window(&ctx);
        self.remove_dialog(&ctx);
        self.profile_dialog_window(&ctx);
    }

    fn profile_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.profile_dialog.clone() else {
            return;
        };
        let mut decision = None;
        egui::Modal::new(egui::Id::unique("profile_dialog")).show(ctx, |ui| {
            let (title, action) = match &dialog {
                ProfileDialog::New(_) => ("New profile", "Create"),
                ProfileDialog::Duplicate(_) => ("Duplicate profile", "Duplicate"),
                ProfileDialog::Rename(_) => ("Rename profile", "Rename"),
                ProfileDialog::Delete => ("Delete profile?", "Delete"),
            };
            ui.heading(title);
            match &mut dialog {
                ProfileDialog::New(name)
                | ProfileDialog::Duplicate(name)
                | ProfileDialog::Rename(name) => {
                    let response = ui.add(
                        egui::TextEdit::singleline(name)
                            .hint_text("Profile name")
                            .desired_width(260.0),
                    );
                    response.request_focus();
                    // The field keeps focus, so Enter is read directly.
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        decision = Some(true);
                    }
                }
                ProfileDialog::Delete => {
                    ui.label(format!(
                        "\"{}\" will be deleted. Mods stay in the library.",
                        self.profile.name
                    ));
                }
            }
            if self.deployed && !matches!(dialog, ProfileDialog::Rename(_)) {
                ui.weak("Mods are deployed: switching profile redeploys automatically.");
            }
            ui.horizontal(|ui| {
                if ui.button(action).clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    decision = Some(false);
                }
            });
        });
        match decision {
            Some(true) => {
                self.profile_dialog = None;
                self.apply_profile_dialog(ctx, dialog);
            }
            Some(false) => self.profile_dialog = None,
            None => self.profile_dialog = Some(dialog),
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Game:");
                let mut chosen_game = None;
                ui.add_enabled_ui(!self.busy(), |ui| {
                    egui::ComboBox::from_id_salt("game")
                        .selected_text(self.definition.name)
                        .show_ui(ui, |ui| {
                            for id in GameId::ALL {
                                let selected = id == self.definition.id;
                                let name = id.definition().name;
                                if ui.selectable_label(selected, name).clicked() && !selected {
                                    chosen_game = Some(id);
                                }
                            }
                        });
                });
                if let Some(id) = chosen_game {
                    self.switch_game(id);
                }
                ui.separator();

                ui.label("Profile:");
                let mut chosen = None;
                ui.add_enabled_ui(!self.busy() && self.game_running.is_none(), |ui| {
                    egui::ComboBox::from_id_salt("profile")
                        .selected_text(&self.profile.name)
                        .show_ui(ui, |ui| {
                            for name in &self.profile_names {
                                let selected = *name == self.profile.name;
                                if ui.selectable_label(selected, name).clicked() && !selected {
                                    chosen = Some(name.clone());
                                }
                            }
                        });
                    ui.menu_button("⋯", |ui| {
                        if ui.button("New profile…").clicked() {
                            self.profile_dialog = Some(ProfileDialog::New(String::new()));
                        }
                        if ui.button("Duplicate…").clicked() {
                            let name = format!("{} copy", self.profile.name);
                            self.profile_dialog = Some(ProfileDialog::Duplicate(name));
                        }
                        if ui.button("Rename…").clicked() {
                            let name = self.profile.name.clone();
                            self.profile_dialog = Some(ProfileDialog::Rename(name));
                        }
                        let can_delete = self.profile_names.len() > 1;
                        if ui
                            .add_enabled(can_delete, egui::Button::new("Delete…"))
                            .clicked()
                        {
                            self.profile_dialog = Some(ProfileDialog::Delete);
                        }
                    })
                    .response
                    .on_hover_text("Manage profiles");
                });
                if let Some(name) = chosen {
                    self.switch_profile(ctx, &name);
                }
                ui.separator();

                let idle = !self.busy();
                let can_change = self.can_change_game();
                if ui
                    .add_enabled(
                        can_change,
                        egui::Button::new(RichText::new("Deploy").strong()),
                    )
                    .on_hover_text(
                        "Build the patch PAK from enabled mods and copy REFramework files",
                    )
                    .clicked()
                {
                    self.start_deploy(ctx);
                }
                if ui
                    .add_enabled(can_change, egui::Button::new("Restore vanilla"))
                    .on_hover_text("Remove everything this tool created in the game folder")
                    .clicked()
                {
                    self.start_restore(ctx);
                }
                ui.separator();
                if ui
                    .add_enabled(idle, egui::Button::new("Import archive…"))
                    .clicked()
                {
                    self.start_import(ctx, false);
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Import folder…"))
                    .clicked()
                {
                    self.start_import(ctx, true);
                }
                if ui.button("Open mods folder").clicked() {
                    self.open_mods_folder();
                }
                ui.separator();
                if ui.button("REFramework").clicked() {
                    self.show_reframework = true;
                }
                if ui.button("Settings").clicked() {
                    self.show_settings = true;
                }
            });

            ui.horizontal_wrapped(|ui| match &self.game {
                Ok(game) => {
                    ui.weak(format!("Folder: {}", game.root.display()));
                    if let Some(build) = &game.version_hint {
                        ui.weak(format!("(build {build})"));
                    }
                    ui.weak(if self.deployed {
                        "· mods deployed"
                    } else {
                        "· vanilla"
                    });
                }
                Err(err) => {
                    ui.colored_label(ERROR, format!("Game not found: {err}"));
                }
            });
            if let Some(running) = &self.game_running {
                let how = match running {
                    RunningGame::Process(pid) => format!("process {pid}"),
                    RunningGame::SteamRegistry(_) => "reported by Steam".to_owned(),
                };
                ui.colored_label(
                    WARN,
                    format!(
                        "{} is running ({how}). Deploy, Restore vanilla, \
                         REFramework changes and profile switches are paused until it closes.",
                        self.definition.name
                    ),
                );
            }
            if let Some(update) = &self.game_update {
                ui.colored_label(
                    WARN,
                    format!(
                        "The game was updated (build {} → {}) since the last deploy. \
                         Restore vanilla, then deploy again.",
                        update.deployed_build, update.current_build
                    ),
                );
            }
            ui.add_space(2.0);
        });
    }

    fn bottom_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("log")
            .resizable(true)
            .default_size(120.0)
            .min_size(60.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(task) = &self.task {
                        ui.spinner();
                        ui.label(format!("{}…", task.label));
                        if let Some(fraction) = task.fraction() {
                            ui.add(
                                egui::ProgressBar::new(fraction)
                                    .desired_width(160.0)
                                    .show_percentage(),
                            );
                        }
                    } else {
                        ui.label("Log");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak("Using mods online may carry risk; prefer offline modes.");
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for line in &self.log {
                            let text = RichText::new(&line.text).monospace();
                            match line.level {
                                LogLevel::Info => ui.label(text),
                                LogLevel::Warn => ui.colored_label(WARN, text),
                                LogLevel::Error => ui.colored_label(ERROR, text),
                            };
                        }
                    });
            });
    }

    fn category_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Categories");
        ui.separator();
        let mut categories: Vec<Category> = self.mods.iter().map(|m| m.category.clone()).collect();
        categories.sort();
        categories.dedup();

        egui::ScrollArea::vertical().show(ui, |ui| {
            let all = format!("All ({})", self.mods.len());
            ui.selectable_value(&mut self.filter, CategoryFilter::All, all);
            for category in categories {
                let count = self.mods.iter().filter(|m| m.category == category).count();
                let label = format!("{category} ({count})");
                ui.selectable_value(&mut self.filter, CategoryFilter::Only(category), label);
            }
        });
    }

    fn matches_filter(&self, m: &Mod) -> bool {
        let category_ok = match &self.filter {
            CategoryFilter::All => true,
            CategoryFilter::Only(category) => &m.category == category,
        };
        let search = self.search.trim().to_lowercase();
        let search_ok = search.is_empty()
            || m.name.to_lowercase().contains(&search)
            || m.author
                .as_deref()
                .is_some_and(|a| a.to_lowercase().contains(&search));
        category_ok && search_ok
    }

    fn mod_list(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Mods");
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search…"));
        });
        let filtered = self.filter != CategoryFilter::All || !self.search.trim().is_empty();
        ui.weak(if filtered {
            "Clear the filter to reorder. Mods lower in the list win conflicts."
        } else {
            "Drag ☰ to change load order. Mods lower in the list win conflicts."
        });
        ui.separator();

        if self.mods.is_empty() {
            ui.label("No mods yet. Use \"Import archive…\" or \"Import folder…\" to add some.");
            return;
        }

        let mut order: Vec<ModId> = self
            .profile
            .entries
            .iter()
            .map(|e| e.mod_id.clone())
            .collect();
        let mut actions = Vec::new();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if filtered {
                    for id in &order {
                        if let Some(m) = self.mods.iter().find(|m| &m.id == id) {
                            if self.matches_filter(m) {
                                ui.horizontal(|ui| self.mod_row(ui, m, &mut actions));
                                self.option_rows(ui, m, &mut actions);
                            }
                        }
                    }
                } else {
                    let response = dnd(ui, egui::Id::unique("mod_order")).show_vec(
                        &mut order,
                        |ui, id, handle, _state| {
                            let m = self.mods.iter().find(|m| &m.id == id);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    handle.ui(ui, |ui| {
                                        ui.label(RichText::new("☰").weak())
                                            .on_hover_text("Drag to reorder");
                                    });
                                    if let Some(m) = m {
                                        self.mod_row(ui, m, &mut actions);
                                    }
                                });
                                if let Some(m) = m {
                                    self.option_rows(ui, m, &mut actions);
                                }
                            });
                        },
                    );
                    if response.final_update().is_some() {
                        actions.clear();
                    }
                }
            });

        if !filtered {
            self.reorder(&order);
        }
        for action in actions {
            match action {
                ListAction::Toggle(id, enabled) => self.set_enabled(&id, enabled),
                ListAction::ToggleOption(id, option, on) => self.set_option(&id, &option, on),
                ListAction::Select(id) => self.selected = Some(id),
            }
        }
    }

    fn mod_row(&self, ui: &mut egui::Ui, m: &Mod, actions: &mut Vec<ListAction>) {
        let mut enabled = self.profile.is_enabled(&m.id);
        if ui.checkbox(&mut enabled, "").changed() {
            actions.push(ListAction::Toggle(m.id.clone(), enabled));
        }
        let selected = self.selected.as_ref() == Some(&m.id);
        let mut name = RichText::new(&m.name);
        if !enabled {
            name = name.weak();
        }
        if ui.selectable_label(selected, name).clicked() {
            actions.push(ListAction::Select(m.id.clone()));
        }
        if let Some(others) = self.conflicts.get(&m.id) {
            let names: Vec<String> = others.iter().map(|o| self.mod_name(o)).collect();
            ui.colored_label(WARN, "⚠ conflict")
                .on_hover_text(format!("Shares files with: {}", names.join(", ")));
        }
        if m.has_options() {
            let on = self.profile.selected_options(m).len();
            ui.weak(format!("{on} of {} options", m.options.len()));
        } else {
            ui.weak(kind_label(m.kind()));
        }
        if let Some(author) = &m.author {
            ui.weak(format!("by {author}"));
        }
        if let Some(version) = &m.version {
            ui.weak(format!("v{version}"));
        }
    }

    /// Indented checkboxes for the options of a mod that has several.
    fn option_rows(&self, ui: &mut egui::Ui, m: &Mod, actions: &mut Vec<ListAction>) {
        if !m.has_options() {
            return;
        }
        let mod_enabled = self.profile.is_enabled(&m.id);
        let selected = self.profile.selected_options(m);
        for option in &m.options {
            ui.horizontal(|ui| {
                ui.add_space(42.0);
                let mut on = selected.contains(&option.id);
                if ui
                    .checkbox(&mut on, "")
                    .on_hover_text(option_hint(option))
                    .changed()
                {
                    actions.push(ListAction::ToggleOption(
                        m.id.clone(),
                        option.id.clone(),
                        on,
                    ));
                }
                let mut name = RichText::new(&option.name);
                if !(on && mod_enabled) {
                    name = name.weak();
                }
                ui.label(name);
                ui.weak(role_label(option.role));
                ui.weak(kind_label(option.kind));
            });
        }
    }

    /// File lists with per-file include checkboxes, quick filters and the
    /// check against the game's own PAKs.
    fn file_controls(&mut self, ui: &mut egui::Ui, m: &Mod) {
        let is_gui = |f: &str| f.to_ascii_lowercase().contains(".gui.");
        let is_movie = |f: &str| f.to_ascii_lowercase().contains(".mov.");
        let all = || {
            m.options
                .iter()
                .flat_map(|o| o.files.iter().map(move |f| (o, f)))
        };
        let excluded = |app: &Self, o: &sf6_core::ModOption, f: &str| {
            app.profile.is_file_excluded(&m.id, &o.id, f)
        };
        let skipped = all().filter(|(o, f)| excluded(self, o, &f.0)).count();
        let missing: Vec<String> = match &self.file_check {
            Some((id, missing)) if id == &m.id => missing.clone(),
            _ => Vec::new(),
        };

        ui.horizontal_wrapped(|ui| {
            ui.strong("Files");
            if skipped > 0 {
                ui.colored_label(WARN, format!("{skipped} left out of deploys"));
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (label, pick) in [
                ("UI layouts (.gui)", &is_gui as &dyn Fn(&str) -> bool),
                ("Movies (.mov)", &is_movie),
            ] {
                let matching: Vec<_> = all().filter(|(_, f)| pick(&f.0)).collect();
                if matching.is_empty() {
                    continue;
                }
                let all_out = matching.iter().all(|(o, f)| excluded(self, o, &f.0));
                let text = if all_out {
                    format!("Include {label}")
                } else {
                    format!("Leave out {label}")
                };
                if ui.small_button(text).clicked() {
                    self.set_files_excluded_where(&m.id, pick, !all_out);
                }
            }
            if ui
                .add_enabled(
                    !self.busy() && self.game.is_ok(),
                    egui::Button::new("Check against game").small(),
                )
                .on_hover_text("Looks up each loose file in the game's own PAKs (read only)")
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.start_file_check(&ctx, &m.id);
            }
        });

        for option in &m.options {
            let title = if m.has_options() {
                format!("{} ({})", option.name, option.files.len())
            } else {
                format!("All files ({})", option.files.len())
            };
            egui::CollapsingHeader::new(title)
                .id_salt(("option_files", &m.id, &option.id))
                .default_open(!missing.is_empty())
                .show(ui, |ui| {
                    ui.weak("Untick a file to leave it out of deploys.");
                    for file in &option.files {
                        let mut included = !excluded(self, option, &file.0);
                        ui.horizontal(|ui| {
                            if ui
                                .checkbox(&mut included, RichText::new(&file.0).small())
                                .changed()
                            {
                                self.set_file_excluded(&m.id, &option.id, &file.0, !included);
                            }
                            if missing.contains(&file.0) {
                                ui.colored_label(WARN, RichText::new("not in game").small())
                                    .on_hover_text(
                                        "No game PAK has this path: the mod may be for another game version",
                                    );
                            }
                        });
                    }
                });
        }
    }

    fn details_panel(&mut self, ui: &mut egui::Ui) {
        let Some(m) = self
            .selected
            .as_ref()
            .and_then(|id| self.mods.iter().find(|m| &m.id == id))
            .cloned()
        else {
            ui.heading("Details");
            ui.weak("Select a mod to see its details.");
            if !self.conflict_lines.is_empty() {
                ui.separator();
                ui.label(format!(
                    "{} conflict(s) among enabled mods:",
                    self.conflict_lines.len()
                ));
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for line in &self.conflict_lines {
                        ui.small(line);
                    }
                });
            }
            return;
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading(&m.name);
            egui::Grid::new("mod_meta").num_columns(2).show(ui, |ui| {
                let row = |ui: &mut egui::Ui, key: &str, value: String| {
                    ui.weak(key);
                    ui.label(value);
                    ui.end_row();
                };
                row(ui, "Author", m.author.clone().unwrap_or_else(|| "—".into()));
                row(
                    ui,
                    "Version",
                    m.version.clone().unwrap_or_else(|| "—".into()),
                );
                row(ui, "Category", m.category.to_string());
                if !m.has_options() {
                    row(ui, "Type", kind_label(m.kind()).into());
                }
                row(ui, "Source", m.source_archive.clone());
                if let Some(date) = sf6_core::library::nexus_upload_date(&m.source_archive) {
                    row(ui, "Uploaded", date);
                }
            });

            if let Some(screenshot) = &m.screenshot {
                let path = self.library.root().join(&m.id.0).join(screenshot);
                ui.add_space(6.0);
                ui.add(
                    egui::Image::new(format!("file://{}", path.display()))
                        .max_width(ui.available_width())
                        .corner_radius(4.0),
                );
            }
            if let Some(description) = &m.description {
                ui.add_space(6.0);
                ui.label(description);
            }
            let layouts = m.ui_layout_files();
            if layouts > 0 {
                ui.add_space(6.0);
                ui.colored_label(
                    WARN,
                    format!(
                        "Replaces {layouts} UI layout file(s) (.gui). These often break after \
                         game updates; if the game hangs on a black or grey screen, test \
                         without this mod."
                    ),
                );
            }
            if let Some(others) = self.conflicts.get(&m.id) {
                ui.add_space(6.0);
                ui.colored_label(WARN, "Conflicts with:");
                for other in others {
                    ui.label(format!("• {}", self.mod_name(other)));
                }
            }
            if m.has_options() {
                ui.add_space(6.0);
                ui.strong("Options");
                ui.weak("Variants that replace the same files are alternatives. Addons load last.");
                let selected = self.profile.selected_options(&m);
                for option in &m.options {
                    let mut on = selected.contains(&option.id);
                    let label = format!("{}  ·  {}", option.name, role_label(option.role));
                    if ui
                        .checkbox(&mut on, label)
                        .on_hover_text(option_hint(option))
                        .changed()
                    {
                        self.set_option(&m.id, &option.id, on);
                    }
                    if let Some(description) = &option.description {
                        ui.indent(("option_description", &option.id), |ui| {
                            ui.small(description);
                        });
                    }
                }
            }
            ui.add_space(6.0);
            self.file_controls(ui, &m);
            ui.add_space(10.0);
            if ui
                .add_enabled(
                    self.can_change_game(),
                    egui::Button::new("Deploy only this mod"),
                )
                .on_hover_text(
                    "Deploys this mod alone to test it, without changing the profile. \
                     Press Deploy to go back to all enabled mods.",
                )
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.start_deploy_only(&ctx, &m.id);
            }
            if ui
                .add_enabled(!self.busy(), egui::Button::new("Remove from library…"))
                .clicked()
            {
                self.confirm_remove = Some(m.id.clone());
            }
        });
    }

    fn remove_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_remove.clone() else {
            return;
        };
        let name = self.mod_name(&id);
        let mut decision = None;
        egui::Modal::new(egui::Id::unique("confirm_remove")).show(ctx, |ui| {
            ui.heading("Remove mod?");
            ui.label(format!(
                "\"{name}\" and its files will be deleted from the library. \
                 Deploy again afterwards to update the game."
            ));
            ui.horizontal(|ui| {
                if ui.button("Remove").clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
        });
        match decision {
            Some(true) => {
                self.confirm_remove = None;
                self.remove_mod(&id);
            }
            Some(false) => self.confirm_remove = None,
            None => {}
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        let mut save = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label("Leave paths empty to detect them automatically.");
                egui::Grid::new("settings").num_columns(3).show(ui, |ui| {
                    ui.label(format!("{} folder", self.definition.name));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.game_path)
                            .desired_width(320.0)
                            .hint_text("auto"),
                    );
                    if ui
                        .add_enabled(!self.busy(), egui::Button::new("Browse…"))
                        .clicked()
                    {
                        self.start_pick(ctx, PickTarget::GamePath);
                    }
                    ui.end_row();

                    ui.label("Steam folder");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.steam_root)
                            .desired_width(320.0)
                            .hint_text("auto"),
                    );
                    if ui
                        .add_enabled(!self.busy(), egui::Button::new("Browse…"))
                        .clicked()
                    {
                        self.start_pick(ctx, PickTarget::SteamRoot);
                    }
                    ui.end_row();

                    ui.label("Theme");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.settings.theme, Theme::System, "System");
                        ui.selectable_value(&mut self.settings.theme, Theme::Dark, "Dark");
                        ui.selectable_value(&mut self.settings.theme, Theme::Light, "Light");
                    });
                    ui.end_row();
                });
                ui.separator();
                ui.weak(format!("Mod library: {}", self.library.root().display()));
                ui.weak(format!("Config: {}", self.config_path.display()));
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        save = true;
                    }
                    if ui
                        .button("Copy diagnostics")
                        .on_hover_text(
                            "Copies a report of the game's PAK files and the last deploy, for bug reports",
                        )
                        .clicked()
                    {
                        self.copy_diagnostics(ctx);
                    }
                });
            });
        self.show_settings = open;
        if save {
            self.save_settings(ctx);
        }
    }

    fn reframework_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_reframework;
        egui::Window::new("REFramework")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                let Some(status) = &self.reframework else {
                    ui.label("Locate the game first.");
                    return;
                };
                if status.installed {
                    ui.label(format!("✔ REFramework installed ({REFRAMEWORK_DLL} found)."));
                } else {
                    ui.colored_label(
                        WARN,
                        format!("REFramework not found ({REFRAMEWORK_DLL} is missing from the game folder)."),
                    );
                    ui.weak("Script and plugin mods need REFramework to work.");
                }
                ui.separator();
                match &status.launch_options {
                    LaunchOptionsStatus::Configured(options) => {
                        ui.label("✔ The Proton DLL override is set in Steam's launch options:");
                        ui.monospace(options);
                    }
                    LaunchOptionsStatus::Missing(options) => {
                        ui.colored_label(WARN, "The launch options lack the DLL override:");
                        ui.monospace(options);
                    }
                    LaunchOptionsStatus::Unknown => {
                        ui.colored_label(WARN, "No launch options found for the game.");
                    }
                }
                if !matches!(status.launch_options, LaunchOptionsStatus::Configured(_)) {
                    ui.add_space(6.0);
                    ui.label(format!(
                        "In Steam: right-click {} → Properties → \
                         Launch Options, then paste:",
                        self.definition.name
                    ));
                    ui.horizontal(|ui| {
                        ui.monospace(RECOMMENDED_LAUNCH_OPTIONS);
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(RECOMMENDED_LAUNCH_OPTIONS.to_owned());
                        }
                    });
                    ui.weak("This tool never edits Steam's settings itself.");
                }
                ui.separator();
                self.reframework_install_ui(ui);
                ui.separator();
                if ui.button("Check again").clicked() {
                    self.refresh_reframework();
                }
            });
        self.show_reframework = open;
    }

    /// Download, update and uninstall controls of the REFramework window.
    fn reframework_install_ui(&mut self, ui: &mut egui::Ui) {
        let idle = self.can_change_game();
        ui.strong("Install from GitHub");
        match &self.reframework_record {
            Some(record) => {
                ui.label(format!(
                    "Installed by this tool: {} build {} ({}).",
                    record.channel.label(),
                    record.tag,
                    record.asset_name
                ));
            }
            None => {
                ui.weak("Downloads the official build and copies only dinput8.dll into the game folder.");
            }
        }
        ui.horizontal(|ui| {
            ui.label("Channel:");
            ui.add_enabled_ui(idle, |ui| {
                for channel in Channel::ALL {
                    ui.selectable_value(&mut self.reframework_channel, channel, channel.label());
                }
            });
        });
        let channel = self.reframework_channel;
        ui.hyperlink_to(
            format!("github.com/{}", channel.repository()),
            channel.releases_url(),
        );
        if channel == Channel::Stable {
            ui.weak(
                "Stable releases can lag behind game updates. Use Nightly if the game crashes.",
            );
        }
        ui.horizontal(|ui| {
            let label = if self.reframework_record.is_some() {
                "Update to latest"
            } else {
                "Download and install"
            };
            if ui
                .add_enabled(idle, egui::Button::new(label))
                .on_hover_text(
                    "Fetches the latest release from GitHub, checks its SHA-256 and installs dinput8.dll",
                )
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.start_reframework_install(&ctx);
            }
            if self.reframework_record.is_some()
                && ui
                    .add_enabled(idle, egui::Button::new("Uninstall"))
                    .on_hover_text("Removes the dinput8.dll this tool installed")
                    .clicked()
            {
                let ctx = ui.ctx().clone();
                self.start_reframework_uninstall(&ctx);
            }
        });
        if let Some(task) = &self.task {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{}…", task.label));
                if let Some(fraction) = task.fraction() {
                    ui.add(egui::ProgressBar::new(fraction).show_percentage());
                }
            });
        }
        ui.weak(
            "Nothing is downloaded until you press the button. Restore vanilla also removes it.",
        );
    }
}

fn role_label(role: OptionRole) -> &'static str {
    match role {
        OptionRole::Variant => "variant",
        OptionRole::Addon => "addon",
    }
}

fn option_hint(option: &ModOption) -> String {
    let what = match option.role {
        OptionRole::Variant => {
            "Variant: turning it on turns off variants that replace the same files."
        }
        OptionRole::Addon => "Addon: applied after the variants of this mod.",
    };
    match &option.description {
        Some(description) => format!("{description}\n\n{what}"),
        None => what.to_owned(),
    }
}

fn kind_label(kind: ModKind) -> &'static str {
    match kind {
        ModKind::Pak => "PAK",
        ModKind::LooseFiles => "Loose files",
        ModKind::REFrameworkScript => "REF script",
        ModKind::REFrameworkPlugin => "REF plugin",
    }
}
