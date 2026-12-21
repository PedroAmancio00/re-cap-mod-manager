//! Finding Steam installation roots on Linux.

use std::path::{Path, PathBuf};

/// Locations where Steam may be installed, relative to the home directory,
/// in order of preference.
const ROOT_CANDIDATES: &[&str] = &[
    ".local/share/Steam",
    ".steam/steam",
    ".steam/root",
    // Flatpak (com.valvesoftware.Steam).
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ".var/app/com.valvesoftware.Steam/data/Steam",
    // Snap.
    "snap/steam/common/.local/share/Steam",
];

/// All candidate Steam roots under `home`, whether they exist or not.
pub fn candidate_steam_roots(home: &Path) -> Vec<PathBuf> {
    ROOT_CANDIDATES.iter().map(|rel| home.join(rel)).collect()
}

/// Existing Steam roots under `home`, de-duplicated after resolving
/// symlinks (`~/.steam/steam` usually links to `~/.local/share/Steam`).
///
/// A directory counts as a Steam root when it contains
/// `steamapps/libraryfolders.vdf`.
pub fn find_steam_roots(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for candidate in candidate_steam_roots(home) {
        if !candidate.join("steamapps/libraryfolders.vdf").is_file() {
            continue;
        }
        let resolved = candidate.canonicalize().unwrap_or(candidate);
        if !found.contains(&resolved) {
            tracing::debug!(root = %resolved.display(), "found Steam root");
            found.push(resolved);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn make_root(path: &Path) {
        fs::create_dir_all(path.join("steamapps")).unwrap();
        fs::write(
            path.join("steamapps/libraryfolders.vdf"),
            "\"libraryfolders\" {}",
        )
        .unwrap();
    }

    #[test]
    fn finds_native_and_flatpak_roots() {
        let home = tempfile::tempdir().unwrap();
        make_root(&home.path().join(".local/share/Steam"));
        make_root(
            &home
                .path()
                .join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        );
        // Exists but is not a Steam root.
        fs::create_dir_all(home.path().join(".steam/root")).unwrap();

        let roots = find_steam_roots(home.path());
        assert_eq!(roots.len(), 2);
        assert!(roots[0].ends_with(".local/share/Steam"));
        assert!(roots[1].ends_with("com.valvesoftware.Steam/.local/share/Steam"));
    }

    #[test]
    fn deduplicates_symlinked_roots() {
        let home = tempfile::tempdir().unwrap();
        let real = home.path().join(".local/share/Steam");
        make_root(&real);
        fs::create_dir_all(home.path().join(".steam")).unwrap();
        std::os::unix::fs::symlink(&real, home.path().join(".steam/steam")).unwrap();
        std::os::unix::fs::symlink(&real, home.path().join(".steam/root")).unwrap();

        assert_eq!(find_steam_roots(home.path()).len(), 1);
    }

    #[test]
    fn no_roots_in_empty_home() {
        let home = tempfile::tempdir().unwrap();
        assert!(find_steam_roots(home.path()).is_empty());
    }
}
