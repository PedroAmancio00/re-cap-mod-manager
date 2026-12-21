//! The deploy manifest: the list of every file a deploy created.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::DeployError;
use crate::model::ModId;

/// Format version written to `deploy.json`.
pub const MANIFEST_VERSION: u32 = 1;

/// A file created in the game directory by a deploy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployedFile {
    /// Path relative to the game root.
    pub path: PathBuf,
    /// Hex SHA-256 of the content as written.
    pub sha256: String,
    pub size: u64,
}

/// Everything needed to undo a deploy. Stored as `deploy.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeployManifest {
    pub version: u32,
    pub game_root: PathBuf,
    /// Steam build id at deploy time, used to detect game updates.
    pub game_build_id: Option<String>,
    /// Seconds since the Unix epoch.
    pub timestamp: u64,
    /// Deployed mods in load order.
    pub mods: Vec<ModId>,
    pub created_files: Vec<DeployedFile>,
}

impl DeployManifest {
    /// Loads the manifest; `Ok(None)` when no deploy is active.
    pub fn load(path: &Path) -> Result<Option<Self>, DeployError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(DeployError::io(path, e)),
        };
        let manifest: Self = serde_json::from_str(&text).map_err(|e| DeployError::Manifest {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        if manifest.version != MANIFEST_VERSION {
            return Err(DeployError::Manifest {
                path: path.to_owned(),
                message: format!("unsupported manifest version {}", manifest.version),
            });
        }
        for file in &manifest.created_files {
            if !is_safe_relative(&file.path) {
                return Err(DeployError::Manifest {
                    path: path.to_owned(),
                    message: format!("unsafe path {}", file.path.display()),
                });
            }
        }
        Ok(Some(manifest))
    }

    /// Writes the manifest atomically (temporary file, then rename).
    pub fn save(&self, path: &Path) -> Result<(), DeployError> {
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| DeployError::io(dir, e))?;
        let json = serde_json::to_string_pretty(self).map_err(|e| DeployError::Manifest {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| DeployError::io(dir, e))?;
        tmp.write_all(json.as_bytes())
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|e| DeployError::io(path, e))?;
        tmp.persist(path)
            .map_err(|e| DeployError::io(path, e.error))?;
        Ok(())
    }
}

/// Only plain relative components: no root, no `..`.
pub(crate) fn is_safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Hex SHA-256 and size of a file.
pub(crate) fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    let hex = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DeployManifest {
        DeployManifest {
            version: MANIFEST_VERSION,
            game_root: "/games/sf6".into(),
            game_build_id: Some("42".into()),
            timestamp: 1,
            mods: vec![ModId("a".into())],
            created_files: vec![DeployedFile {
                path: "re_chunk_000.pak.patch_003.pak".into(),
                sha256: "00".into(),
                size: 0,
            }],
        }
    }

    #[test]
    fn round_trips_and_handles_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/deploy.json");
        assert_eq!(DeployManifest::load(&path).unwrap(), None);
        sample().save(&path).unwrap();
        assert_eq!(DeployManifest::load(&path).unwrap(), Some(sample()));
    }

    #[test]
    fn rejects_unsafe_paths_and_versions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deploy.json");

        let mut bad = sample();
        bad.created_files[0].path = "../outside".into();
        bad.save(&path).unwrap();
        assert!(matches!(
            DeployManifest::load(&path),
            Err(DeployError::Manifest { .. })
        ));

        let mut bad = sample();
        bad.version = 99;
        bad.save(&path).unwrap();
        assert!(DeployManifest::load(&path).is_err());
    }

    #[test]
    fn hashes_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, b"hello world").unwrap();
        let (hex, size) = hash_file(&path).unwrap();
        assert_eq!(
            hex,
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
        assert_eq!(size, 11);
    }
}
