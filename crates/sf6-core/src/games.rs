//! The games this tool can manage, and everything that differs between them.
//!
//! Supporting another RE Engine game means adding a [`GameId`] and its
//! [`GameDefinition`]; the rest of the crate only reads the definition.

use std::path::{Path, PathBuf};

use ree_pak::patch::DEFAULT_BASE_PAK;
use serde::{Deserialize, Serialize};

use crate::config::APP_DIR_NAME;

/// Identifies a supported game in the configuration.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum GameId {
    #[default]
    Sf6,
    Re4,
}

impl GameId {
    pub const ALL: [GameId; 2] = [GameId::Sf6, GameId::Re4];

    pub fn definition(self) -> &'static GameDefinition {
        match self {
            GameId::Sf6 => &SF6,
            GameId::Re4 => &RE4,
        }
    }
}

/// What is specific to one game.
#[derive(Debug, PartialEq, Eq)]
pub struct GameDefinition {
    pub id: GameId,
    /// Name shown to the user, as in Steam.
    pub name: &'static str,
    pub steam_app_id: u32,
    /// Executable at the root of the game directory.
    pub executable: &'static str,
    /// The PAK that patch PAKs are numbered after.
    pub base_pak: &'static str,
    /// REFramework release archives with a build for this game, in order of
    /// preference: older releases ship one zip per game, newer ones one zip
    /// for all games.
    pub reframework_assets: &'static [&'static str],
    /// Subdirectory of the data directory for this game's mods, profiles and
    /// state. `None` is the data directory itself, which SF6 has used since
    /// before other games were supported.
    data_subdir: Option<&'static str>,
    /// Characters, each with the lowercase aliases that identify them in names.
    pub characters: &'static [(&'static str, &'static [&'static str])],
    /// Folder names in asset paths that belong to a character.
    pub character_folders: &'static [(&'static str, &'static str)],
    /// Lowercase words in mod names that mean a weapon mod.
    pub weapon_words: &'static [&'static str],
}

impl GameDefinition {
    /// This game's directory under the app's data directory `base`.
    pub fn data_dir_in(&self, base: &Path) -> PathBuf {
        match self.data_subdir {
            Some(subdir) => base.join(subdir),
            None => base.to_owned(),
        }
    }
}

/// The app's data directory, `$XDG_DATA_HOME/sf6-mod-manager`; `None` when
/// the user's home directory is unknown.
pub fn data_root() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", APP_DIR_NAME).map(|dirs| dirs.data_dir().to_owned())
}

pub static SF6: GameDefinition = GameDefinition {
    id: GameId::Sf6,
    name: "Street Fighter 6",
    steam_app_id: 1_364_780,
    executable: "StreetFighter6.exe",
    base_pak: DEFAULT_BASE_PAK,
    reframework_assets: &["SF6.zip", "REFramework.zip"],
    data_subdir: None,
    characters: &[
        ("Ryu", &["ryu"]),
        ("Ken", &["ken"]),
        ("Chun-Li", &["chun-li", "chun li", "chunli"]),
        ("Guile", &["guile"]),
        ("Luke", &["luke"]),
        ("Jamie", &["jamie"]),
        ("Kimberly", &["kimberly"]),
        ("Juri", &["juri"]),
        ("Dee Jay", &["dee jay", "deejay", "dee-jay"]),
        ("Cammy", &["cammy"]),
        ("Manon", &["manon"]),
        ("Marisa", &["marisa"]),
        ("JP", &["jp"]),
        ("Zangief", &["zangief", "gief"]),
        ("Lily", &["lily"]),
        ("Dhalsim", &["dhalsim"]),
        ("E. Honda", &["e. honda", "e.honda", "ehonda", "honda"]),
        ("Blanka", &["blanka"]),
        ("Rashid", &["rashid"]),
        ("A.K.I.", &["a.k.i.", "a.k.i", "aki"]),
        ("Ed", &["ed"]),
        ("Akuma", &["akuma", "gouki"]),
        ("M. Bison", &["m. bison", "m.bison", "bison", "vega"]),
        ("Terry", &["terry"]),
        ("Mai", &["mai"]),
        ("Elena", &["elena"]),
        ("Sagat", &["sagat"]),
        ("C. Viper", &["c. viper", "c.viper", "cviper", "viper"]),
        ("Alex", &["alex"]),
        ("Ingrid", &["ingrid"]),
    ],
    character_folders: &[],
    weapon_words: &[],
};

/// The 2023 remake, not the 2005 game.
pub static RE4: GameDefinition = GameDefinition {
    id: GameId::Re4,
    name: "Resident Evil 4",
    steam_app_id: 2_050_650,
    executable: "re4.exe",
    base_pak: DEFAULT_BASE_PAK,
    reframework_assets: &["RE4.zip", "REFramework.zip"],
    data_subdir: Some("games/re4"),
    characters: &[
        ("Leon", &["leon"]),
        ("Ashley", &["ashley"]),
        ("Ada", &["ada"]),
        ("Luis", &["luis"]),
        ("Krauser", &["krauser"]),
        ("Wesker", &["wesker"]),
        ("HUNK", &["hunk"]),
        ("Merchant", &["merchant"]),
        ("Salazar", &["salazar"]),
        ("Saddler", &["saddler"]),
        ("Mendez", &["mendez"]),
    ],
    character_folders: &[
        ("cha0", "Leon"),
        ("cha1", "Ashley"),
        ("cha2", "Luis"),
        ("cha3", "Ada"),
    ],
    weapon_words: &[
        "weapon",
        "weapons",
        "knife",
        "knives",
        "handgun",
        "pistol",
        "shotgun",
        "rifle",
        "magnum",
        "smg",
        "bolt thrower",
        "rocket launcher",
        "red9",
        "blacktail",
        "matilda",
        "killer7",
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn definitions_match_their_ids_and_do_not_share_state() {
        let base = Path::new("/data");
        let mut dirs = HashSet::new();
        let mut app_ids = HashSet::new();
        for id in GameId::ALL {
            let game = id.definition();
            assert_eq!(game.id, id);
            assert!(dirs.insert(game.data_dir_in(base)));
            assert!(app_ids.insert(game.steam_app_id));
        }
    }

    #[test]
    fn sf6_keeps_its_original_data_directory() {
        assert_eq!(SF6.data_dir_in(Path::new("/data")), Path::new("/data"));
        assert_eq!(
            RE4.data_dir_in(Path::new("/data")),
            Path::new("/data/games/re4")
        );
    }
}
