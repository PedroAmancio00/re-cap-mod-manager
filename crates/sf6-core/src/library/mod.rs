//! The managed mod library: importing, listing and removing mods.
//!
//! Layout under the library root (`$XDG_DATA_HOME/sf6-mod-manager/mods`):
//!
//! ```text
//! <mod_id>/mod.toml          metadata (see [`Mod`])
//! <mod_id>/files/...         normalized mod files (`*.pak`, `natives/`, `reframework/`)
//! <mod_id>/screenshot.<ext>  optional preview image
//! .import-*/                 staging directories of imports in progress
//! ```

mod analyze;
mod category;
mod extract;
mod modinfo;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

pub use analyze::MODINFO_FILE;
pub use category::guess_category;
pub use extract::{ArchiveFormat, MAX_ENTRIES, MAX_EXTRACTED_BYTES};
pub use modinfo::ModInfo;

use crate::config::APP_DIR_NAME;
use crate::model::{Mod, ModId};

const MOD_FILE: &str = "mod.toml";
const FILES_DIR: &str = "files";
const STAGING_PREFIX: &str = ".import-";

/// Errors produced while importing or reading mods.
#[derive(Debug, Error)]
pub enum ImportError {
    #[error("could not determine the user's data directory")]
    NoDataDir,
    #[error("failed to access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to read archive {path}: {message}")]
    Archive { path: PathBuf, message: String },
    #[error("unsupported file type: {0} (expected .zip, .7z or a folder)")]
    UnsupportedSource(PathBuf),
    #[error("archive entry escapes the target folder: {0}")]
    UnsafePath(String),
    #[error("archive is too large to extract safely")]
    ArchiveTooLarge,
    #[error("no mod content found (expected natives/, reframework/ or .pak files)")]
    NoModContent,
    #[error("invalid mod metadata in {path}: {message}")]
    Metadata { path: PathBuf, message: String },
    #[error("no mod with id {0}")]
    NotFound(ModId),
}

impl ImportError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }

    pub(crate) fn archive(path: &Path, err: impl std::fmt::Display) -> Self {
        Self::Archive {
            path: path.to_owned(),
            message: err.to_string(),
        }
    }
}

/// The on-disk mod library.
#[derive(Debug, Clone)]
pub struct ModLibrary {
    root: PathBuf,
}

