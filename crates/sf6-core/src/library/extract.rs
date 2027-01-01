//! Safe extraction of mod archives into a staging directory.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use super::ImportError;

/// Refuse archives that would expand beyond this many bytes (zip bomb guard).
pub const MAX_EXTRACTED_BYTES: u64 = 16 * 1024 * 1024 * 1024;
/// Refuse archives with more entries than this.
pub const MAX_ENTRIES: usize = 200_000;
/// Refuse RAR archives whose dictionary needs more memory than this. It is the
/// largest size RAR 5 supports; only RAR 7 can go beyond it.
const MAX_RAR_DICTIONARY_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Supported archive formats, chosen by file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    Rar,
}

impl ArchiveFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "zip" => Some(Self::Zip),
            "7z" => Some(Self::SevenZip),
            "rar" => Some(Self::Rar),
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
        ArchiveFormat::Rar => extract_rar(archive, dest, &mut budget),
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

/// Extracts a RAR archive. For a multi-volume set, `archive` is the first
/// volume and the others are read from the same folder.
fn extract_rar(archive: &Path, dest: &Path, budget: &mut Budget) -> Result<(), ImportError> {
    let volumes = open_rar_volumes(archive)?;
    let encoding = rars::detect_volume_legacy_name_encoding(&volumes);
    let entry_name = |meta: &rars::ExtractedEntryMeta| {
        let name = rars::filename::decoded_name(&meta.name, meta.name_is_unicode, encoding)
            .unwrap_or(Cow::Borrowed(&meta.name));
        String::from_utf8_lossy(&name).into_owned()
    };

    // The crate enforces the size limit on regular entries. `budget` counts
    // the entries, and the bytes of files stored as references to others.
    let options = rars::ArchiveReadOptions::new()
        .with_max_total_output_bytes(MAX_EXTRACTED_BYTES)
        .with_max_rar50_dictionary_bytes(MAX_RAR_DICTIONARY_BYTES);

    // Like for 7z, our own errors are carried out of the callbacks here.
    let budget = RefCell::new(budget);
    let failure: Cell<Option<ImportError>> = Cell::new(None);
    let abort = |err: ImportError| {
        failure.set(Some(err));
        rars::Error::Cancelled
    };

    let result = rars::extract_volumes_with_links(
        &volumes,
        options,
        |meta| {
            let open = || -> Result<Box<dyn Write>, ImportError> {
                budget.borrow_mut().add_entry()?;
                let path = safe_join(dest, &entry_name(meta))?;
                if meta.is_directory {
                    fs::create_dir_all(&path).map_err(|e| ImportError::io(&path, e))?;
                    return Ok(Box::new(io::sink()));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|e| ImportError::io(parent, e))?;
                }
                let file = File::create(&path).map_err(|e| ImportError::io(&path, e))?;
                Ok(Box::new(file))
            };
            open().map_err(abort)
        },
        |meta, link| {
            let copy = || -> Result<(), ImportError> {
                let mut budget = budget.borrow_mut();
                budget.add_entry()?;
                let name = entry_name(meta);
                if link.is_symlink() {
                    tracing::warn!(name, "skipping symlink in archive");
                    return Ok(());
                }
                // RAR can store identical files once and refer to the first
                // one, which always comes earlier in the archive.
                let path = safe_join(dest, &name)?;
                let target = safe_join(dest, &String::from_utf8_lossy(link.target()))?;
                if path == target {
                    return Err(ImportError::archive(
                        archive,
                        format!("{name} refers to itself"),
                    ));
                }
                let mut source = File::open(&target).map_err(|e| ImportError::io(&target, e))?;
                budget.write_file(&mut source, &path)
            };
            copy().map_err(abort)
        },
    );
    if let Some(err) = failure.take() {
        return Err(err);
    }
    result.map_err(|e| rar_error(archive, e))
}

/// Opens `first` and, if it starts a multi-volume set, the volumes after it.
fn open_rar_volumes(first: &Path) -> Result<Vec<rars::Archive>, ImportError> {
    let open = |path: &Path| {
        let options = rars::ArchiveReadOptions::new().with_max_header_count(MAX_ENTRIES as u64);
        rars::ArchiveReader::read_path_with_options(path, options).map_err(|e| rar_error(path, e))
    };
    let mut volumes = vec![open(first)?];
    if volumes[0].is_first_volume() == Some(false) {
        return Err(ImportError::archive(
            first,
            "this is not the first part of a multi-part archive; import the first part instead",
        ));
    }
    while volumes[volumes.len() - 1].has_next_volume() != Some(false) {
        match volumes[0].volume_path(first, volumes.len()) {
            Some(path) if path.is_file() => volumes.push(open(&path)?),
            // Extraction reports the missing volume if the set needs one.
            _ => break,
        }
    }
    Ok(volumes)
}

