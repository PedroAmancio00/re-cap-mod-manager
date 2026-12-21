//! Deploying enabled mods into the game directory, and undoing it.
//!
//! A deploy writes one merged patch PAK (PAK and loose-file mods) plus copies
//! of REFramework files, and records every created file in a
//! [`DeployManifest`]. Undeploy deletes exactly those files, and only if they
//! are unchanged. Original game files are never modified.

mod manifest;
mod plan;

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ree_pak::patch::{patch_file_name, PatchScan, DEFAULT_BASE_PAK};
use ree_pak::{PakError, PakReader, PakWriter, WriteCompression};
use thiserror::Error;

pub use manifest::{DeployManifest, DeployedFile, MANIFEST_VERSION};
pub use plan::{
    plan_deploy, Conflict, ConflictTarget, DeployPlan, PakSource, PlannedCopy, PlannedEntry,
};

use crate::config::APP_DIR_NAME;
use crate::library::{ImportError, ModLibrary};
use crate::model::{Mod, ModId};
use crate::GameInstall;

const MANIFEST_FILE: &str = "deploy.json";

/// Errors produced while deploying or undeploying.
#[derive(Debug, Error)]
pub enum DeployError {
    #[error("could not determine the user's data directory")]
    NoDataDir,
    #[error("failed to access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to read PAK {path}: {source}")]
    Pak {
        path: PathBuf,
        #[source]
        source: PakError,
    },
    #[error("failed to write the patch PAK: {0}")]
    PakWrite(#[source] PakError),
    #[error("invalid deploy manifest {path}: {message}")]
    Manifest { path: PathBuf, message: String },
    #[error("{} already exists and was not created by this tool", .0.display())]
    WouldOverwrite(PathBuf),
    #[error(transparent)]
    Library(#[from] ImportError),
}

impl DeployError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

/// Outcome of a successful deploy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployReport {
    /// The patch PAK written, relative to the game root.
    pub pak_file: Option<PathBuf>,
    pub pak_entries: usize,
    pub copied_files: usize,
    pub conflicts: Vec<Conflict>,
    /// The previous deploy that was undone first, if any.
    pub previous: Option<UndeployReport>,
    /// Patch numbers after a gap; the game does not load them.
    pub unreachable_patches: Vec<u32>,
    /// The mods deployed, in load order.
    pub mods: Vec<ModId>,
}

/// Outcome of an undeploy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndeployReport {
    pub removed: Vec<PathBuf>,
    /// Files that changed since deploy (e.g. replaced by a game update); kept.
    pub modified: Vec<PathBuf>,
    /// Files listed in the manifest that no longer exist.
    pub missing: Vec<PathBuf>,
}

/// Outcome of "Restore vanilla".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VanillaReport {
    pub undeploy: UndeployReport,
    pub unreachable_patches: Vec<u32>,
    /// Whether to suggest Steam's "Verify integrity of game files".
    pub suggest_verify: bool,
}

/// The game was updated since the last deploy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameUpdate {
    pub deployed_build: String,
    pub current_build: String,
}

/// Deploys into one game install, keeping state at `manifest_path`.
#[derive(Debug, Clone)]
pub struct Deployer<'a> {
    pub game: &'a GameInstall,
    pub library: &'a ModLibrary,
    pub manifest_path: PathBuf,
}

/// Default manifest location: `$XDG_DATA_HOME/sf6-mod-manager/deploy.json`.
pub fn default_manifest_path() -> Result<PathBuf, DeployError> {
    directories::ProjectDirs::from("", "", APP_DIR_NAME)
        .map(|dirs| dirs.data_dir().join(MANIFEST_FILE))
        .ok_or(DeployError::NoDataDir)
}

impl<'a> Deployer<'a> {
    pub fn new(game: &'a GameInstall, library: &'a ModLibrary, manifest_path: PathBuf) -> Self {
        Self {
            game,
            library,
            manifest_path,
        }
    }

    fn backup_path(&self) -> PathBuf {
        let mut name = self.manifest_path.as_os_str().to_owned();
        name.push(".bak");
        PathBuf::from(name)
    }

    /// The active manifest, if any.
    pub fn manifest(&self) -> Result<Option<DeployManifest>, DeployError> {
        DeployManifest::load(&self.manifest_path)
    }

