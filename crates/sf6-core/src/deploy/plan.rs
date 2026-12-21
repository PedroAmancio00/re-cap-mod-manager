//! Working out what a deploy will write, and which mods conflict.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;

use ree_pak::{PakEntry, PakReader, PathHash};

use super::DeployError;
use crate::library::ModLibrary;
use crate::model::{Mod, ModId};

/// Where the bytes of a patch PAK entry come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PakSource {
    /// An entry of a PAK shipped by a mod.
    PakEntry { pak: PathBuf, entry: PakEntry },
    /// A loose file under a mod's `natives/` folder.
    LooseFile { path: PathBuf },
}

/// One entry of the merged patch PAK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedEntry {
    pub hash: PathHash,
    pub source: PakSource,
    pub mod_id: ModId,
}

/// A file copied into the game directory as-is (REFramework scripts/plugins).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCopy {
    /// Destination relative to the game root.
    pub target: PathBuf,
    pub source: PathBuf,
    pub mod_id: ModId,
}

/// What several mods write to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConflictTarget {
    /// A game asset; the path is known only for loose files.
    PakEntry {
        hash: PathHash,
        path: Option<String>,
    },
    /// A file copied into the game directory.
    File(PathBuf),
}

/// Several enabled mods provide the same target; the last one in load order wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub target: ConflictTarget,
    /// Providing mods in load order. The last one wins.
    pub mods: Vec<ModId>,
}

impl Conflict {
    pub fn winner(&self) -> &ModId {
        self.mods.last().expect("a conflict has at least two mods")
    }
}

/// The full result of planning a deploy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeployPlan {
    pub pak_entries: Vec<PlannedEntry>,
    pub copies: Vec<PlannedCopy>,
    pub conflicts: Vec<Conflict>,
}

/// Builds the plan for `mods`, given in load order (later mods win). Every
/// option of each mod is deployed, so callers pass mods narrowed to the
/// enabled options (see [`Mod::with_options`]).
///
/// Within a mod, options apply in their order (variants, then addons). Within
/// an option, its `.pak` files are applied in file-name order, then its loose
/// `natives/` files. Options of one mod overriding each other are expected and
/// not reported as conflicts.
pub fn plan_deploy(library: &ModLibrary, mods: &[Mod]) -> Result<DeployPlan, DeployError> {
    let mut entries: Vec<PlannedEntry> = Vec::new();
    let mut entry_index: HashMap<PathHash, usize> = HashMap::new();
    let mut copies: Vec<PlannedCopy> = Vec::new();
    let mut copy_index: HashMap<PathBuf, usize> = HashMap::new();
    let mut providers: HashMap<ConflictTarget, Vec<ModId>> = HashMap::new();
    let mut known_paths: HashMap<PathHash, String> = HashMap::new();

    let mut note = |target: ConflictTarget, id: &ModId| {
        let list = providers.entry(target).or_default();
        if list.last() != Some(id) {
            list.push(id.clone());
        }
    };

    for (m, option) in mods
        .iter()
        .flat_map(|m| m.options.iter().map(move |o| (m, o)))
    {
        let files_dir = library.option_dir(&m.id, &option.id);
        let mut paks: Vec<&str> = Vec::new();
        let mut loose: Vec<&str> = Vec::new();
        for file in &option.files {
            let path = file.0.as_str();
            if path.starts_with("natives/") {
                loose.push(path);
            } else if path.starts_with("reframework/") {
                let target = PathBuf::from(path);
                note(ConflictTarget::File(target.clone()), &m.id);
                let planned = PlannedCopy {
                    target: target.clone(),
                    source: files_dir.join(path),
                    mod_id: m.id.clone(),
                };
                match copy_index.get(&target) {
                    Some(&i) => copies[i] = planned,
                    None => {
                        copy_index.insert(target, copies.len());
                        copies.push(planned);
                    }
                }
            } else if path.to_ascii_lowercase().ends_with(".pak") {
                paks.push(path);
            }
        }
        paks.sort_unstable();
        loose.sort_unstable();

        let mut put = |hash: PathHash, source: PakSource| {
            let planned = PlannedEntry {
                hash,
                source,
                mod_id: m.id.clone(),
            };
            match entry_index.get(&hash) {
                Some(&i) => entries[i] = planned,
                None => {
                    entry_index.insert(hash, entries.len());
                    entries.push(planned);
                }
            }
        };

        for pak in paks {
            let pak_path = files_dir.join(pak);
            let file = File::open(&pak_path).map_err(|e| DeployError::io(&pak_path, e))?;
            let reader =
                PakReader::new(BufReader::new(file)).map_err(|source| DeployError::Pak {
                    path: pak_path.clone(),
                    source,
                })?;
            for entry in reader.entries() {
                note(
                    ConflictTarget::PakEntry {
                        hash: entry.hash,
                        path: None,
                    },
                    &m.id,
                );
                put(
                    entry.hash,
                    PakSource::PakEntry {
                        pak: pak_path.clone(),
                        entry: *entry,
                    },
                );
            }
        }
        for path in loose {
            let hash = PathHash::of(path);
            known_paths.insert(hash, path.to_owned());
            note(ConflictTarget::PakEntry { hash, path: None }, &m.id);
            put(
                hash,
                PakSource::LooseFile {
                    path: files_dir.join(path),
                },
            );
        }
    }

    let mut conflicts: Vec<Conflict> = providers
        .into_iter()
        .filter(|(_, mods)| mods.len() > 1)
        .map(|(target, mods)| {
            let target = match target {
                ConflictTarget::PakEntry { hash, .. } => ConflictTarget::PakEntry {
                    hash,
                    path: known_paths.get(&hash).cloned(),
                },
                other => other,
            };
            Conflict { target, mods }
        })
        .collect();
    conflicts.sort_by(|a, b| a.target.cmp(&b.target));

    Ok(DeployPlan {
        pak_entries: entries,
        copies,
        conflicts,
    })
}
