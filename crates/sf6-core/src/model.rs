//! Domain model for mods in the library.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Stable identifier of a mod; also its directory name in the library.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModId(pub String);

impl fmt::Display for ModId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a mod contains, which decides how it is deployed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModKind {
    /// One or more `.pak` files; their entries are merged into the patch PAK.
    Pak,
    /// Loose files under `natives/`; packed into the patch PAK.
    LooseFiles,
    /// REFramework Lua scripts (`reframework/autorun`).
    REFrameworkScript,
    /// REFramework native plugins (`reframework/plugins`).
    REFrameworkPlugin,
}

/// How a mod is grouped in the UI.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "name")]
pub enum Category {
    Character(String),
    Weapon,
    Stage,
    Ui,
    Audio,
    Other,
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Category::Character(name) => f.write_str(name),
            Category::Weapon => f.write_str("Weapon"),
            Category::Stage => f.write_str("Stage"),
            Category::Ui => f.write_str("UI"),
            Category::Audio => f.write_str("Audio"),
            Category::Other => f.write_str("Other"),
        }
    }
}

/// A file of a mod, relative to the mod's `files/` directory in the library,
/// with forward slashes (e.g. `natives/stm/foo.tex.123` or `mymod.pak`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModFile(pub String);

/// What an option of a mod is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OptionRole {
    /// A version of the mod itself (e.g. a colour). Variants that replace the
    /// same game files are alternatives: enabling one turns the others off.
    Variant,
    /// An optional extra applied on top of the variants (e.g. "Remove the
    /// coat"). Addons load after every variant of the same mod.
    Addon,
}

/// One installable part of a mod. An archive with Fluffy-style variant or
/// addon folders becomes a single [`Mod`] with one option per folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModOption {
    /// Unique within the mod; also its directory name under `options/`.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub role: OptionRole,
    pub kind: ModKind,
    /// Files relative to the option's directory, with forward slashes.
    pub files: Vec<ModFile>,
}

impl ModOption {
    /// Whether both options replace some of the same game files.
    ///
    /// Loose and REFramework files are compared by path (ignoring ASCII
    /// case). The contents of `.pak` files are not inspected: two options that
    /// both ship a `.pak` are assumed to replace the same assets.
    pub fn overlaps(&self, other: &ModOption) -> bool {
        let is_pak = |f: &ModFile| f.0.to_ascii_lowercase().ends_with(".pak");
        if self.files.iter().any(is_pak) && other.files.iter().any(is_pak) {
            return true;
        }
        self.files.iter().filter(|f| !is_pak(f)).any(|a| {
            other
                .files
                .iter()
                .any(|b| !is_pak(b) && a.0.eq_ignore_ascii_case(&b.0))
        })
    }
}

/// A mod stored in the library. Serialized as `mod.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mod {
    pub id: ModId,
    pub name: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub category: Category,
    /// File name of the archive or folder the mod was imported from.
    pub source_archive: String,
    /// Screenshot path relative to the mod directory, if any.
    pub screenshot: Option<String>,
    /// Installable parts in load order: variants first, then addons. Always
    /// at least one.
    pub options: Vec<ModOption>,
}

impl Mod {
    /// The main content type, taken from the first option.
    pub fn kind(&self) -> ModKind {
        self.options
            .first()
            .map(|o| o.kind)
            .unwrap_or(ModKind::LooseFiles)
    }

    /// Whether the mod has choices to make (more than one option).
    pub fn has_options(&self) -> bool {
        self.options.len() > 1
    }

    pub fn option(&self, id: &str) -> Option<&ModOption> {
        self.options.iter().find(|o| o.id == id)
    }

    /// Options enabled when the user has not chosen any: each variant that
    /// does not overlap an earlier chosen one, and no addons. A mod made only
    /// of addons enables its first one.
    pub fn default_options(&self) -> Vec<String> {
        let mut chosen: Vec<&ModOption> = Vec::new();
        for option in self
            .options
            .iter()
            .filter(|o| o.role == OptionRole::Variant)
        {
            if !chosen.iter().any(|c| c.overlaps(option)) {
                chosen.push(option);
            }
        }
        if chosen.is_empty() {
            chosen.extend(self.options.first());
        }
        chosen.iter().map(|o| o.id.clone()).collect()
    }