    /// Reports a game update since the last deploy (Steam build id changed).
    pub fn check_game_update(&self) -> Result<Option<GameUpdate>, DeployError> {
        let Some(manifest) = self.manifest()? else {
            return Ok(None);
        };
        Ok(match (manifest.game_build_id, &self.game.version_hint) {
            (Some(deployed), Some(current)) if &deployed != current => Some(GameUpdate {
                deployed_build: deployed,
                current_build: current.clone(),
            }),
            _ => None,
        })
    }

    /// Deploys `mods` in load order (later mods win). Any previous deploy is
    /// undone first. On failure, files created by this call are removed.
    pub fn deploy(&self, mods: &[Mod]) -> Result<DeployReport, DeployError> {
        let plan = plan_deploy(self.library, mods)?;
        let root = &self.game.root;

        if !root.join(DEFAULT_BASE_PAK).is_file() {
            tracing::warn!(root = %root.display(), "base PAK not found in game directory");
        }

        // Undo the previous deploy, keeping a backup of its manifest.
        let previous = match self.manifest()? {
            Some(_) => {
                std::fs::copy(&self.manifest_path, self.backup_path())
                    .map_err(|e| DeployError::io(&self.manifest_path, e))?;
                Some(self.undeploy()?)
            }
            None => None,
        };

        // Refuse to overwrite files we did not create, before touching anything.
        for copy in &plan.copies {
            let target = root.join(&copy.target);
            if target.exists() {
                return Err(DeployError::WouldOverwrite(target));
            }
        }

        let scan = PatchScan::scan_dir(root, DEFAULT_BASE_PAK, &[])
            .map_err(|e| DeployError::io(root, e))?;
        if !scan.unreachable.is_empty() {
            tracing::warn!(numbers = ?scan.unreachable, "patch PAKs after a gap are not loaded");
        }

        let mut created: Vec<DeployedFile> = Vec::new();
        let result = self
            .write_files(&plan, &scan, &mut created)
            .and_then(|pak_file| {
                let manifest = DeployManifest {
                    version: MANIFEST_VERSION,
                    game_root: root.clone(),
                    game_build_id: self.game.version_hint.clone(),
                    timestamp: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or_default(),
                    mods: mods.iter().map(|m| m.id.clone()).collect(),
                    created_files: created.clone(),
                };
                manifest.save(&self.manifest_path)?;
                Ok(pak_file)
            });

        match result {
            Ok(pak_file) => {
                tracing::info!(files = created.len(), "deploy finished");
                Ok(DeployReport {
                    pak_file,
                    pak_entries: plan.pak_entries.len(),
                    copied_files: plan.copies.len(),
                    conflicts: plan.conflicts,
                    previous,
                    unreachable_patches: scan.unreachable,
                    mods: mods.iter().map(|m| m.id.clone()).collect(),
                })
            }
            Err(err) => {
                tracing::error!(%err, "deploy failed; rolling back");
                for file in created.iter().rev() {
                    let path = root.join(&file.path);
                    if let Err(e) = std::fs::remove_file(&path) {
                        tracing::error!(path = %path.display(), %e, "rollback failed");
                    }
                }
                Err(err)
            }
        }
    }

    /// Writes the patch PAK and copies; records each file in `created` as
    /// soon as it is in place so it can be rolled back.
    fn write_files(
        &self,
        plan: &DeployPlan,
        scan: &PatchScan,
        created: &mut Vec<DeployedFile>,
    ) -> Result<Option<PathBuf>, DeployError> {
        let root = &self.game.root;
        let mut pak_file = None;

        if !plan.pak_entries.is_empty() {
            let name = PathBuf::from(patch_file_name(DEFAULT_BASE_PAK, scan.next_number()));
            let target = root.join(&name);
            let mut tmp = tempfile::Builder::new()
                .prefix(".sf6mm-")
                .tempfile_in(root)
                .map_err(|e| DeployError::io(root, e))?;
            write_pak(plan, tmp.as_file_mut())?;
            tmp.as_file()
                .sync_all()
                .map_err(|e| DeployError::io(&target, e))?;
            tmp.persist_noclobber(&target)
                .map_err(|e| DeployError::io(&target, e.error))?;
            created.push(record(root, &name)?);
            pak_file = Some(name);
        }

        for copy in &plan.copies {
            let target = root.join(&copy.target);
            let dir = target.parent().unwrap_or(root);
            std::fs::create_dir_all(dir).map_err(|e| DeployError::io(dir, e))?;
            let mut tmp = tempfile::Builder::new()
                .prefix(".sf6mm-")
                .tempfile_in(dir)
                .map_err(|e| DeployError::io(dir, e))?;
            let mut source =
                File::open(&copy.source).map_err(|e| DeployError::io(&copy.source, e))?;
            std::io::copy(&mut source, tmp.as_file_mut())
                .and_then(|_| tmp.as_file_mut().flush())
                .map_err(|e| DeployError::io(&target, e))?;
            tmp.persist_noclobber(&target)
                .map_err(|e| DeployError::io(&target, e.error))?;
            created.push(record(root, &copy.target)?);
        }
        Ok(pak_file)
    }

