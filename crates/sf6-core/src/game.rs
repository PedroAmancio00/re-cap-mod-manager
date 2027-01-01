//! Detecting where a game is installed.

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::steam::{self, VdfError};
use crate::{Config, GameDefinition};

/// A located game installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInstall {
    pub game: &'static GameDefinition,
    /// Game directory, e.g. `<library>/steamapps/common/Street Fighter 6`.
    pub root: PathBuf,
    /// Steam build id, used later to detect game updates.
    pub version_hint: Option<String>,
}

/// Errors produced while locating the game.
#[derive(Debug, Error)]
pub enum DetectError {
    /// The configured override does not point at a game directory.
    #[error("{} does not contain {executable}", .path.display())]
    InvalidOverride {
        path: PathBuf,
        executable: &'static str,
    },
    /// No Steam installation was found.
    #[error("no Steam installation found")]
    SteamNotFound,
    /// Steam was found but the game is not installed in any library.
    #[error("{} (app {}) is not installed in any Steam library", .0.name, .0.steam_app_id)]
    GameNotFound(&'static GameDefinition),
    /// A Steam metadata file could not be read.
    #[error(transparent)]
    Vdf(#[from] VdfError),
}

impl GameInstall {
    /// Builds an install from a directory chosen by the user.
    pub fn from_path(game: &'static GameDefinition, root: &Path) -> Result<Self, DetectError> {
        if !looks_like_game_dir(game, root) {
            return Err(DetectError::InvalidOverride {
                path: root.to_owned(),
                executable: game.executable,
            });
        }
        Ok(Self {
            game,
            root: root.to_owned(),
            version_hint: None,
        })
    }
}

fn looks_like_game_dir(game: &GameDefinition, dir: &Path) -> bool {
    dir.join(game.executable).is_file()
}

/// Locates `game` for the current user, searching Steam roots under their
/// home directory.
pub fn detect_game_for_current_user(
    game: &'static GameDefinition,
    config: &Config,
) -> Result<GameInstall, DetectError> {
    let home = directories::BaseDirs::new()
        .map(|dirs| dirs.home_dir().to_owned())
        .ok_or(DetectError::SteamNotFound)?;
    detect_game(game, config, &home)
}

/// Locates `game`, honouring the overrides in `config`.
///
/// Order: the game path override, then the Steam root override, then every
/// Steam root found under `home`.
pub fn detect_game(
    game: &'static GameDefinition,
    config: &Config,
    home: &Path,
) -> Result<GameInstall, DetectError> {
    if let Some(path) = &config.game(game.id).game_path {
        return GameInstall::from_path(game, path);
    }

    let roots = match &config.steam_root {
        Some(root) => vec![root.clone()],
        None => steam::find_steam_roots(home),
    };
    if roots.is_empty() {
        return Err(DetectError::SteamNotFound);
    }

    for root in &roots {
        if let Some(install) = find_in_steam_root(game, root)? {
            tracing::info!(path = %install.root.display(), "found {}", game.name);
            return Ok(install);
        }
    }
    Err(DetectError::GameNotFound(game))
}

fn find_in_steam_root(
    game: &'static GameDefinition,
    steam_root: &Path,
) -> Result<Option<GameInstall>, DetectError> {
    let mut folders = steam::library_folders(steam_root)?;
    // Check libraries that claim to have the game first.
    folders.sort_by_key(|f| !f.app_ids.contains(&game.steam_app_id));

    for folder in folders {
        let steamapps = folder.steamapps_dir();
        let manifest = match steam::read_app_manifest(&steamapps, game.steam_app_id) {
            Ok(Some(manifest)) => manifest,
            Ok(None) => continue,
            Err(err) => {
                tracing::warn!(%err, "skipping unreadable app manifest");
                continue;
            }
        };
        let root = steamapps.join("common").join(&manifest.install_dir);
        if looks_like_game_dir(game, &root) {
            return Ok(Some(GameInstall {
                game,
                root,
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
    use crate::games::{GameId, RE4, SF6};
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
        fs::write(game.join(SF6.executable), b"").unwrap();
        fs::write(library.join("steamapps/appmanifest_1364780.acf"), MANIFEST).unwrap();
        game
    }

    #[test]
    fn detects_game_in_secondary_library() {
        let home = tempfile::tempdir().unwrap();
        let game = fake_steam(home.path());

        let install = detect_game(&SF6, &Config::default(), home.path()).unwrap();
        assert_eq!(
            install.root.canonicalize().unwrap(),
            game.canonicalize().unwrap()
        );
        assert_eq!(install.game, &SF6);
        assert_eq!(install.version_hint.as_deref(), Some("12345678"));
    }

    #[test]
    fn game_path_override_wins() {
        let home = tempfile::tempdir().unwrap();
        fake_steam(home.path());
        let custom = home.path().join("custom");
        fs::create_dir_all(&custom).unwrap();
        fs::write(custom.join(SF6.executable), b"").unwrap();

        let mut config = Config::default();
        config.game_mut(GameId::Sf6).game_path = Some(custom.clone());
        assert_eq!(
            detect_game(&SF6, &config, home.path()).unwrap().root,
            custom
        );
    }

    #[test]
    fn invalid_override_is_rejected() {
        let home = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.game_mut(GameId::Sf6).game_path = Some(home.path().to_owned());
        assert!(matches!(
            detect_game(&SF6, &config, home.path()),
            Err(DetectError::InvalidOverride { .. })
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
        assert!(detect_game(&SF6, &config, empty_home.path()).is_ok());
    }

    #[test]
    fn reports_missing_steam_and_game() {
        let home = tempfile::tempdir().unwrap();
        assert!(matches!(
            detect_game(&SF6, &Config::default(), home.path()),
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
            detect_game(&SF6, &Config::default(), home.path()),
            Err(DetectError::GameNotFound(_))
        ));
    }

    #[test]
    fn games_are_detected_independently() {
        let home = tempfile::tempdir().unwrap();
        let sf6 = fake_steam(home.path());
        // Only SF6 is installed.
        assert!(matches!(
            detect_game(&RE4, &Config::default(), home.path()),
            Err(DetectError::GameNotFound(game)) if game.id == GameId::Re4
        ));

        // Steam's folder for the remake has two spaces in its name.
        let steamapps = home.path().join("games/SteamLibrary/steamapps");
        let re4 = steamapps.join("common/RESIDENT EVIL 4  BIOHAZARD RE4");
        fs::create_dir_all(&re4).unwrap();
        fs::write(re4.join("re4.exe"), b"").unwrap();
        fs::write(
            steamapps.join("appmanifest_2050650.acf"),
            r#""AppState"
            {
                "appid" "2050650"
                "name" "Resident Evil 4"
                "installdir" "RESIDENT EVIL 4  BIOHAZARD RE4"
                "buildid" "777"
            }"#,
        )
        .unwrap();
        let install = detect_game(&RE4, &Config::default(), home.path()).unwrap();
        assert_eq!(install.game, &RE4);
        assert_eq!(install.version_hint.as_deref(), Some("777"));
        assert_eq!(
            install.root.canonicalize().unwrap(),
            re4.canonicalize().unwrap()
        );

        // A path set for one game does not apply to the other.
        let mut config = Config::default();
        config.game_mut(GameId::Re4).game_path = Some(re4.clone());
        let install = detect_game(&SF6, &config, home.path()).unwrap();
        assert_eq!(
            install.root.canonicalize().unwrap(),
            sf6.canonicalize().unwrap()
        );
    }
}
