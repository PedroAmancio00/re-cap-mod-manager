//! Locating Steam installations and reading their library metadata.

mod manifest;
mod roots;
mod vdf;

pub use manifest::{read_app_manifest, AppManifest};
pub use roots::{candidate_steam_roots, find_steam_roots};
pub use vdf::{library_folders, LibraryFolder, VdfError};
