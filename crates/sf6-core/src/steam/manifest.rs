//! Parsing of `steamapps/appmanifest_<app_id>.acf`.

use std::path::{Path, PathBuf};

use super::vdf::{get_str, read_vdf, VdfError};

/// The fields of an app manifest that the mod manager needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    pub app_id: u32,
    pub name: Option<String>,
    /// Directory name under `steamapps/common/`.
    pub install_dir: String,
    /// Steam build id; changes on every game update.
    pub build_id: Option<String>,
}

/// Reads `appmanifest_<app_id>.acf` from a library's `steamapps` directory.
///
/// Returns `Ok(None)` when the manifest does not exist.
pub fn read_app_manifest(
    steamapps_dir: &Path,
    app_id: u32,
) -> Result<Option<AppManifest>, VdfError> {
    let path = steamapps_dir.join(format!("appmanifest_{app_id}.acf"));
    if !path.is_file() {
        return Ok(None);
    }
    parse_app_manifest(&read_vdf(&path)?, &path).map(Some)
}

fn parse_app_manifest(
    vdf: &keyvalues_parser::Vdf<'_>,
    path: &Path,
) -> Result<AppManifest, VdfError> {
    let missing = |field| VdfError::MissingField {
        path: PathBuf::from(path),
        field,
    };
    let state = vdf.value.get_obj().ok_or_else(|| missing("AppState"))?;
    let app_id = get_str(state, "appid")
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| missing("appid"))?;
    let install_dir = get_str(state, "installdir").ok_or_else(|| missing("installdir"))?;

    Ok(AppManifest {
        app_id,
        name: get_str(state, "name").map(str::to_owned),
        install_dir: install_dir.to_owned(),
        build_id: get_str(state, "buildid").map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::vdf::parse_vdf;

    #[test]
    fn parses_app_manifest_fixture() {
        let path = Path::new("appmanifest_1364780.acf");
        let text = include_str!("../../../../tests/fixtures/steam/appmanifest_1364780.acf");
        let manifest = parse_app_manifest(&parse_vdf(text, path).unwrap(), path).unwrap();
        assert_eq!(
            manifest,
            AppManifest {
                app_id: crate::games::SF6.steam_app_id,
                name: Some("Street Fighter 6".into()),
                install_dir: "Street Fighter 6".into(),
                build_id: Some("12345678".into()),
            }
        );
    }

    #[test]
    fn missing_installdir_is_an_error() {
        let path = Path::new("x.acf");
        let vdf = parse_vdf(r#""AppState" { "appid" "1" }"#, path).unwrap();
        assert!(matches!(
            parse_app_manifest(&vdf, path),
            Err(VdfError::MissingField {
                field: "installdir",
                ..
            })
        ));
    }

    #[test]
    fn absent_manifest_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_app_manifest(dir.path(), 42).unwrap(), None);
    }
}
