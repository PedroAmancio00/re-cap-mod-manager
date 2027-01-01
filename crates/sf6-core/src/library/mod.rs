//! The managed mod library: importing, listing and removing mods.
//!
//! Layout under the library root (`$XDG_DATA_HOME/sf6-mod-manager/mods`):
//!
//! ```text
//! <mod_id>/mod.toml                  metadata (see [`Mod`])
//! <mod_id>/options/<option_id>/...   normalized files of each option
//!                                    (`*.pak`, `natives/`, `reframework/`)
//! <mod_id>/screenshot.<ext>          optional preview image
//! .import-*/                         staging directories of imports in progress
//! ```
//!
//! Mods imported before options existed kept their files in `<mod_id>/files/`;
//! they are moved to `options/main/` the first time they are read.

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
use crate::model::{Category, Mod, ModFile, ModId, ModKind, ModOption, OptionRole};

const MOD_FILE: &str = "mod.toml";
const OPTIONS_DIR: &str = "options";
/// Files directory of mods imported before options existed.
const LEGACY_FILES_DIR: &str = "files";
/// Option id given to the single option of a migrated mod.
const LEGACY_OPTION_ID: &str = "main";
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
    #[error("unsupported file type: {0} (expected .zip, .7z, .rar or a folder)")]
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

    /// Directory holding the normalized files of one option of a mod.
    pub fn option_dir(&self, id: &ModId, option: &str) -> PathBuf {
        self.root.join(&id.0).join(OPTIONS_DIR).join(option)
    }

    /// Imports a `.zip`, `.7z`, `.rar` or folder as one mod. Fluffy-style variant and
    /// addon folders inside it become options of that mod. Returns the
    /// imported mods (currently always one); nothing is kept on error.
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

        let fallback_name = clean_download_name(&source_stem);
        let dir_name = |dir: &Path| {
            (dir != scan_root)
                .then(|| dir.file_name())
                .flatten()
                .map(|n| n.to_string_lossy().into_owned())
        };

        // Metadata of the whole mod: from the nearest `modinfo.ini` enclosing
        // all option folders, or else from what the options agree on.
        let common = common_ancestor(roots.iter().map(|r| r.dir.as_path()));
        let outer = if roots.len() > 1 {
            enclosing_modinfo(&common, &scan_root)?
        } else {
            None
        };
        let (outer_dir, outer_info) = outer.unzip();
        let outer_info = outer_info.unwrap_or_default();

        let name = if roots.len() == 1 {
            roots[0]
                .info
                .name
                .clone()
                .or_else(|| dir_name(&roots[0].dir))
                .unwrap_or_else(|| fallback_name.clone())
        } else {
            outer_info
                .name
                .clone()
                .or_else(|| dir_name(&common))
                .unwrap_or_else(|| fallback_name.clone())
        };
        let agreed = |field: fn(&ModInfo) -> Option<&String>| {
            let first = field(&roots[0].info)?;
            roots
                .iter()
                .all(|r| field(&r.info) == Some(first))
                .then(|| first.clone())
        };
        let author = outer_info
            .author
            .clone()
            .or_else(|| agreed(|i| i.author.as_ref()));
        let version = outer_info
            .version
            .clone()
            .or_else(|| agreed(|i| i.version.as_ref()));
        let description = outer_info
            .description
            .clone()
            .or_else(|| agreed(|i| i.description.as_ref()));

        let mut category_names = vec![name.clone(), fallback_name.clone()];
        let mut variants = Vec::new();
        let mut addons = Vec::new();
        let mut option_ids = HashSet::new();
        let mut screenshot_source = outer_dir.zip(outer_info.screenshot.clone());

        let id = unique_id(&slug(&name), &mut taken);
        let mod_dir = built.join(&id.0);

        for root in &roots {
            let folder = dir_name(&root.dir);
            let option_name = if roots.len() == 1 {
                name.clone()
            } else {
                root.info
                    .name
                    .clone()
                    .or_else(|| folder.clone())
                    .unwrap_or_else(|| name.clone())
            };
            category_names.push(option_name.clone());
            category_names.extend(folder.clone());

            let looks_like_addon = roots.len() > 1
                && (is_addon_name(&option_name) || folder.as_deref().is_some_and(is_addon_name));
            let option_id = unique_option_id(&slug(&option_name), &mut option_ids);
            let option_dir = mod_dir.join(OPTIONS_DIR).join(&option_id);
            for file in &root.files {
                let from = analyze::source_path(&root.dir, file);
                copy_file(&from, &option_dir.join(&file.0))?;
            }
            if screenshot_source.is_none() {
                screenshot_source = root.info.screenshot.clone().map(|s| (root.dir.clone(), s));
            }

            let option = ModOption {
                id: option_id,
                name: option_name,
                description: root
                    .info
                    .description
                    .clone()
                    .filter(|d| Some(d) != description.as_ref()),
                role: if looks_like_addon {
                    OptionRole::Addon
                } else {
                    OptionRole::Variant
                },
                kind: root.kind,
                files: root.files.clone(),
            };
            if looks_like_addon {
                addons.push(option);
            } else {
                variants.push(option);
            }
        }

        let category = guess_category(
            category_names.iter().map(String::as_str),
            roots
                .iter()
                .flat_map(|r| r.files.iter().map(|f| f.0.as_str())),
        );
        let screenshot = match screenshot_source {
            Some((dir, shot)) => copy_screenshot(&dir, Some(&shot), &mod_dir)?,
            None => None,
        };
        variants.extend(addons);

        let entry = Mod {
            id,
            name,
            author,
            version,
            description,
            category,
            source_archive: source_name,
            screenshot,
            options: variants,
        };
        write_mod_file(&mod_dir, &entry)?;
        let mods = vec![entry];

        self.commit(&built, &mods)?;
        for m in &mods {
            tracing::info!(id = %m.id, options = m.options.len(), "imported mod");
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
        let metadata_error = |e: toml::de::Error| ImportError::Metadata {
            path: path.clone(),
            message: e.to_string(),
        };
        let table: toml::Table = toml::from_str(&text).map_err(metadata_error)?;
        if table.contains_key("options") {
            return toml::from_str(&text).map_err(metadata_error);
        }
        let legacy: LegacyMod = toml::from_str(&text).map_err(metadata_error)?;
        self.migrate_legacy(legacy)
    }

    /// Moves a mod imported before options existed to the current layout.
    fn migrate_legacy(&self, legacy: LegacyMod) -> Result<Mod, ImportError> {
        let mod_dir = self.mod_dir(&legacy.id)?;
        let from = mod_dir.join(LEGACY_FILES_DIR);
        let to = mod_dir.join(OPTIONS_DIR).join(LEGACY_OPTION_ID);
        if from.is_dir() && !to.exists() {
            fs::create_dir_all(mod_dir.join(OPTIONS_DIR))
                .map_err(|e| ImportError::io(&mod_dir, e))?;
            fs::rename(&from, &to).map_err(|e| ImportError::io(&from, e))?;
        }
        let migrated = Mod {
            options: vec![ModOption {
                id: LEGACY_OPTION_ID.to_owned(),
                name: legacy.name.clone(),
                description: None,
                role: OptionRole::Variant,
                kind: legacy.kind,
                files: legacy.files,
            }],
            id: legacy.id,
            name: legacy.name,
            author: legacy.author,
            version: legacy.version,
            description: legacy.description,
            category: legacy.category,
            source_archive: legacy.source_archive,
            screenshot: legacy.screenshot,
        };
        write_mod_file(&mod_dir, &migrated)?;
        tracing::info!(id = %migrated.id, "migrated mod to the options layout");
        Ok(migrated)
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

/// `mod.toml` as written before mods had options.
#[derive(serde::Deserialize)]
struct LegacyMod {
    id: ModId,
    name: String,
    author: Option<String>,
    version: Option<String>,
    description: Option<String>,
    category: Category,
    kind: ModKind,
    source_archive: String,
    screenshot: Option<String>,
    files: Vec<ModFile>,
}

/// Whether an option folder is an optional extra rather than a version of
/// the mod, judging by its name (e.g. "zAddon. Remove the coat", "Optional -
/// no hat").
fn is_addon_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["addon", "add-on", "add on", "optional"]
        .iter()
        .any(|word| lower.contains(word))
}

