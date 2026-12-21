//! Profiles: which mods are enabled, and in what load order.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::APP_DIR_NAME;
use crate::model::{Mod, ModId};

/// Name of the profile used when none was chosen.
pub const DEFAULT_PROFILE: &str = "Default";

/// One mod in a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileEntry {
    pub mod_id: ModId,
    pub enabled: bool,
}

/// A named set of mods; entry order is the load order (later wins).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub entries: Vec<ProfileEntry>,
}

/// Errors produced while loading or saving profiles.
#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("could not determine the user's data directory")]
    NoDataDir,
    #[error("failed to access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid profile {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("profile names cannot be empty")]
    EmptyName,
    #[error("a profile named \"{0}\" already exists")]
    AlreadyExists(String),
    #[error("no profile named \"{0}\"")]
    NotFound(String),
    #[error("the last profile cannot be deleted")]
    LastProfile,
}

/// Default directory: `$XDG_DATA_HOME/sf6-mod-manager/profiles`.
pub fn default_profiles_dir() -> Result<PathBuf, ProfileError> {
    directories::ProjectDirs::from("", "", APP_DIR_NAME)
        .map(|dirs| dirs.data_dir().join("profiles"))
        .ok_or(ProfileError::NoDataDir)
}

/// File name for a profile: a lower-case slug of its name plus `.toml`.
pub fn profile_file_name(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    format!("{}.toml", if slug.is_empty() { "profile" } else { slug })
}

impl Profile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            entries: Vec::new(),
        }
    }

    /// Loads `path`; a missing file gives an empty profile called `name`.
    pub fn load_or_new(path: &Path, name: &str) -> Result<Self, ProfileError> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| ProfileError::Parse {
                path: path.to_owned(),
                message: e.to_string(),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::new(name)),
            Err(source) => Err(ProfileError::Io {
                path: path.to_owned(),
                source,
            }),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), ProfileError> {
        let io_err = |source| ProfileError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io_err)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| ProfileError::Parse {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        std::fs::write(path, text).map_err(io_err)
    }

    /// Makes the entries match the library: drops removed mods and appends
    /// new ones (disabled) at the end. Returns whether anything changed.
    pub fn sync(&mut self, mods: &[Mod]) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| mods.iter().any(|m| m.id == e.mod_id));
        let removed = before != self.entries.len();

        let mut added = false;
        for m in mods {
            if !self.entries.iter().any(|e| e.mod_id == m.id) {
                self.entries.push(ProfileEntry {
                    mod_id: m.id.clone(),
                    enabled: false,
                });
                added = true;
            }
        }
        removed || added
    }

    /// Enabled mods in load order.
    pub fn enabled_mods(&self, mods: &[Mod]) -> Vec<Mod> {
        self.entries
            .iter()
            .filter(|e| e.enabled)
            .filter_map(|e| mods.iter().find(|m| m.id == e.mod_id).cloned())
            .collect()
    }

    pub fn is_enabled(&self, id: &ModId) -> bool {
        self.entries.iter().any(|e| &e.mod_id == id && e.enabled)
    }
}

/// The profiles saved in a directory, one TOML file each.
#[derive(Debug, Clone)]
pub struct ProfileStore {
    dir: PathBuf,
}