    /// Normalizes a selection: drops unknown ids and puts the rest in option
    /// order. `None` means the defaults.
    pub fn resolve_options(&self, selection: Option<&[String]>) -> Vec<String> {
        match selection {
            None => self.default_options(),
            Some(ids) => self
                .options
                .iter()
                .filter(|o| ids.contains(&o.id))
                .map(|o| o.id.clone())
                .collect(),
        }
    }

    /// Turns an option on or off within `selection` (in any order) and
    /// returns the new selection in option order. Turning a variant on turns
    /// off the other variants that overlap it.
    pub fn toggle_option(&self, selection: &[String], id: &str, on: bool) -> Vec<String> {
        let Some(target) = self.option(id) else {
            return self.resolve_options(Some(selection));
        };
        self.options
            .iter()
            .filter(|o| {
                if o.id == id {
                    return on;
                }
                let selected = selection.contains(&o.id);
                let replaced = on
                    && target.role == OptionRole::Variant
                    && o.role == OptionRole::Variant
                    && target.overlaps(o);
                selected && !replaced
            })
            .map(|o| o.id.clone())
            .collect()
    }

    /// UI layout files (`*.gui.*`) in any option. They describe screen
    /// layouts and often stop working when the game is updated.
    pub fn ui_layout_files(&self) -> usize {
        self.options
            .iter()
            .flat_map(|o| &o.files)
            .filter(|f| f.0.to_ascii_lowercase().contains(".gui."))
            .count()
    }

    /// A copy holding only the given options, in option order. Used to hand
    /// the deploy exactly what the profile enables.
    pub fn with_options(&self, ids: &[String]) -> Mod {
        let mut copy = self.clone();
        copy.options.retain(|o| ids.contains(&o.id));
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(id: &str, role: OptionRole, files: &[&str]) -> ModOption {
        ModOption {
            id: id.into(),
            name: id.into(),
            description: None,
            role,
            kind: ModKind::LooseFiles,
            files: files.iter().map(|f| ModFile((*f).into())).collect(),
        }
    }

    fn sample() -> Mod {
        Mod {
            id: ModId("m".into()),
            name: "M".into(),
            author: None,
            version: None,
            description: None,
            category: Category::Other,
            source_archive: "m.zip".into(),
            screenshot: None,
            options: vec![
                option(
                    "red",
                    OptionRole::Variant,
                    &["natives/stm/a", "natives/stm/b"],
                ),
                option("blue", OptionRole::Variant, &["natives/STM/A"]),
                option("hair", OptionRole::Variant, &["natives/stm/hair"]),
                option("coat", OptionRole::Addon, &["natives/stm/a"]),
            ],
        }
    }

    #[test]
    fn defaults_pick_non_overlapping_variants_only() {
        assert_eq!(sample().default_options(), ["red", "hair"]);
    }

    #[test]
    fn enabling_a_variant_replaces_overlapping_variants() {
        let m = sample();
        let selection = m.default_options();
        let selection = m.toggle_option(&selection, "coat", true);
        assert_eq!(selection, ["red", "hair", "coat"]);
        // Blue replaces red (same file), keeps hair and the addon.
        assert_eq!(
            m.toggle_option(&selection, "blue", true),
            ["blue", "hair", "coat"]
        );
        assert_eq!(m.toggle_option(&selection, "hair", false), ["red", "coat"]);
    }

    #[test]
    fn counts_ui_layout_files() {
        let mut m = sample();
        assert_eq!(m.ui_layout_files(), 0);
        m.options[0].files.push(ModFile(
            "natives/stm/product/gui/gm/ui10000/title.gui.1.x64".into(),
        ));
        assert_eq!(m.ui_layout_files(), 1);
    }

    #[test]
    fn paks_are_assumed_to_overlap() {
        let a = option("a", OptionRole::Variant, &["a.pak"]);
        let b = option("b", OptionRole::Variant, &["b.PAK"]);
        let c = option("c", OptionRole::Variant, &["natives/x"]);
        assert!(a.overlaps(&b));
        assert!(!a.overlaps(&c));
    }

    #[test]
    fn resolve_drops_unknown_and_orders() {
        let m = sample();
        let picked = vec!["coat".to_string(), "gone".into(), "blue".into()];
        assert_eq!(m.resolve_options(Some(&picked)), ["blue", "coat"]);
        assert_eq!(m.resolve_options(None), m.default_options());
    }
}