/// Strips the suffix Nexus Mods adds to downloads
/// (`Name-<mod id>-<version>-<timestamp>`), keeping the name.
fn clean_download_name(stem: &str) -> String {
    let parts: Vec<&str> = stem.split('-').collect();
    let is_number = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let has_timestamp = parts.last().is_some_and(|p| is_number(p) && p.len() >= 9);
    if !has_timestamp {
        return stem.trim().to_owned();
    }
    let keep = parts.len() - parts.iter().rev().take_while(|p| is_number(p)).count();
    let name = parts[..keep].join("-");
    let name = name.trim();
    if name.is_empty() {
        stem.trim().to_owned()
    } else {
        name.to_owned()
    }
}

/// Upload date (`YYYY-MM-DD`, UTC) from a Nexus Mods download name such as
/// `Faster Startup 1.3-164-1-3-1687205254.zip`, whose last number is the
/// upload time in Unix seconds.
pub fn nexus_upload_date(file_name: &str) -> Option<String> {
    // Only strip archive extensions: folder names may contain dots.
    let lower = file_name.to_ascii_lowercase();
    let stem = [".zip", ".7z", ".rar"]
        .iter()
        .find(|ext| lower.ends_with(*ext))
        .map_or(file_name, |ext| &file_name[..file_name.len() - ext.len()]);
    let last = stem.rsplit('-').next()?;
    if stem == last || last.len() < 9 || !last.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let days = last.parse::<i64>().ok()? / 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Deepest directory containing every path in `dirs`.
fn common_ancestor<'a>(mut dirs: impl Iterator<Item = &'a Path>) -> PathBuf {
    let mut common = dirs.next().map(Path::to_path_buf).unwrap_or_default();
    for dir in dirs {
        while !dir.starts_with(&common) {
            if !common.pop() {
                break;
            }
        }
    }
    common
}