fn rar_error(path: &Path, err: rars::Error) -> ImportError {
    if rar_needs_password(&err) {
        return ImportError::archive(path, "password-protected archives are not supported");
    }
    match err.kind() {
        rars::ErrorKind::ResourceLimit => ImportError::ArchiveTooLarge,
        _ => ImportError::archive(path, err),
    }
}

/// Whether `err` comes from encrypted data. We build without cipher support,
/// so the crate may report that before it gets to ask for a password.
fn rar_needs_password(err: &rars::Error) -> bool {
    match err {
        rars::Error::AtEntry { source, .. }
        | rars::Error::AtArchiveOffset { source, .. }
        | rars::Error::InVolume { source, .. } => rar_needs_password(source),
        rars::Error::FeatureDisabled { feature } => *feature == "encryption",
        other => other.kind() == rars::ErrorKind::PasswordRequired,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/rar")
            .join(name)
    }

    /// Extracts a RAR fixture into a new directory.
    fn extract_fixture(name: &str) -> (tempfile::TempDir, Result<(), ImportError>) {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        let result = extract(&fixture(name), ArchiveFormat::Rar, &dest);
        (dir, result)
    }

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
        assert_eq!(
            ArchiveFormat::from_path(Path::new("mod.rar")),
            Some(ArchiveFormat::Rar)
        );
        assert_eq!(ArchiveFormat::from_path(Path::new("mod.tar")), None);
    }

    #[test]
    fn rar5_restores_references_and_skips_symlinks() {
        let (dir, result) = extract_fixture("rar5-solid-references.rar");
        result.unwrap();
        let root = dir.path().join("out/Cammy HUD");
        let texture = b"synthetic texture payload ".repeat(40);
        for file in ["a/one.tex.1", "b/two.tex.1"] {
            let content = fs::read(root.join("natives/stm").join(file)).unwrap();
            assert_eq!(content, texture, "{file}");
        }
        assert_eq!(
            fs::read(root.join("reframework/autorun/cammy_hud.lua")).unwrap(),
            b"-- lua\n"
        );
        assert!(root.join("link").symlink_metadata().is_err());
    }

    #[test]
    fn rar4_solid_is_extracted() {
        let (dir, result) = extract_fixture("rar4-solid.rar");
        result.unwrap();
        let root = dir.path().join("out/Cammy HUD/natives/stm/a");
        let mut texture = b"synthetic texture payload ".repeat(40);
        assert_eq!(fs::read(root.join("one.tex.1")).unwrap(), texture);
        texture.extend(b"two");
        assert_eq!(fs::read(root.join("two.tex.1")).unwrap(), texture);
    }

    #[test]
    fn rar_volumes_are_joined_from_the_first() {
        let (dir, result) = extract_fixture("volumes.part1.rar");
        result.unwrap();
        let file = dir.path().join("out/Cammy HUD/natives/stm/a/noise.tex.1");
        assert_eq!(fs::metadata(file).unwrap().len(), 3000);

        let (_dir, result) = extract_fixture("volumes.part2.rar");
        let message = result.unwrap_err().to_string();
        assert!(message.contains("first part"), "{message}");

        // The first volume alone is incomplete.
        let dir = tempfile::tempdir().unwrap();
        let alone = dir.path().join("volumes.part1.rar");
        fs::copy(fixture("volumes.part1.rar"), &alone).unwrap();
        assert!(matches!(
            extract(&alone, ArchiveFormat::Rar, dir.path()),
            Err(ImportError::Archive { .. })
        ));
    }

    #[test]
    fn rar_with_traversal_is_rejected() {
        let (dir, result) = extract_fixture("traversal.rar");
        assert!(matches!(result, Err(ImportError::UnsafePath(_))));
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn rar_with_password_is_reported() {
        for name in ["encrypted-headers.rar", "encrypted-files.rar"] {
            let (_dir, result) = extract_fixture(name);
            let message = result.unwrap_err().to_string();
            assert!(message.contains("password-protected"), "{name}: {message}");
        }
    }

    #[test]
    fn damaged_rar_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bad.rar");
        let mut bytes = fs::read(fixture("rar4-solid.rar")).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xff;
        fs::write(&archive, bytes).unwrap();
        assert!(extract(&archive, ArchiveFormat::Rar, dir.path()).is_err());
    }
}
