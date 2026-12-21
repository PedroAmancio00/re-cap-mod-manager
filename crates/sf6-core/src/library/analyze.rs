//! Finding mods inside an extracted archive or folder.

use std::fs;
use std::path::{Path, PathBuf};

use super::modinfo::ModInfo;
use super::ImportError;
use crate::model::{ModFile, ModKind};

pub const MODINFO_FILE: &str = "modinfo.ini";

/// A directory that holds one mod, with what was found in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModRoot {
    pub dir: PathBuf,
    pub info: ModInfo,
    /// Files to keep, relative to `dir`, with forward slashes. Top-level
    /// `natives` and `reframework` folders are lower-cased.
    pub files: Vec<ModFile>,
    pub kind: ModKind,
}

/// Finds every mod under `scan_root`.
///
/// Fluffy-style packs mark each mod (or variant) with a `modinfo.ini`; when a
/// folder with `modinfo.ini` contains further such folders, each innermost one
/// is a separate mod and inherits the outer metadata. Without any
/// `modinfo.ini`, the topmost folders that hold `natives/`, `reframework/` or
/// `.pak` files are used.
pub fn find_mod_roots(scan_root: &Path) -> Result<Vec<ModRoot>, ImportError> {
    let mut dirs = Vec::new();
    collect_dirs(scan_root, &mut dirs)?;
    dirs.sort();

    let with_modinfo: Vec<&PathBuf> = dirs
        .iter()
        .filter(|d| find_child_ci(d, MODINFO_FILE).is_some_and(|p| p.is_file()))
        .collect();

    let mut roots = Vec::new();
    if with_modinfo.is_empty() {
        for dir in &dirs {
            let covered = roots.iter().any(|r: &ModRoot| dir.starts_with(&r.dir));
            if !covered {
                if let Some(root) = analyze_dir(dir, ModInfo::default())? {
                    roots.push(root);
                }
            }
        }
    } else {
        for dir in &with_modinfo {
            let is_leaf = !with_modinfo
                .iter()
                .any(|other| other != dir && other.starts_with(dir));
            if !is_leaf {
                continue;
            }
            let mut info = read_modinfo(dir)?;
            // Inherit from enclosing modinfo folders, nearest first.
            let mut ancestors: Vec<&&PathBuf> = with_modinfo
                .iter()
                .filter(|other| *other != dir && dir.starts_with(other))
                .collect();
            ancestors.sort_by_key(|a| std::cmp::Reverse(a.components().count()));
            for ancestor in ancestors {
                info = info.inherit(&read_modinfo(ancestor)?);
            }
            if let Some(root) = analyze_dir(dir, info)? {
                roots.push(root);
            }
        }
    }

    if roots.is_empty() {
        return Err(ImportError::NoModContent);
    }
    Ok(roots)
}

fn collect_dirs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), ImportError> {
    out.push(dir.to_path_buf());
    for entry in read_dir_sorted(dir)? {
        let file_type = entry
            .file_type()
            .map_err(|e| ImportError::io(&entry.path(), e))?;
        if file_type.is_dir() {
            collect_dirs(&entry.path(), out)?;
        }
    }
    Ok(())
}

fn read_dir_sorted(dir: &Path) -> Result<Vec<fs::DirEntry>, ImportError> {
    let mut entries = fs::read_dir(dir)
        .map_err(|e| ImportError::io(dir, e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ImportError::io(dir, e))?;
    entries.sort_by_key(|e| e.file_name());
    Ok(entries)
}

/// Finds a direct child of `dir` named `name`, ignoring ASCII case.
fn find_child_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

/// Reads `modinfo.ini` in `dir`, if there is one.
pub fn read_modinfo_in(dir: &Path) -> Result<Option<ModInfo>, ImportError> {
    match find_child_ci(dir, MODINFO_FILE) {
        Some(path) if path.is_file() => read_modinfo(dir).map(Some),
        _ => Ok(None),
    }
}

fn read_modinfo(dir: &Path) -> Result<ModInfo, ImportError> {
    let path = find_child_ci(dir, MODINFO_FILE).expect("checked by caller");
    let bytes = fs::read(&path).map_err(|e| ImportError::io(&path, e))?;
    Ok(ModInfo::parse(&bytes))
}

/// Collects mod files in `dir`; `None` if it holds nothing deployable.
fn analyze_dir(dir: &Path, info: ModInfo) -> Result<Option<ModRoot>, ImportError> {
    let mut files = Vec::new();
    let (mut paks, mut natives, mut scripts, mut plugins) = (false, false, false, false);

    for entry in read_dir_sorted(dir)? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let is_dir = entry
            .file_type()
            .map_err(|e| ImportError::io(&path, e))?
            .is_dir();
        let lower = name.to_ascii_lowercase();

        if is_dir && (lower == "natives" || lower == "reframework") {
            let mut nested = Vec::new();
            collect_files(&path, &lower, &mut nested)?;
            if lower == "natives" {
                natives |= !nested.is_empty();
            } else {
                scripts |= nested
                    .iter()
                    .any(|f| f.0.starts_with("reframework/autorun/"));
                plugins |= nested
                    .iter()
                    .any(|f| f.0.starts_with("reframework/plugins/"));
            }
            files.extend(nested);
        } else if !is_dir && lower.ends_with(".pak") {
            paks = true;
            files.push(ModFile(name));
        }
    }

    let kind = if paks {
        ModKind::Pak
    } else if natives {
        ModKind::LooseFiles
    } else if plugins {
        ModKind::REFrameworkPlugin
    } else if scripts {
        ModKind::REFrameworkScript
    } else {
        return Ok(None);
    };

    Ok(Some(ModRoot {
        dir: dir.to_path_buf(),
        info,
        files,
        kind,
    }))
}