/// The nearest `modinfo.ini` at or above `dir`, up to `scan_root`.
fn enclosing_modinfo(
    dir: &Path,
    scan_root: &Path,
) -> Result<Option<(PathBuf, ModInfo)>, ImportError> {
    let mut current = dir;
    loop {
        if let Some(info) = analyze::read_modinfo_in(current)? {
            return Ok(Some((current.to_path_buf(), info)));
        }
        if current == scan_root {
            return Ok(None);
        }
        match current.parent() {
            Some(parent) if parent.starts_with(scan_root) => current = parent,
            _ => return Ok(None),
        }
    }
}

fn unique_option_id(base: &str, taken: &mut HashSet<String>) -> String {
    let mut candidate = base.to_owned();
    let mut n = 2;
    while taken.contains(&candidate) {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    taken.insert(candidate.clone());
    candidate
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
/// The name is matched ignoring case, since packs made on Windows often
/// differ in case from the real file (`skip.jpg` vs `Skip.jpg`). Missing or
/// unsafe paths are ignored with a warning.
fn copy_screenshot(
    root_dir: &Path,
    screenshot: Option<&str>,
    mod_dir: &Path,
) -> Result<Option<String>, ImportError> {
    let Some(name) = screenshot else {
        return Ok(None);
    };
    let normalized = name.trim().replace('\\', "/");
    let relative = Path::new(&normalized);
    let safe = relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    let source = safe
        .then(|| resolve_ignoring_case(root_dir, relative))
        .flatten();
    let Some(source) = source.filter(|p| p.is_file()) else {
        tracing::warn!(screenshot = name, "screenshot not found; ignoring");
        return Ok(None);
    };
    let ext = source
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "png".into());
    let file_name = format!("screenshot.{ext}");
    copy_file(&source, &mod_dir.join(&file_name))?;
    Ok(Some(file_name))
}

/// Finds `relative` under `root`, matching each component exactly if
/// possible and otherwise ignoring ASCII case.
fn resolve_ignoring_case(root: &Path, relative: &Path) -> Option<PathBuf> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let wanted = component.as_os_str();
        let exact = current.join(wanted);
        if exact.exists() {
            current = exact;
            continue;
        }
        let wanted = wanted.to_string_lossy();
        current = fs::read_dir(&current)
            .ok()?
            .filter_map(Result::ok)
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&wanted)
            })?
            .path();
    }
    Some(current)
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
