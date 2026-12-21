//! Downloading REFramework from its official GitHub releases and installing
//! its `dinput8.dll` into the game folder.
//!
//! Network access happens only when the caller asks for it ([`fetch_latest`]
//! and [`download`]). Only `dinput8.dll` is taken from the release archive,
//! as REFramework's own instructions say for non-VR use. What was installed
//! is recorded in a small JSON file so that it can be updated or removed
//! later without touching a `dinput8.dll` the user put there.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::REFRAMEWORK_DLL;
use crate::config::APP_DIR_NAME;
use crate::GameInstall;

/// GitHub REST API root.
pub const GITHUB_API: &str = "https://api.github.com";
/// Release archives that contain an SF6 build, in order of preference:
/// older releases ship one zip per game, newer ones one zip for all games.
pub const ASSET_NAMES: &[&str] = &["SF6.zip", "REFramework.zip"];
/// Largest archive we accept.
pub const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;
/// Largest `dinput8.dll` we accept from an archive.
const MAX_DLL_BYTES: u64 = 128 * 1024 * 1024;
const USER_AGENT: &str = concat!("re-cap-mod-manager/", env!("CARGO_PKG_VERSION"));

/// Which REFramework builds to install.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Channel {
    /// `praydog/REFramework-nightly`: rebuilt often, follows game updates.
    #[default]
    Nightly,
    /// `praydog/REFramework`: tagged releases.
    Stable,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Channel::Nightly, Channel::Stable];

    pub fn repository(self) -> &'static str {
        match self {
            Channel::Nightly => "praydog/REFramework-nightly",
            Channel::Stable => "praydog/REFramework",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Channel::Nightly => "Nightly",
            Channel::Stable => "Stable",
        }
    }

    /// The releases page, for showing to the user.
    pub fn releases_url(self) -> String {
        format!("https://github.com/{}/releases", self.repository())
    }
}

/// Errors produced while fetching or installing REFramework.
#[derive(Debug, Error)]
pub enum InstallError {
    #[error("could not determine the user's data directory")]
    NoDataDir,
    #[error("network request to {url} failed: {message}")]
    Network { url: String, message: String },
    #[error("unexpected answer from GitHub: {0}")]
    BadRelease(String),
    #[error("release {tag} has no Street Fighter 6 archive (looked for {expected})")]
    NoAsset { tag: String, expected: String },
    #[error("download is larger than {MAX_DOWNLOAD_BYTES} bytes")]
    TooLarge,
    #[error("download is corrupt: expected SHA-256 {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("download is incomplete: expected {expected} bytes, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("archive does not contain {REFRAMEWORK_DLL}: {0}")]
    BadArchive(String),
    #[error("failed to access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("invalid install record {path}: {message}")]
    Record { path: PathBuf, message: String },
}

impl InstallError {
    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }

    fn network(url: &str, err: impl std::fmt::Display) -> Self {
        Self::Network {
            url: url.to_owned(),
            message: err.to_string(),
        }
    }
}

/// The archive to download from a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub channel: Channel,
    pub tag: String,
    pub asset_name: String,
    pub download_url: String,
    pub size: u64,
    /// Lower-case hex SHA-256 published by GitHub, when it has one.
    pub sha256: Option<String>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// Picks the SF6 archive from a GitHub "latest release" JSON document.
pub fn parse_release(channel: Channel, json: &[u8]) -> Result<ReleaseInfo, InstallError> {
    let release: ApiRelease =
        serde_json::from_slice(json).map_err(|e| InstallError::BadRelease(e.to_string()))?;
    let asset = ASSET_NAMES
        .iter()
        .find_map(|wanted| {
            release
                .assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(wanted))
        })
        .ok_or_else(|| InstallError::NoAsset {
            tag: release.tag_name.clone(),
            expected: ASSET_NAMES.join(" or "),
        })?;
    let sha256 = match asset.digest.as_deref() {
        None => None,
        Some(digest) => {
            let hex = digest
                .strip_prefix("sha256:")
                .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| InstallError::BadRelease(format!("unknown digest {digest}")))?;
            Some(hex.to_ascii_lowercase())
        }
    };
    Ok(ReleaseInfo {
        channel,
        tag: release.tag_name,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        size: asset.size,
        sha256,
    })
}

/// HTTP client for [`fetch_latest`] and [`download`]. It uses the system's
/// proxy settings (`HTTPS_PROXY` and friends) and certificate store.
pub fn http_agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_recv_body(Some(std::time::Duration::from_secs(120)))
        .build()
        .new_agent()
}