    /// Deletes the files listed in the manifest that are unchanged, then the
    /// manifest itself. Files that changed are kept and reported.
    pub fn undeploy(&self) -> Result<UndeployReport, DeployError> {
        let Some(manifest) = self.manifest()? else {
            return Ok(UndeployReport::default());
        };
        let mut report = UndeployReport::default();
        for file in &manifest.created_files {
            let path = manifest.game_root.join(&file.path);
            match manifest::hash_file(&path) {
                Ok((sha256, size)) if sha256 == file.sha256 && size == file.size => {
                    std::fs::remove_file(&path).map_err(|e| DeployError::io(&path, e))?;
                    report.removed.push(file.path.clone());
                }
                Ok(_) => {
                    tracing::warn!(path = %path.display(), "file changed since deploy; keeping it");
                    report.modified.push(file.path.clone());
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    report.missing.push(file.path.clone());
                }
                Err(e) => return Err(DeployError::io(&path, e)),
            }
        }
        std::fs::remove_file(&self.manifest_path)
            .map_err(|e| DeployError::io(&self.manifest_path, e))?;
        tracing::info!(removed = report.removed.len(), "undeploy finished");
        Ok(report)
    }

    /// Undeploys and checks for leftovers that need Steam's file verification.
    pub fn restore_vanilla(&self) -> Result<VanillaReport, DeployError> {
        let undeploy = self.undeploy()?;
        let scan = PatchScan::scan_dir(&self.game.root, DEFAULT_BASE_PAK, &[])
            .map_err(|e| DeployError::io(&self.game.root, e))?;
        let suggest_verify = !undeploy.modified.is_empty() || !scan.unreachable.is_empty();
        Ok(VanillaReport {
            undeploy,
            unreachable_patches: scan.unreachable,
            suggest_verify,
        })
    }
}

fn record(root: &Path, relative: &Path) -> Result<DeployedFile, DeployError> {
    let path = root.join(relative);
    let (sha256, size) = manifest::hash_file(&path).map_err(|e| DeployError::io(&path, e))?;
    Ok(DeployedFile {
        path: relative.to_owned(),
        sha256,
        size,
    })
}

fn write_pak(plan: &DeployPlan, out: &mut File) -> Result<(), DeployError> {
    let count = u32::try_from(plan.pak_entries.len()).expect("entry count fits in u32");
    // Entries are stored uncompressed, as community patch PAK writers do.
    // Compressed streamed media (such as the title movies) made the game hang
    // on a grey screen.
    let mut writer =
        PakWriter::new(out, count, WriteCompression::Store).map_err(DeployError::PakWrite)?;
    let mut readers: HashMap<PathBuf, PakReader<BufReader<File>>> = HashMap::new();

    for planned in &plan.pak_entries {
        let data = match &planned.source {
            PakSource::LooseFile { path } => {
                std::fs::read(path).map_err(|e| DeployError::io(path, e))?
            }
            PakSource::PakEntry { pak, entry } => {
                let reader = match readers.get_mut(pak) {
                    Some(reader) => reader,
                    None => {
                        let file = File::open(pak).map_err(|e| DeployError::io(pak, e))?;
                        let reader = PakReader::new(BufReader::new(file)).map_err(|source| {
                            DeployError::Pak {
                                path: pak.clone(),
                                source,
                            }
                        })?;
                        readers.entry(pak.clone()).or_insert(reader)
                    }
                };
                reader
                    .read_entry(entry)
                    .map_err(|source| DeployError::Pak {
                        path: pak.clone(),
                        source,
                    })?
            }
        };
        writer
            .add_hash(planned.hash, &data)
            .map_err(DeployError::PakWrite)?;
    }
    writer.finish().map_err(DeployError::PakWrite)?;
    Ok(())
}

#[cfg(test)]
mod tests;
