//! Parsing of `steamapps/libraryfolders.vdf`.

use std::path::{Path, PathBuf};

use keyvalues_parser::{Obj, Value, Vdf};
use thiserror::Error;

/// Errors produced while reading Steam VDF/ACF files.
#[derive(Debug, Error)]
pub enum VdfError {
    /// The file could not be read.
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The file is not valid VDF text.
    #[error("failed to parse {path}: {message}")]
    Parse { path: PathBuf, message: String },
    /// The file parsed but lacks a required field.
    #[error("{path} is missing the `{field}` field")]
    MissingField { path: PathBuf, field: &'static str },
}

/// One Steam library folder as listed in `libraryfolders.vdf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryFolder {
    /// Root of the library; its `steamapps/` directory holds the manifests.
    pub path: PathBuf,
    /// App ids Steam reports as installed here. Empty for the legacy format,
    /// which does not list apps.
    pub app_ids: Vec<u32>,
}

impl LibraryFolder {
    /// Directory containing `appmanifest_*.acf` files and `common/`.
    pub fn steamapps_dir(&self) -> PathBuf {
        self.path.join("steamapps")
    }
}

pub(crate) fn read_vdf(path: &Path) -> Result<Vdf<'static>, VdfError> {
    let text = std::fs::read_to_string(path).map_err(|source| VdfError::Io {
        path: path.to_owned(),
        source,
    })?;
    parse_vdf(&text, path)
}

pub(crate) fn parse_vdf(text: &str, path: &Path) -> Result<Vdf<'static>, VdfError> {
    keyvalues_parser::parse(text)
        .map(|partial| Vdf::from(partial).into_owned())
        .map_err(|err| VdfError::Parse {
            path: path.to_owned(),
            message: err.to_string(),
        })
}

/// Returns the first string value stored under `key` in `obj`.
pub(crate) fn get_str<'a>(obj: &'a Obj<'_>, key: &str) -> Option<&'a str> {
    obj.get(key)?.iter().find_map(Value::get_str)
}

/// Reads `<steam_root>/steamapps/libraryfolders.vdf`.
///
/// The Steam root itself is always included first, even if the file does not
/// list it, because it is always a library.
pub fn library_folders(steam_root: &Path) -> Result<Vec<LibraryFolder>, VdfError> {
    let path = steam_root.join("steamapps").join("libraryfolders.vdf");
    let vdf = read_vdf(&path)?;
    let mut folders = parse_library_folders(&vdf);
    if !folders.iter().any(|f| f.path == steam_root) {
        folders.insert(
            0,
            LibraryFolder {
                path: steam_root.to_owned(),
                app_ids: Vec::new(),
            },
        );
    }
    Ok(folders)
}

/// Supports both the current format (`"0" { "path" "..." "apps" { ... } }`)
/// and the legacy one (`"1" "/path/to/library"`).
fn parse_library_folders(vdf: &Vdf<'_>) -> Vec<LibraryFolder> {
    let Some(root) = vdf.value.get_obj() else {
        return Vec::new();
    };

    let mut entries: Vec<(u32, LibraryFolder)> = root
        .iter()
        .filter_map(|(key, values)| {
            let index: u32 = key.parse().ok()?;
            let value = values.first()?;
            let folder = match value {
                Value::Str(path) => LibraryFolder {
                    path: PathBuf::from(path.as_ref()),
                    app_ids: Vec::new(),
                },
                Value::Obj(obj) => LibraryFolder {
                    path: PathBuf::from(get_str(obj, "path")?),
                    app_ids: obj
                        .get("apps")
                        .and_then(|apps| apps.first())
                        .and_then(Value::get_obj)
                        .map(|apps| apps.keys().filter_map(|id| id.parse().ok()).collect())
                        .unwrap_or_default(),
                },
            };
            Some((index, folder))
        })
        .collect();

    entries.sort_by_key(|(index, _)| *index);
    entries.into_iter().map(|(_, folder)| folder).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Vec<LibraryFolder> {
        parse_library_folders(&parse_vdf(text, Path::new("test.vdf")).unwrap())
    }

    #[test]
    fn parses_current_format() {
        let folders = parse(include_str!(
            "../../../../tests/fixtures/steam/libraryfolders.vdf"
        ));
        assert_eq!(folders.len(), 2);
        assert_eq!(
            folders[0].path,
            PathBuf::from("/home/user/.local/share/Steam")
        );
        assert_eq!(folders[0].app_ids, vec![228980]);
        assert_eq!(folders[1].path, PathBuf::from("/mnt/games/SteamLibrary"));
        assert!(folders[1].app_ids.contains(&crate::games::SF6.steam_app_id));
    }

    #[test]
    fn parses_legacy_format() {
        let folders = parse(
            r#""LibraryFolders"
            {
                "TimeNextStatsReport"  "1700000000"
                "ContentStatsID"       "-1234"
                "2"  "/data/steam-b"
                "1"  "/data/steam-a"
            }"#,
        );
        let paths: Vec<_> = folders.iter().map(|f| f.path.clone()).collect();
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/data/steam-a"),
                PathBuf::from("/data/steam-b")
            ]
        );
    }

    #[test]
    fn reports_parse_errors() {
        let err = parse_vdf("\"unterminated\" {", Path::new("bad.vdf")).unwrap_err();
        assert!(matches!(err, VdfError::Parse { .. }));
    }
}