/// Asks GitHub for the latest release of `channel`. `api_base` is
/// [`GITHUB_API`] except in tests.
pub fn fetch_latest(
    agent: &ureq::Agent,
    api_base: &str,
    channel: Channel,
) -> Result<ReleaseInfo, InstallError> {
    let url = format!("{api_base}/repos/{}/releases/latest", channel.repository());
    let response = agent
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| InstallError::network(&url, e))?;
    let mut body = Vec::new();
    response
        .into_body()
        .into_with_config()
        .limit(4 * 1024 * 1024)
        .reader()
        .read_to_end(&mut body)
        .map_err(|e| InstallError::network(&url, e))?;
    parse_release(channel, &body)
}

/// Downloads the release archive, checking its size and published SHA-256.
/// `progress` is called with (bytes so far, expected total).
pub fn download(
    agent: &ureq::Agent,
    release: &ReleaseInfo,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<u8>, InstallError> {
    if release.size > MAX_DOWNLOAD_BYTES {
        return Err(InstallError::TooLarge);
    }
    let url = &release.download_url;
    let response = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| InstallError::network(url, e))?;
    let mut reader = response
        .into_body()
        .into_with_config()
        .limit(MAX_DOWNLOAD_BYTES + 1)
        .reader();

    let mut data = Vec::with_capacity(release.size as usize);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| InstallError::network(url, e))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        if data.len() as u64 > MAX_DOWNLOAD_BYTES {
            return Err(InstallError::TooLarge);
        }
        progress(data.len() as u64, release.size);
    }
    verify(release, &data)?;
    Ok(data)
}

/// Checks downloaded bytes against the release's size and SHA-256.
pub fn verify(release: &ReleaseInfo, data: &[u8]) -> Result<(), InstallError> {
    if data.len() as u64 != release.size {
        return Err(InstallError::SizeMismatch {
            expected: release.size,
            actual: data.len() as u64,
        });
    }
    if let Some(expected) = &release.sha256 {
        let actual = sha256_hex(data);
        if &actual != expected {
            return Err(InstallError::ChecksumMismatch {
                expected: expected.clone(),
                actual,
            });
        }
    }
    Ok(())
}