impl ModLibrary {
    /// Opens a library rooted at `root`; the directory is created on demand.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Default location: `$XDG_DATA_HOME/sf6-mod-manager/mods`.
    pub fn default_root() -> Result<PathBuf, ImportError> {
        directories::ProjectDirs::from("", "", APP_DIR_NAME)
            .map(|dirs| dirs.data_dir().join("mods"))
            .ok_or(ImportError::NoDataDir)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Directory holding a mod's normalized files.
    pub fn files_dir(&self, id: &ModId) -> PathBuf {
        self.root.join(&id.0).join(FILES_DIR)
    }

    /// Imports a `.zip`, `.7z` or folder. One source may contain several mods
    /// (Fluffy-style variants); all are imported, or none on error.
    pub fn import(&self, source: &Path) -> Result<Vec<Mod>, ImportError> {
        fs::create_dir_all(&self.root).map_err(|e| ImportError::io(&self.root, e))?;
        let staging = tempfile::Builder::new()
            .prefix(STAGING_PREFIX)
            .tempdir_in(&self.root)
            .map_err(|e| ImportError::io(&self.root, e))?;

        let scan_root = if source.is_dir() {
            source.to_path_buf()
        } else {
            let format = ArchiveFormat::from_path(source)
                .ok_or_else(|| ImportError::UnsupportedSource(source.to_owned()))?;
            let dest = staging.path().join("extracted");
            fs::create_dir(&dest).map_err(|e| ImportError::io(&dest, e))?;
            extract::extract(source, format, &dest)?;
            dest
        };

        let source_name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let source_stem = source
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let roots = analyze::find_mod_roots(&scan_root)?;
        let mut taken = self.existing_ids()?;
        let built = staging.path().join("mods");
        let mut mods = Vec::with_capacity(roots.len());

        for root in roots {
            let dir_name = (root.dir != scan_root)
                .then(|| root.dir.file_name())
                .flatten()
                .map(|n| n.to_string_lossy().into_owned());
            let name = root
                .info
                .name
                .clone()
                .or_else(|| dir_name.clone())
                .unwrap_or_else(|| source_stem.clone());

            let category = guess_category(
                [Some(name.as_str()), dir_name.as_deref(), Some(&source_stem)]
                    .into_iter()
                    .flatten(),
                root.files.iter().map(|f| f.0.as_str()),
            );

            let id = unique_id(&slug(&name), &mut taken);
            let mod_dir = built.join(&id.0);
            for file in &root.files {
                let from = analyze::source_path(&root.dir, file);
                let to = mod_dir.join(FILES_DIR).join(&file.0);
                copy_file(&from, &to)?;
            }
            let screenshot = copy_screenshot(&root.dir, root.info.screenshot.as_deref(), &mod_dir)?;

            let entry = Mod {
                id,
                name,
                author: root.info.author,
                version: root.info.version,
                description: root.info.description,
                category,
                kind: root.kind,
                source_archive: source_name.clone(),
                screenshot,
                files: root.files,
            };
            write_mod_file(&mod_dir, &entry)?;
            mods.push(entry);
        }

        self.commit(&built, &mods)?;
        for m in &mods {
            tracing::info!(id = %m.id, kind = ?m.kind, "imported mod");
        }
        Ok(mods)
    }

    /// Moves built mods into the library; on failure removes the ones moved.
    fn commit(&self, built: &Path, mods: &[Mod]) -> Result<(), ImportError> {
        let mut moved: Vec<PathBuf> = Vec::new();
        for m in mods {
            let from = built.join(&m.id.0);
            let to = self.root.join(&m.id.0);
            if let Err(e) = fs::rename(&from, &to) {
                for dir in moved {
                    let _ = fs::remove_dir_all(dir);
                }
                return Err(ImportError::io(&to, e));
            }
            moved.push(to);
        }
        Ok(())
    }

    /// All mods in the library, sorted by name. Unreadable entries are skipped
    /// with a warning.
    pub fn list(&self) -> Result<Vec<Mod>, ImportError> {
        let mut mods = Vec::new();
        for id in self.existing_ids()? {
            match self.get(&id) {
                Ok(m) => mods.push(m),
                Err(err) => tracing::warn!(%err, "skipping unreadable mod"),
            }
        }
        mods.sort_by_key(|m| m.name.to_lowercase());
        Ok(mods)
    }

    /// Reads one mod's metadata.
    pub fn get(&self, id: &ModId) -> Result<Mod, ImportError> {
        let path = self.mod_dir(id)?.join(MOD_FILE);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ImportError::NotFound(id.clone()))
            }
            Err(e) => return Err(ImportError::io(&path, e)),
        };
        toml::from_str(&text).map_err(|e| ImportError::Metadata {
            path,
            message: e.to_string(),
        })
    }

    /// Deletes a mod and its files from the library.
    pub fn remove(&self, id: &ModId) -> Result<(), ImportError> {
        let dir = self.mod_dir(id)?;
        if !dir.join(MOD_FILE).is_file() {
            return Err(ImportError::NotFound(id.clone()));
        }
        fs::remove_dir_all(&dir).map_err(|e| ImportError::io(&dir, e))
    }

    fn mod_dir(&self, id: &ModId) -> Result<PathBuf, ImportError> {
        // Ids are slugs; reject anything that could leave the library.
        let valid = !id.0.is_empty()
            && !id.0.starts_with('.')
            && id
                .0
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !valid {
            return Err(ImportError::NotFound(id.clone()));
        }
        Ok(self.root.join(&id.0))
    }

    fn existing_ids(&self) -> Result<HashSet<ModId>, ImportError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashSet::new()),
            Err(e) => return Err(ImportError::io(&self.root, e)),
        };
        let mut ids = HashSet::new();
        for entry in entries {
            let entry = entry.map_err(|e| ImportError::io(&self.root, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with('.') && entry.path().join(MOD_FILE).is_file() {
                ids.insert(ModId(name));
            }
        }
        Ok(ids)
    }
}

/// Lower-case ASCII slug of `name`, at most 48 characters.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let mut out: String = out.trim_end_matches('-').chars().take(48).collect();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "mod".to_owned()
    } else {
        out
    }
}

fn unique_id(base: &str, taken: &mut HashSet<ModId>) -> ModId {
    let mut candidate = ModId(base.to_owned());
    let mut n = 2;
    while taken.contains(&candidate) {
        candidate = ModId(format!("{base}-{n}"));
        n += 1;
    }
    taken.insert(candidate.clone());
    candidate
}

fn copy_file(from: &Path, to: &Path) -> Result<(), ImportError> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| ImportError::io(parent, e))?;
    }
    fs::copy(from, to).map_err(|e| ImportError::io(from, e))?;
    Ok(())
}

/// Copies the screenshot named in `modinfo.ini` next to `mod.toml`.
/// Missing or unsafe paths are ignored with a warning.
fn copy_screenshot(
    root_dir: &Path,
    screenshot: Option<&str>,
    mod_dir: &Path,
) -> Result<Option<String>, ImportError> {
    let Some(name) = screenshot else {
        return Ok(None);
    };
    let relative = Path::new(name);
    let safe = relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    let source = root_dir.join(relative);
    if !safe || !source.is_file() {
        tracing::warn!(screenshot = name, "screenshot not found; ignoring");
        return Ok(None);
    }
    let ext = relative
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "png".into());
    let file_name = format!("screenshot.{ext}");
    copy_file(&source, &mod_dir.join(&file_name))?;
    Ok(Some(file_name))
}

fn write_mod_file(mod_dir: &Path, entry: &Mod) -> Result<(), ImportError> {
    let path = mod_dir.join(MOD_FILE);
    let text = toml::to_string_pretty(entry).map_err(|e| ImportError::Metadata {
        path: path.clone(),
        message: e.to_string(),
    })?;
    fs::create_dir_all(mod_dir).map_err(|e| ImportError::io(mod_dir, e))?;
    fs::write(&path, text).map_err(|e| ImportError::io(&path, e))
}

#[cfg(test)]
mod tests;