fn collect_files(dir: &Path, prefix: &str, out: &mut Vec<ModFile>) -> Result<(), ImportError> {
    for entry in read_dir_sorted(dir)? {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = format!("{prefix}/{name}");
        let file_type = entry.file_type().map_err(|e| ImportError::io(&path, e))?;
        if file_type.is_dir() {
            collect_files(&path, &relative, out)?;
        } else if file_type.is_file() {
            out.push(ModFile(relative));
        }
    }
    Ok(())
}

/// Maps a [`ModFile`] back to its source path inside `root_dir`, undoing the
/// lower-casing of the top-level folder.
pub fn source_path(root_dir: &Path, file: &ModFile) -> PathBuf {
    let mut parts = file.0.splitn(2, '/');
    let top = parts.next().unwrap_or_default();
    let rest = parts.next();
    let top_path = find_child_ci(root_dir, top).unwrap_or_else(|| root_dir.join(top));
    match rest {
        Some(rest) => top_path.join(rest),
        None => top_path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn names(files: &[ModFile]) -> Vec<&str> {
        files.iter().map(|f| f.0.as_str()).collect()
    }

    #[test]
    fn loose_files_mod_without_modinfo() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "My Mod/Natives/STM/a.tex.1", "a");
        touch(dir.path(), "My Mod/readme.txt", "ignored");

        let roots = find_mod_roots(dir.path()).unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].dir, dir.path().join("My Mod"));
        assert_eq!(roots[0].kind, ModKind::LooseFiles);
        assert_eq!(names(&roots[0].files), ["natives/STM/a.tex.1"]);
        assert_eq!(
            source_path(&roots[0].dir, &roots[0].files[0]),
            dir.path().join("My Mod/Natives/STM/a.tex.1")
        );
    }

    #[test]
    fn pak_and_reframework_kinds() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "pakmod/costume.pak", "p");
        touch(dir.path(), "script/reframework/autorun/hud.lua", "s");
        touch(dir.path(), "plugin/reframework/plugins/x.dll", "d");

        let roots = find_mod_roots(dir.path()).unwrap();
        let kinds: Vec<_> = roots.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [
                ModKind::Pak,
                ModKind::REFrameworkPlugin,
                ModKind::REFrameworkScript
            ]
        );
    }

    #[test]
    fn fluffy_variants_inherit_metadata() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "Pack/modinfo.ini", "name=Pack\nauthor=Bob\n");
        touch(dir.path(), "Pack/Red/modinfo.ini", "name=Red version\n");
        touch(dir.path(), "Pack/Red/natives/stm/a", "r");
        touch(
            dir.path(),
            "Pack/Blue/ModInfo.ini",
            "name=Blue version\nauthor=Ann\n",
        );
        touch(dir.path(), "Pack/Blue/natives/stm/a", "b");

        let roots = find_mod_roots(dir.path()).unwrap();
        let summary: Vec<_> = roots
            .iter()
            .map(|r| (r.info.name.clone().unwrap(), r.info.author.clone().unwrap()))
            .collect();
        assert_eq!(
            summary,
            [
                ("Blue version".to_string(), "Ann".to_string()),
                ("Red version".to_string(), "Bob".to_string())
            ]
        );
    }

    #[test]
    fn nested_content_is_not_split() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "Mod/natives/stm/a", "a");
        touch(dir.path(), "Mod/natives/stm/natives/b", "b");

        let roots = find_mod_roots(dir.path()).unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].files.len(), 2);
    }

    #[test]
    fn nothing_deployable_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "readme.txt", "hi");
        assert!(matches!(
            find_mod_roots(dir.path()),
            Err(ImportError::NoModContent)
        ));
    }
}
