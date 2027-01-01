//! Detecting whether a game is running, so that the game's files
//! are not changed under it.
//!
//! Outside a sandbox the process list (`/proc`) is the source of truth: the
//! game runs under Proton as its Windows executable. Inside Flatpak the host's
//! processes are hidden, so Steam's `registry.vdf` is read instead: Steam sets
//! `apps/<app id>/Running` to `1` while a game runs.

use std::fs;
use std::path::{Path, PathBuf};

use crate::reframework::lookup;
use crate::GameDefinition;

/// How the running game was noticed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunningGame {
    /// A process of the game, with its pid.
    Process(u32),
    /// Steam's registry says the game is running.
    SteamRegistry(PathBuf),
}

/// Where to look; [`RunningCheck::system`] for the real system.
#[derive(Debug, Clone)]
pub struct RunningCheck {
    pub game: &'static GameDefinition,
    pub proc_root: PathBuf,
    /// Whether host processes are hidden (Flatpak), so `/proc` cannot tell.
    pub sandboxed: bool,
    pub registry_files: Vec<PathBuf>,
}

impl RunningCheck {
    /// The checks for `game` on this system and the user's home folder.
    pub fn system(game: &'static GameDefinition, home: &Path) -> Self {
        Self {
            game,
            proc_root: PathBuf::from("/proc"),
            sandboxed: Path::new("/.flatpak-info").exists(),
            registry_files: vec![
                home.join(".steam/registry.vdf"),
                home.join(".var/app/com.valvesoftware.Steam/.steam/registry.vdf"),
            ],
        }
    }

    /// Whether the game is running, and how that was seen.
    pub fn detect(&self) -> Option<RunningGame> {
        if let Some(pid) = find_game_process(self.game, &self.proc_root) {
            return Some(RunningGame::Process(pid));
        }
        if !self.sandboxed {
            // The process list is complete, so a leftover "Running" flag in
            // Steam's registry (after a crash) must not lock the app.
            return None;
        }
        self.registry_files
            .iter()
            .find(|path| registry_says_running(self.game, path))
            .map(|path| RunningGame::SteamRegistry(path.clone()))
    }
}

/// The pid of a process running the game's executable, if any.
pub fn find_game_process(game: &GameDefinition, proc_root: &Path) -> Option<u32> {
    let entries = fs::read_dir(proc_root).ok()?;
    let mut pids: Vec<u32> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    pids.into_iter()
        .find(|pid| is_game_process(game, &proc_root.join(pid.to_string())))
}

fn is_game_process(game: &GameDefinition, dir: &Path) -> bool {
    let Ok(cmdline) = fs::read(dir.join("cmdline")) else {
        return false;
    };
    // Wine passes Windows paths, so split on both separators.
    cmdline
        .split(|&b| b == 0)
        .filter(|arg| !arg.is_empty())
        .any(|arg| {
            let arg = String::from_utf8_lossy(arg);
            arg.rsplit(['/', '\\'])
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case(game.executable))
        })
}

fn registry_says_running(game: &GameDefinition, path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(vdf) = keyvalues_parser::parse(&text) else {
        tracing::warn!(path = %path.display(), "could not parse Steam's registry.vdf");
        return false;
    };
    let root = keyvalues_parser::Vdf::from(vdf);
    let app_id = game.steam_app_id.to_string();
    let base = ["HKCU", "Software", "Valve", "Steam"];
    let running = lookup(
        &root.value,
        &[&base[..], &["apps", &app_id, "Running"]].concat(),
    );
    let running_app = lookup(&root.value, &[&base[..], &["RunningAppID"]].concat());
    running.as_deref() == Some("1") || running_app.as_deref() == Some(app_id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{RE4, SF6};

    fn process(proc_root: &Path, pid: u32, args: &[&str]) {
        let dir = proc_root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let mut cmdline = args.join("\0").into_bytes();
        cmdline.push(0);
        fs::write(dir.join("cmdline"), cmdline).unwrap();
    }

    fn registry(path: &Path, running: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            format!(
                "\"Registry\"\n{{\n\t\"HKCU\"\n\t{{\n\t\t\"Software\"\n\t\t{{\n\t\t\t\"Valve\"\n\t\t\t{{\n\t\t\t\t\"Steam\"\n\t\t\t\t{{\n\t\t\t\t\t\"RunningAppID\"\t\t\"0\"\n\t\t\t\t\t\"apps\"\n\t\t\t\t\t{{\n\t\t\t\t\t\t\"1364780\"\n\t\t\t\t\t\t{{\n\t\t\t\t\t\t\t\"Running\"\t\t\"{running}\"\n\t\t\t\t\t\t}}\n\t\t\t\t\t}}\n\t\t\t\t}}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n"
            ),
        )
        .unwrap();
    }

    fn check(dir: &Path, sandboxed: bool) -> RunningCheck {
        RunningCheck {
            game: &SF6,
            proc_root: dir.join("proc"),
            sandboxed,
            registry_files: vec![dir.join("home/.steam/registry.vdf")],
        }
    }

    #[test]
    fn finds_the_proton_process() {
        let dir = tempfile::tempdir().unwrap();
        let proc_root = dir.path().join("proc");
        process(&proc_root, 10, &["/usr/bin/steam"]);
        process(&proc_root, 20, &["re-cap-mod-manager"]);
        fs::create_dir_all(proc_root.join("self")).unwrap();
        assert_eq!(check(dir.path(), false).detect(), None);

        process(
            &proc_root,
            4242,
            &[
                "Z:\\home\\me\\.local\\share\\Steam\\steamapps\\common\\Street Fighter 6\\StreetFighter6.exe",
            ],
        );
        assert_eq!(
            check(dir.path(), false).detect(),
            Some(RunningGame::Process(4242))
        );
        // Another game running does not count.
        let mut other = check(dir.path(), false);
        other.game = &RE4;
        assert_eq!(other.detect(), None);
    }

    #[test]
    fn steam_registry_is_used_only_in_a_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("proc")).unwrap();
        let path = dir.path().join("home/.steam/registry.vdf");
        registry(&path, "1");

        // Outside a sandbox a stale flag is ignored.
        assert_eq!(check(dir.path(), false).detect(), None);
        assert_eq!(
            check(dir.path(), true).detect(),
            Some(RunningGame::SteamRegistry(path.clone()))
        );
        registry(&path, "0");
        assert_eq!(check(dir.path(), true).detect(), None);
    }
}