impl ProfileStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_for(&self, name: &str) -> PathBuf {
        self.dir.join(profile_file_name(name))
    }

    /// All profiles, sorted by name. Creates the default profile if none exist.
    pub fn list(&self) -> Result<Vec<Profile>, ProfileError> {
        let mut profiles = Vec::new();
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => {
                entries
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|source| ProfileError::Io {
                        path: self.dir.clone(),
                        source,
                    })?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(source) => {
                return Err(ProfileError::Io {
                    path: self.dir.clone(),
                    source,
                })
            }
        };
        for entry in entries {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "toml") {
                match Profile::load_or_new(&path, "") {
                    Ok(profile) if !profile.name.trim().is_empty() => profiles.push(profile),
                    Ok(_) => tracing::warn!(path = %path.display(), "skipping unnamed profile"),
                    Err(err) => tracing::warn!(%err, "skipping unreadable profile"),
                }
            }
        }
        if profiles.is_empty() {
            let profile = Profile::new(DEFAULT_PROFILE);
            profile.save(&self.path_for(&profile.name))?;
            profiles.push(profile);
        }
        profiles.sort_by_key(|p| p.name.to_lowercase());
        Ok(profiles)
    }

    /// Loads a profile by name.
    pub fn load(&self, name: &str) -> Result<Profile, ProfileError> {
        let path = self.path_for(name);
        if !path.is_file() {
            return Err(ProfileError::NotFound(name.to_owned()));
        }
        Profile::load_or_new(&path, name)
    }

    /// Saves a profile under its own name.
    pub fn save(&self, profile: &Profile) -> Result<(), ProfileError> {
        profile.save(&self.path_for(&profile.name))
    }

    fn check_new_name(&self, name: &str) -> Result<String, ProfileError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ProfileError::EmptyName);
        }
        if self.path_for(name).exists() {
            return Err(ProfileError::AlreadyExists(name.to_owned()));
        }
        Ok(name.to_owned())
    }

    /// Creates an empty profile; mods are added by [`Profile::sync`].
    pub fn create(&self, name: &str) -> Result<Profile, ProfileError> {
        let profile = Profile::new(self.check_new_name(name)?);
        self.save(&profile)?;
        Ok(profile)
    }

    /// Copies `source` under a new name.
    pub fn duplicate(&self, source: &str, new_name: &str) -> Result<Profile, ProfileError> {
        let mut profile = self.load(source)?;
        profile.name = self.check_new_name(new_name)?;
        self.save(&profile)?;
        Ok(profile)
    }

    /// Renames a profile, keeping its entries.
    pub fn rename(&self, old: &str, new_name: &str) -> Result<Profile, ProfileError> {
        let mut profile = self.load(old)?;
        let new_name = new_name.trim();
        let same_file = profile_file_name(old) == profile_file_name(new_name);
        profile.name = if same_file {
            if new_name.is_empty() {
                return Err(ProfileError::EmptyName);
            }
            new_name.to_owned()
        } else {
            self.check_new_name(new_name)?
        };
        self.save(&profile)?;
        if !same_file {
            let old_path = self.path_for(old);
            std::fs::remove_file(&old_path).map_err(|source| ProfileError::Io {
                path: old_path,
                source,
            })?;
        }
        Ok(profile)
    }

    /// Deletes a profile; the last remaining one cannot be deleted.
    pub fn delete(&self, name: &str) -> Result<(), ProfileError> {
        if self.list()?.len() <= 1 {
            return Err(ProfileError::LastProfile);
        }
        let path = self.path_for(name);
        if !path.is_file() {
            return Err(ProfileError::NotFound(name.to_owned()));
        }
        std::fs::remove_file(&path).map_err(|source| ProfileError::Io { path, source })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, ModKind};

    fn m(id: &str) -> Mod {
        Mod {
            id: ModId(id.into()),
            name: id.into(),
            author: None,
            version: None,
            description: None,
            category: Category::Other,
            kind: ModKind::Pak,
            source_archive: String::new(),
            screenshot: None,
            files: Vec::new(),
        }
    }

    #[test]
    fn sync_adds_and_removes() {
        let mut profile = Profile::new(DEFAULT_PROFILE);
        assert!(profile.sync(&[m("a"), m("b")]));
        profile.entries[1].enabled = true;
        assert!(!profile.sync(&[m("a"), m("b")]));
        assert!(profile.sync(&[m("b"), m("c")]));
        let ids: Vec<_> = profile
            .entries
            .iter()
            .map(|e| e.mod_id.0.as_str())
            .collect();
        assert_eq!(ids, ["b", "c"]);
        assert!(profile.is_enabled(&ModId("b".into())));
        assert_eq!(profile.enabled_mods(&[m("c"), m("b")]), vec![m("b")]);
    }

    #[test]
    fn store_manages_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(dir.path().join("profiles"));
        let names = |store: &ProfileStore| -> Vec<String> {
            store.list().unwrap().into_iter().map(|p| p.name).collect()
        };

        assert_eq!(names(&store), [DEFAULT_PROFILE]);
        assert!(matches!(
            store.delete(DEFAULT_PROFILE),
            Err(ProfileError::LastProfile)
        ));

        let mut online = store.create("Online safe").unwrap();
        online.sync(&[m("a")]);
        online.entries[0].enabled = true;
        store.save(&online).unwrap();
        assert!(matches!(
            store.create(" online SAFE "),
            Err(ProfileError::AlreadyExists(_))
        ));
        assert!(matches!(store.create("  "), Err(ProfileError::EmptyName)));

        let copy = store.duplicate("Online safe", "Casual").unwrap();
        assert_eq!(copy.entries, online.entries);

        store.rename("Casual", "Fun").unwrap();
        store.rename("Fun", "FUN").unwrap();
        assert_eq!(names(&store), ["Default", "FUN", "Online safe"]);
        assert_eq!(store.load("fun").unwrap().entries, online.entries);
        assert!(matches!(
            store.rename("FUN", "Default"),
            Err(ProfileError::AlreadyExists(_))
        ));

        store.delete("FUN").unwrap();
        assert!(matches!(store.load("FUN"), Err(ProfileError::NotFound(_))));
        assert_eq!(names(&store), ["Default", "Online safe"]);
    }

    #[test]
    fn round_trips_and_names_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(profile_file_name("My Profile!"));
        assert!(path.ends_with("my-profile.toml"));
        assert_eq!(Profile::load_or_new(&path, "x").unwrap(), Profile::new("x"));

        let mut profile = Profile::new("My Profile!");
        profile.sync(&[m("a")]);
        profile.save(&path).unwrap();
        assert_eq!(Profile::load_or_new(&path, "x").unwrap(), profile);
    }
}
