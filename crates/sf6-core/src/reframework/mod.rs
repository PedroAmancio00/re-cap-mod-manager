//! Detecting REFramework and its Proton DLL override, and installing it
//! from GitHub (see [`install`]).

pub mod install;

use std::path::{Path, PathBuf};

use keyvalues_parser::Value;

use crate::steam::find_steam_roots;
use crate::{GameDefinition, GameInstall};

/// Proxy DLL REFramework installs into the game directory.
pub const REFRAMEWORK_DLL: &str = "dinput8.dll";

/// Launch options that make Proton load REFramework's `dinput8.dll`.
pub const RECOMMENDED_LAUNCH_OPTIONS: &str = "WINEDLLOVERRIDES=\"dinput8=n,b\" %command%";

/// Whether the DLL override is set in Steam's launch options for the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchOptionsStatus {
    Configured(String),
    /// Launch options exist but lack the override.
    Missing(String),
    /// No launch options found (or Steam's user config could not be read).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReframeworkStatus {
    pub installed: bool,
    pub launch_options: LaunchOptionsStatus,
}

/// Checks the game directory and every Steam user's `localconfig.vdf`.
/// Steam's configuration is only read, never modified.
pub fn reframework_status(game: &GameInstall, steam_roots: &[PathBuf]) -> ReframeworkStatus {
    let installed = game.root.join(REFRAMEWORK_DLL).is_file();
    let mut launch_options = LaunchOptionsStatus::Unknown;
    for root in steam_roots {
        for options in read_launch_options(game.game, root) {
            if has_override(&options) {
                return ReframeworkStatus {
                    installed,
                    launch_options: LaunchOptionsStatus::Configured(options),
                };
            }
            launch_options = LaunchOptionsStatus::Missing(options);
        }
    }
    ReframeworkStatus {
        installed,
        launch_options,
    }
}

/// Steam roots to check: the configured one, else those found under `home`.
pub fn steam_roots_for(configured: Option<&Path>, home: &Path) -> Vec<PathBuf> {
    match configured {
        Some(root) => vec![root.to_owned()],
        None => find_steam_roots(home),
    }
}

fn has_override(options: &str) -> bool {
    let compact: String = options
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
        .collect::<String>()
        .to_ascii_lowercase();
    compact.contains("winedlloverrides=")
        && compact
            .split("winedlloverrides=")
            .skip(1)
            .any(|rest| rest.starts_with("dinput8=n") || rest.contains(";dinput8=n"))
}

/// Launch options for the game from every `userdata/*/config/localconfig.vdf`.
fn read_launch_options(game: &GameDefinition, steam_root: &Path) -> Vec<String> {
    let Ok(users) = std::fs::read_dir(steam_root.join("userdata")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for user in users.flatten() {
        let path = user.path().join("config/localconfig.vdf");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(vdf) = keyvalues_parser::parse(&text) else {
            tracing::warn!(path = %path.display(), "could not parse localconfig.vdf");
            continue;
        };
        let root = keyvalues_parser::Vdf::from(vdf);
        let app_id = game.steam_app_id.to_string();
        let options = lookup(
            &root.value,
            &[
                "Software",
                "Valve",
                "Steam",
                "apps",
                &app_id,
                "LaunchOptions",
            ],
        );
        if let Some(options) = options.filter(|o| !o.trim().is_empty()) {
            found.push(options);
        }
    }
    found
}

/// Follows `keys` (case-insensitive) through nested objects to a string.
pub(crate) fn lookup(value: &Value<'_>, keys: &[&str]) -> Option<String> {
    let Some((first, rest)) = keys.split_first() else {
        return value.get_str().map(str::to_owned);
    };
    let obj = value.get_obj()?;
    obj.iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(first))
        .flat_map(|(_, values)| values.iter())
        .find_map(|v| lookup(v, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn localconfig(options: &str) -> String {
        format!(
            r#""UserLocalConfigStore"
            {{
                "Software" {{ "Valve" {{ "Steam" {{ "Apps" {{
                    "1364780" {{ "LaunchOptions" "{}" "cloud" {{ }} }}
                }} }} }} }}
            }}"#,
            options.replace('"', "\\\"")
        )
    }

    fn setup(options: Option<&str>, with_dll: bool) -> (tempfile::TempDir, GameInstall) {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        std::fs::create_dir_all(&game).unwrap();
        if with_dll {
            std::fs::write(game.join(REFRAMEWORK_DLL), b"").unwrap();
        }
        if let Some(options) = options {
            let cfg = dir.path().join("steam/userdata/123/config");
            std::fs::create_dir_all(&cfg).unwrap();
            std::fs::write(cfg.join("localconfig.vdf"), localconfig(options)).unwrap();
        }
        let install = GameInstall {
            game: &crate::games::SF6,
            root: game,
            version_hint: None,
        };
        (dir, install)
    }

    #[test]
    fn detects_configured_override() {
        let (dir, game) = setup(Some(RECOMMENDED_LAUNCH_OPTIONS), true);
        let status = reframework_status(&game, &[dir.path().join("steam")]);
        assert!(status.installed);
        assert_eq!(
            status.launch_options,
            LaunchOptionsStatus::Configured(RECOMMENDED_LAUNCH_OPTIONS.into())
        );
    }

    #[test]
    fn detects_missing_override_and_absent_config() {
        let (dir, game) = setup(Some("gamemoderun %command%"), false);
        let status = reframework_status(&game, &[dir.path().join("steam")]);
        assert!(!status.installed);
        assert_eq!(
            status.launch_options,
            LaunchOptionsStatus::Missing("gamemoderun %command%".into())
        );

        let (dir, game) = setup(None, false);
        let status = reframework_status(&game, &[dir.path().join("steam")]);
        assert_eq!(status.launch_options, LaunchOptionsStatus::Unknown);
    }

    #[test]
    fn override_variants() {
        assert!(has_override("WINEDLLOVERRIDES=\"dinput8=n,b\" %command%"));
        assert!(has_override(
            "WINEDLLOVERRIDES='d3d11=n;dinput8=n,b' mangohud %command%"
        ));
        assert!(!has_override("WINEDLLOVERRIDES=\"d3d11=n\" %command%"));
        assert!(!has_override("%command% -dinput8"));
    }
}
