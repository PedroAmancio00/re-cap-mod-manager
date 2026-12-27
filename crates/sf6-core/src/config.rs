//! User configuration stored in `~/.config/sf6-mod-manager/config.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::GameId;

/// Directory name used under the XDG config and data directories. It dates
/// from when only SF6 was supported; changing it would lose users' mods.
pub const APP_DIR_NAME: &str = "sf6-mod-manager";

const CONFIG_FILE_NAME: &str = "config.toml";

/// Persistent user settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, from = "ConfigFile")]
pub struct Config {
    /// The game selected in the GUI.
    pub active_game: GameId,
    /// Manual Steam root; replaces the built-in search locations when set.
    pub steam_root: Option<PathBuf>,
    /// GUI color theme.
    pub theme: Theme,
    /// Settings of each game; games without any are left out.
    pub games: BTreeMap<GameId, GameSettings>,
}

/// Settings of one game.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameSettings {
    /// Manual game directory; skips automatic detection when set.
    pub game_path: Option<PathBuf>,
    /// Name of the profile selected in the GUI.
    pub active_profile: Option<String>,
}

/// The config file as read. Older versions kept SF6's settings at the top
/// level; they move to `games` here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct ConfigFile {
    active_game: GameId,
    steam_root: Option<PathBuf>,
    theme: Theme,
    games: BTreeMap<GameId, GameSettings>,
    game_path: Option<PathBuf>,
    active_profile: Option<String>,
}

impl From<ConfigFile> for Config {
    fn from(file: ConfigFile) -> Self {
        let mut games = file.games;
        if file.game_path.is_some() || file.active_profile.is_some() {
            games.entry(GameId::Sf6).or_insert(GameSettings {
                game_path: file.game_path,
                active_profile: file.active_profile,
            });
        }
        Self {
            active_game: file.active_game,
            steam_root: file.steam_root,
            theme: file.theme,
            games,
        }
    }
}

/// GUI color theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// Errors produced while loading or saving the configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not determine the user's home directory")]
    NoHomeDir,
    #[error("failed to access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid config file {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("failed to serialize config: {0}")]
    Serialize(#[from] toml::ser::Error),
}

impl Config {
    /// The settings of `id`, or the defaults if it has none.
    pub fn game(&self, id: GameId) -> GameSettings {
        self.games.get(&id).cloned().unwrap_or_default()
    }

    /// The settings of `id`, to change them.
    pub fn game_mut(&mut self, id: GameId) -> &mut GameSettings {
        self.games.entry(id).or_default()
    }

    /// Default config file location (`$XDG_CONFIG_HOME/sf6-mod-manager/config.toml`).
    pub fn default_path() -> Result<PathBuf, ConfigError> {
        directories::ProjectDirs::from("", "", APP_DIR_NAME)
            .map(|dirs| dirs.config_dir().join(CONFIG_FILE_NAME))
            .ok_or(ConfigError::NoHomeDir)
    }

    /// Loads the config from `path`; a missing file yields the defaults.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                return Err(ConfigError::Io {
                    path: path.to_owned(),
                    source,
                })
            }
        };
        toml::from_str(&text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source,
        })
    }

    /// Writes the config to `path`, creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let io_err = |source| ConfigError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io_err)?;
        }
        std::fs::write(path, toml::to_string_pretty(self)?).map_err(io_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::load(&dir.path().join("config.toml")).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn round_trips_through_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/config.toml");
        let mut config = Config {
            active_game: GameId::Re4,
            theme: Theme::Dark,
            ..Config::default()
        };
        config.game_mut(GameId::Sf6).game_path = Some("/games/Street Fighter 6".into());
        config.game_mut(GameId::Re4).active_profile = Some("Online safe".into());
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
    }

    #[test]
    fn invalid_toml_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "game_path = [").unwrap();
        assert!(matches!(
            Config::load(&path),
            Err(ConfigError::Parse { .. })
        ));
    }

    #[test]
    fn settings_from_before_other_games_belong_to_sf6() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "game_path = \"/games/sf6\"\ntheme = \"dark\"\nactive_profile = \"Online safe\"\n",
        )
        .unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!(config.active_game, GameId::Sf6);
        assert_eq!(config.theme, Theme::Dark);
        let sf6 = config.game(GameId::Sf6);
        assert_eq!(sf6.game_path, Some("/games/sf6".into()));
        assert_eq!(sf6.active_profile.as_deref(), Some("Online safe"));
        assert_eq!(config.game(GameId::Re4), GameSettings::default());

        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
    }
}
