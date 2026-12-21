//! Detecting the Street Fighter 6 installation.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::steam::{self, VdfError};
use crate::{Config, SF6_APP_ID};

/// Executable at the root of the game directory.
pub const GAME_EXECUTABLE: &str = "StreetFighter6.exe";

/// A located game installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInstall {
    /// Game directory, e.g. `<library>/steamapps/common/Street Fighter 6`.
    pub root: PathBuf,
    pub app_id: u32,
    /// Steam build id, used later to detect game updates.
    pub version_hint: Option<String>,
}

/// Errors produced while locating the game.
#[derive(Debug, Error)]
pub enum DetectError {
    /// The configured override does not point at a game directory.
    #[error("{} does not contain {GAME_EXECUTABLE}", .0.display())]
    InvalidOverride(PathBuf),
    /// No Steam installation was found.
    #[error("no Steam installation found")]
    SteamNotFound,
    /// Steam was found but the game is not installed in any library.
    #[error("Street Fighter 6 (app {SF6_APP_ID}) is not installed in any Steam library")]
    GameNotFound,
    /// A Steam metadata file could not be read.
    #[error(transparent)]
    Vdf(#[from] VdfError),
}

impl GameInstall {
    /// Builds an install from a directory chosen by the user.
    pub fn from_path(root: &Path) -> Result<Self, DetectError> {
        if !looks_like_game_dir(root) {
            return Err(DetectError::InvalidOverride(root.to_owned()));
        }
        Ok(Self {
            root: root.to_owned(),
            app_id: SF6_APP_ID,
            version_hint: None,
        })
    }
}

fn looks_like_game_dir(dir: &Path) -> bool {
    dir.join(GAME_EXECUTABLE).is_file()
}

/// Locates the game for the current user, searching Steam roots under their
/// home directory.
pub fn detect_game_for_current_user(config: &Config) -> Result<GameInstall, DetectError> {
    let home = directories::BaseDirs::new()
        .map(|dirs| dirs.home_dir().to_owned())
        .ok_or(DetectError::SteamNotFound)?;
    detect_game(config, &home)
}

/// Locates the game, honouring the overrides in `config`.
///
/// Order: the game path override, then the Steam root override, then every
/// Steam root found under `home`.
pub fn detect_game(config: &Config, home: &Path) -> Result<GameInstall, DetectError> {
    if let Some(path) = &config.game_path {
        return GameInstall::from_path(path);
    }

    let roots = match &config.steam_root {
        Some(root) => vec![root.clone()],
        None => steam::find_steam_roots(home),
    };
    if roots.is_empty() {
        return Err(DetectError::SteamNotFound);
    }

    for root in &roots {
        if let Some(install) = find_in_steam_root(root)? {
            tracing::info!(path = %install.root.display(), "found Street Fighter 6");
            return Ok(install);
        }
    }
    Err(DetectError::GameNotFound)
}

fn find_in_steam_root(steam_root: &Path) -> Result<Option<GameInstall>, DetectError> {
    let mut folders = steam::library_folders(steam_root)?;
    // Check libraries that claim to have the game first.
    folders.sort_by_key(|f| !f.app_ids.contains(&SF6_APP_ID));

    for folder in folders {
        let steamapps = folder.steamapps_dir();
        let manifest = match steam::read_app_manifest(&steamapps, SF6_APP_ID) {
            Ok(Some(manifest)) => manifest,
            Ok(None) => continue,
            Err(err) => {
                tracing::warn!(%err, "skipping unreadable app manifest");
                continue;
            }
        };
        let root = steamapps.join("common").join(&manifest.install_dir);
        if looks_like_game_dir(&root) {
            return Ok(Some(GameInstall {
                root,
                app_id: SF6_APP_ID,
                version_hint: manifest.build_id,
            }));
        }
        tracing::warn!(path = %root.display(), "app manifest found but game files are missing");
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const MANIFEST: &str = include_str!("../../../tests/fixtures/steam/appmanifest_1364780.acf");

    /// Creates a Steam root under `home` whose second library holds the game.
    fn fake_steam(home: &Path) -> PathBuf {
        let steam_root = home.join(".local/share/Steam");
        let library = home.join("games/SteamLibrary");
        fs::create_dir_all(steam_root.join("steamapps")).unwrap();
        fs::write(
            steam_root.join("steamapps/libraryfolders.vdf"),
            format!(
                r#""libraryfolders"
                {{
                    "0" {{ "path" "{}" "apps" {{ "228980" "1" }} }}
                    "1" {{ "path" "{}" "apps" {{ "1364780" "1" }} }}
                }}"#,
                steam_root.display(),
                library.display()
            ),
        )
        .unwrap();
        let game = library.join("steamapps/common/Street Fighter 6");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join(GAME_EXECUTABLE), b"").unwrap();
        fs::write(library.join("steamapps/appmanifest_1364780.acf"), MANIFEST).unwrap();
        game
    }

    #[test]
    fn detects_game_in_secondary_library() {
        let home = tempfile::tempdir().unwrap();
        let game = fake_steam(home.path());

        let install = detect_game(&Config::default(), home.path()).unwrap();
        assert_eq!(
            install.root.canonicalize().unwrap(),
            game.canonicalize().unwrap()
        );
        assert_eq!(install.app_id, SF6_APP_ID);
        assert_eq!(install.version_hint.as_deref(), Some("12345678"));
    }

    #[test]
    fn game_path_override_wins() {
        let home = tempfile::tempdir().unwrap();
        fake_steam(home.path());
        let custom = home.path().join("custom");
        fs::create_dir_all(&custom).unwrap();
        fs::write(custom.join(GAME_EXECUTABLE), b"").unwrap();

        let config = Config {
            game_path: Some(custom.clone()),
            ..Config::default()
        };
        assert_eq!(detect_game(&config, home.path()).unwrap().root, custom);
    }

    #[test]
    fn invalid_override_is_rejected() {
        let home = tempfile::tempdir().unwrap();
        let config = Config {
            game_path: Some(home.path().to_owned()),
            ..Config::default()
        };
        assert!(matches!(
            detect_game(&config, home.path()),
            Err(DetectError::InvalidOverride(_))
        ));
    }

    #[test]
    fn steam_root_override_is_used() {
        let home = tempfile::tempdir().unwrap();
        fake_steam(home.path());
        let config = Config {
            steam_root: Some(home.path().join(".local/share/Steam")),
            ..Config::default()
        };
        // An unrelated home with no Steam must not matter.
        let empty_home = tempfile::tempdir().unwrap();
        assert!(detect_game(&config, empty_home.path()).is_ok());
    }

    #[test]
    fn reports_missing_steam_and_game() {
        let home = tempfile::tempdir().unwrap();
        assert!(matches!(
            detect_game(&Config::default(), home.path()),
            Err(DetectError::SteamNotFound)
        ));

        let steam_root = home.path().join(".local/share/Steam/steamapps");
        fs::create_dir_all(&steam_root).unwrap();
        fs::write(
            steam_root.join("libraryfolders.vdf"),
            "\"libraryfolders\" {}",
        )
        .unwrap();
        assert!(matches!(
            detect_game(&Config::default(), home.path()),
            Err(DetectError::GameNotFound)
        ));
    }
}