/// Takes `dinput8.dll` out of a release archive (the shallowest one, if the
/// archive holds several).
pub fn extract_dll(archive: &[u8]) -> Result<Vec<u8>, InstallError> {
    let bad = |e: zip::result::ZipError| InstallError::BadArchive(e.to_string());
    let mut zip = zip::ZipArchive::new(io::Cursor::new(archive)).map_err(bad)?;
    let mut best: Option<(usize, usize)> = None;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(bad)?;
        let name = entry.name().map_err(bad)?.replace('\\', "/");
        let file_name = name.rsplit('/').next().unwrap_or_default();
        if entry.is_file() && file_name.eq_ignore_ascii_case(REFRAMEWORK_DLL) {
            let depth = name.matches('/').count();
            if best.is_none_or(|(_, d)| depth < d) {
                best = Some((i, depth));
            }
        }
    }
    let (index, _) = best.ok_or_else(|| InstallError::BadArchive("not found".into()))?;
    let entry = zip.by_index(index).map_err(bad)?;
    let mut dll = Vec::new();
    entry
        .take(MAX_DLL_BYTES + 1)
        .read_to_end(&mut dll)
        .map_err(|e| InstallError::BadArchive(e.to_string()))?;
    if dll.len() as u64 > MAX_DLL_BYTES || dll.is_empty() {
        return Err(InstallError::BadArchive("unexpected size".into()));
    }
    Ok(dll)
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What this tool installed, saved as `reframework.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRecord {
    pub channel: Channel,
    pub tag: String,
    pub asset_name: String,
    /// The game folder the DLL went into.
    pub game_root: PathBuf,
    /// SHA-256 of the installed `dinput8.dll`.
    pub dll_sha256: String,
    /// Seconds since the Unix epoch.
    pub installed_at: u64,
    /// Whether a `dinput8.dll` that was already there was backed up.
    pub backed_up: bool,
}

/// Result of [`Installer::uninstall`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallReport {
    /// Our DLL was deleted.
    pub removed: bool,
    /// The DLL was changed since we installed it, so it was left alone.
    pub kept_modified: bool,
    /// A DLL that was there before us was put back.
    pub restored_backup: bool,
    /// A backed-up DLL that could not be put back because the game folder
    /// has a `dinput8.dll` we did not install; it stays at this path.
    pub backup_left: Option<PathBuf>,
}

/// Installs and removes REFramework for one game folder.
#[derive(Debug, Clone)]
pub struct Installer {
    game_root: PathBuf,
    state_dir: PathBuf,
}

impl Installer {
    /// `state_dir` holds `reframework.json` and the backup of a previous DLL.
    pub fn new(game: &GameInstall, state_dir: impl Into<PathBuf>) -> Self {
        Self {
            game_root: game.root.clone(),
            state_dir: state_dir.into(),
        }
    }

    /// Default state directory: `$XDG_DATA_HOME/sf6-mod-manager`.
    pub fn default_state_dir() -> Result<PathBuf, InstallError> {
        directories::ProjectDirs::from("", "", APP_DIR_NAME)
            .map(|dirs| dirs.data_dir().to_path_buf())
            .ok_or(InstallError::NoDataDir)
    }

    fn record_path(&self) -> PathBuf {
        self.state_dir.join("reframework.json")
    }

    fn backup_path(&self) -> PathBuf {
        self.state_dir
            .join("reframework-backup")
            .join(REFRAMEWORK_DLL)
    }

    fn dll_path(&self) -> PathBuf {
        self.game_root.join(REFRAMEWORK_DLL)
    }

    /// What this tool installed into this game folder, if anything.
    pub fn record(&self) -> Result<Option<InstallRecord>, InstallError> {
        let path = self.record_path();
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(InstallError::io(&path, e)),
        };
        let record: InstallRecord =
            serde_json::from_slice(&text).map_err(|e| InstallError::Record {
                path,
                message: e.to_string(),
            })?;
        Ok((record.game_root == self.game_root).then_some(record))
    }

    /// Whether the DLL in the game folder is still the one we installed.
    fn is_ours(&self, record: &InstallRecord) -> Result<bool, InstallError> {
        let path = self.dll_path();
        match fs::read(&path) {
            Ok(bytes) => Ok(sha256_hex(&bytes) == record.dll_sha256),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(InstallError::io(&path, e)),
        }
    }

    /// Writes `dll` into the game folder. A `dinput8.dll` that this tool did
    /// not install is backed up first (once) and put back by
    /// [`Installer::uninstall`].
    pub fn install(
        &self,
        release: &ReleaseInfo,
        dll: &[u8],
    ) -> Result<InstallRecord, InstallError> {
        fs::create_dir_all(&self.state_dir).map_err(|e| InstallError::io(&self.state_dir, e))?;
        let previous = self.record()?;
        let target = self.dll_path();

        let ours = match &previous {
            Some(record) => self.is_ours(record)?,
            None => false,
        };
        let mut backed_up = previous.as_ref().is_some_and(|r| r.backed_up);
        if target.exists() && !ours && !self.backup_path().exists() {
            let backup = self.backup_path();
            let parent = backup.parent().expect("backup has a parent");
            fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
            fs::copy(&target, &backup).map_err(|e| InstallError::io(&target, e))?;
            backed_up = true;
        }

        // Write next to the target, then rename over it.
        let mut temp = tempfile::Builder::new()
            .prefix(".dinput8-")
            .tempfile_in(&self.game_root)
            .map_err(|e| InstallError::io(&self.game_root, e))?;
        temp.write_all(dll)
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|e| InstallError::io(temp.path(), e))?;
        temp.persist(&target)
            .map_err(|e| InstallError::io(&target, e.error))?;

        let record = InstallRecord {
            channel: release.channel,
            tag: release.tag.clone(),
            asset_name: release.asset_name.clone(),
            game_root: self.game_root.clone(),
            dll_sha256: sha256_hex(dll),
            installed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default(),
            backed_up,
        };
        let path = self.record_path();
        let json = serde_json::to_vec_pretty(&record).expect("record serializes");
        fs::write(&path, json).map_err(|e| InstallError::io(&path, e))?;
        tracing::info!(tag = %record.tag, "installed REFramework");
        Ok(record)
    }

    /// Removes the DLL this tool installed, unless it was changed since, and
    /// puts back a backed-up DLL. Does nothing without an install record.
    pub fn uninstall(&self) -> Result<UninstallReport, InstallError> {
        let mut report = UninstallReport::default();
        let Some(record) = self.record()? else {
            return Ok(report);
        };
        let target = self.dll_path();
        if self.is_ours(&record)? {
            fs::remove_file(&target).map_err(|e| InstallError::io(&target, e))?;
            report.removed = true;
        } else if target.exists() {
            report.kept_modified = true;
        }

        let backup = self.backup_path();
        if backup.exists() {
            if target.exists() {
                report.backup_left = Some(backup);
            } else {
                fs::copy(&backup, &target).map_err(|e| InstallError::io(&backup, e))?;
                fs::remove_file(&backup).map_err(|e| InstallError::io(&backup, e))?;
                report.restored_backup = true;
            }
        }
        let path = self.record_path();
        fs::remove_file(&path).map_err(|e| InstallError::io(&path, e))?;
        tracing::info!(?report, "uninstalled REFramework");
        Ok(report)
    }
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
