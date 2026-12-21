//! Safe extraction of mod archives into a staging directory.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use super::ImportError;

/// Refuse archives that would expand beyond this many bytes (zip bomb guard).
pub const MAX_EXTRACTED_BYTES: u64 = 16 * 1024 * 1024 * 1024;
/// Refuse archives with more entries than this.
pub const MAX_ENTRIES: usize = 200_000;

/// Supported archive formats, chosen by file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
}

impl ArchiveFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "zip" => Some(Self::Zip),
            "7z" => Some(Self::SevenZip),
            _ => None,
        }
    }
}

/// Extracts `archive` into the existing directory `dest`.
pub fn extract(archive: &Path, format: ArchiveFormat, dest: &Path) -> Result<(), ImportError> {
    let mut budget = Budget::default();
    match format {
        ArchiveFormat::Zip => extract_zip(archive, dest, &mut budget),
        ArchiveFormat::SevenZip => extract_7z(archive, dest, &mut budget),
    }
}

#[derive(Default)]
struct Budget {
    bytes: u64,
    entries: usize,
}

impl Budget {
    fn add_entry(&mut self) -> Result<(), ImportError> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(ImportError::ArchiveTooLarge);
        }
        Ok(())
    }

    /// Copies `reader` to a new file at `path`, charging the bytes written.
    fn write_file(&mut self, reader: &mut dyn Read, path: &Path) -> Result<(), ImportError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| ImportError::io(parent, e))?;
        }
        let mut file = File::create(path).map_err(|e| ImportError::io(path, e))?;
        let remaining = MAX_EXTRACTED_BYTES - self.bytes;
        let written = io::copy(&mut reader.take(remaining + 1), &mut file)
            .map_err(|e| ImportError::io(path, e))?;
        self.bytes += written;
        if self.bytes > MAX_EXTRACTED_BYTES {
            return Err(ImportError::ArchiveTooLarge);
        }
        Ok(())
    }
}

/// Turns an archive entry name into a path under `dest`, rejecting absolute
/// paths and `..` components.
fn safe_join(dest: &Path, name: &str) -> Result<PathBuf, ImportError> {
    let relative = Path::new(name.trim_start_matches(['/', '\\']));
    let normalized: PathBuf = name.replace('\\', "/").split('/').collect();
    let mut out = dest.to_path_buf();
    for component in normalized.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return Err(ImportError::UnsafePath(relative.display().to_string())),
        }
    }
    if out == dest {
        return Err(ImportError::UnsafePath(name.to_owned()));
    }
    Ok(out)
}

fn extract_zip(archive: &Path, dest: &Path, budget: &mut Budget) -> Result<(), ImportError> {
    let file = File::open(archive).map_err(|e| ImportError::io(archive, e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| ImportError::archive(archive, e))?;

    for index in 0..zip.len() {
        budget.add_entry()?;
        let mut entry = zip
            .by_index(index)
            .map_err(|e| ImportError::archive(archive, e))?;
        let name = entry
            .name()
            .map_err(|e| ImportError::archive(archive, e))?
            .into_owned();
        if entry.is_symlink() {
            tracing::warn!(name, "skipping symlink in archive");
            continue;
        }
        if entry.enclosed_name().is_none() {
            return Err(ImportError::UnsafePath(name));
        }
        let path = safe_join(dest, &name)?;
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(|e| ImportError::io(&path, e))?;
        } else {
            budget.write_file(&mut entry, &path)?;
        }
    }
    Ok(())
}

fn extract_7z(archive: &Path, dest: &Path, budget: &mut Budget) -> Result<(), ImportError> {
    let mut reader = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
        .map_err(|e| ImportError::archive(archive, e))?;

    // Errors from our side are carried out of the callback here, because the
    // callback can only return the archive crate's error type.
    let mut failure: Option<ImportError> = None;
    let result = reader.for_each_entries(|entry, data| {
        let step = (|| {
            budget.add_entry()?;
            let path = safe_join(dest, entry.name())?;
            if entry.is_directory() {
                fs::create_dir_all(&path).map_err(|e| ImportError::io(&path, e))
            } else {
                budget.write_file(data, &path)
            }
        })();
        match step {
            Ok(()) => Ok(true),
            Err(err) => {
                failure = Some(err);
                Err(sevenz_rust2::Error::Other("extraction aborted".into()))
            }
        }
    });
    if let Some(err) = failure {
        return Err(err);
    }
    result.map_err(|e| ImportError::archive(archive, e))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn safe_join_rejects_escapes() {
        let dest = Path::new("/tmp/stage");
        assert_eq!(
            safe_join(dest, "mod/natives/a.txt").unwrap(),
            dest.join("mod/natives/a.txt")
        );
        assert_eq!(
            safe_join(dest, r"mod\natives\a.txt").unwrap(),
            dest.join("mod/natives/a.txt")
        );
        assert_eq!(safe_join(dest, "/abs/a").unwrap(), dest.join("abs/a"));
        for bad in ["../evil", "mod/../../evil", "", "."] {
            assert!(safe_join(dest, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn zip_with_traversal_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("evil.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        zip.start_file("../escape.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();

        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        assert!(matches!(
            extract(&archive, ArchiveFormat::Zip, &dest),
            Err(ImportError::UnsafePath(_))
        ));
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn detects_format_by_extension() {
        assert_eq!(
            ArchiveFormat::from_path(Path::new("a/Mod.ZIP")),
            Some(ArchiveFormat::Zip)
        );
        assert_eq!(
            ArchiveFormat::from_path(Path::new("mod.7z")),
            Some(ArchiveFormat::SevenZip)
        );
        assert_eq!(ArchiveFormat::from_path(Path::new("mod.rar")), None);
    }
}
