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
    Stage,
    Ui,
    Audio,
    Other,
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Category::Character(name) => f.write_str(name),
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

/// A mod stored in the library. Serialized as `mod.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mod {
    pub id: ModId,
    pub name: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub category: Category,
    pub kind: ModKind,
    /// File name of the archive or folder the mod was imported from.
    pub source_archive: String,
    /// Screenshot path relative to the mod directory, if any.
    pub screenshot: Option<String>,
    pub files: Vec<ModFile>,
}
