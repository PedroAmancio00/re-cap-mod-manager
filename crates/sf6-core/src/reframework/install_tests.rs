//! Tests run against a tiny local HTTP server instead of GitHub.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor};
use std::net::TcpListener;
use std::sync::Arc;

use super::*;
use crate::games::{RE4, SF6};

/// Serves fixed bodies by path on 127.0.0.1 until the test ends.
fn serve(routes: HashMap<String, Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = Arc::new(routes);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let routes = Arc::clone(&routes);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let path = request_line.split(' ').nth(1).unwrap_or_default();
                let (status, body) = match routes.get(path) {
                    Some(body) => ("200 OK", body.clone()),
                    None => ("404 Not Found", b"missing".to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            });
        }
    });
    base
}

fn local_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .build()
        .new_agent()
}

fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn release_json(base: &str, assets: &[(&str, &[u8])], with_digest: bool) -> Vec<u8> {
    let assets: Vec<serde_json::Value> = assets
        .iter()
        .map(|(name, data)| {
            let mut asset = serde_json::json!({
                "name": name,
                "browser_download_url": format!("{base}/download/{name}"),
                "size": data.len(),
            });
            if with_digest {
                asset["digest"] = format!("sha256:{}", sha256_hex(data)).into();
            }
            asset
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "tag_name": "nightly-01474-19a0010",
        "assets": assets,
    }))
    .unwrap()
}

fn game(dir: &Path) -> GameInstall {
    let root = dir.join("game");
    fs::create_dir_all(&root).unwrap();
    GameInstall {
        game: &SF6,
        root,
        version_hint: None,
    }
}

fn release(data: &[u8]) -> ReleaseInfo {
    ReleaseInfo {
        channel: Channel::Nightly,
        tag: "t1".into(),
        asset_name: "REFramework.zip".into(),
        download_url: String::new(),
        size: data.len() as u64,
        sha256: Some(sha256_hex(data)),
    }
}

#[test]
fn downloads_verifies_and_extracts_from_github_api() {
    let archive = zip_with(&[
        ("reframework/plugins/readme.txt", b"x"),
        ("DELETE_OPENVR_API_DLL_IF_YOU_WANT_TO_USE_OPENXR", b""),
        ("dinput8.dll", b"MZ real dll"),
        ("vr/dinput8.dll", b"MZ other"),
    ]);
    let json = release_json(
        "http://download.invalid",
        &[("csharp-api.zip", b"c"), ("REFramework.zip", &archive)],
        true,
    );
    let mut routes = HashMap::new();
    routes.insert(
        "/repos/praydog/REFramework-nightly/releases/latest".to_string(),
        json,
    );
    let base = serve(routes);
    let agent = local_agent();

    let mut info = fetch_latest(&agent, &base, &SF6, Channel::Nightly).unwrap();
    assert_eq!(info.tag, "nightly-01474-19a0010");
    assert_eq!(info.asset_name, "REFramework.zip");
    assert_eq!(info.sha256.as_deref(), Some(sha256_hex(&archive).as_str()));

    // Serve the archive locally instead of from the URL in the JSON.
    let mut routes = HashMap::new();
    routes.insert("/download/REFramework.zip".to_string(), archive.clone());
    info.download_url = format!("{}/download/REFramework.zip", serve(routes));
    let mut seen = 0;
    let data = download(&agent, &info, &mut |done, total| {
        assert_eq!(total, archive.len() as u64);
        seen = done;
    })
    .unwrap();
    assert_eq!(seen, archive.len() as u64);
    assert_eq!(extract_dll(&data).unwrap(), b"MZ real dll");
}

#[test]
fn rejects_corrupt_downloads() {
    let mut info = release(b"good bytes");
    assert!(verify(&info, b"good bytes").is_ok());
    assert!(matches!(
        verify(&info, b"evil bytes"),
        Err(InstallError::ChecksumMismatch { .. })
    ));
    assert!(matches!(
        verify(&info, b"short"),
        Err(InstallError::SizeMismatch { .. })
    ));
    info.sha256 = None;
    assert!(
        verify(&info, b"evil bytes").is_ok(),
        "size still checked only"
    );
}

#[test]
fn picks_the_asset_of_the_game() {
    let base = "http://x";
    let json = release_json(base, &[("RE4.zip", b"a"), ("SF6.zip", b"b")], false);
    let info = parse_release(&SF6, Channel::Stable, &json).unwrap();
    assert_eq!(info.asset_name, "SF6.zip");
    assert_eq!(info.sha256, None);
    let info = parse_release(&RE4, Channel::Stable, &json).unwrap();
    assert_eq!(info.asset_name, "RE4.zip");

    let json = release_json(base, &[("RE2.zip", b"a")], true);
    assert!(matches!(
        parse_release(&SF6, Channel::Stable, &json),
        Err(InstallError::NoAsset { .. })
    ));
    assert!(matches!(
        extract_dll(&zip_with(&[("readme.txt", b"x")])),
        Err(InstallError::BadArchive(_))
    ));
}

#[test]
fn install_update_and_uninstall() {
    let dir = tempfile::tempdir().unwrap();
    let game = game(dir.path());
    let installer = Installer::new(&game, dir.path().join("state"));
    let dll = game.root.join(REFRAMEWORK_DLL);

    assert_eq!(installer.uninstall().unwrap(), UninstallReport::default());
    let record = installer.install(&release(b"zip1"), b"dll v1").unwrap();
    assert_eq!(fs::read(&dll).unwrap(), b"dll v1");
    assert!(!record.backed_up);
    assert_eq!(installer.record().unwrap(), Some(record));

    // Updating replaces our own DLL without a backup.
    let record = installer.install(&release(b"zip2"), b"dll v2").unwrap();
    assert!(!record.backed_up);
    assert_eq!(fs::read(&dll).unwrap(), b"dll v2");

    let report = installer.uninstall().unwrap();
    assert!(report.removed);
    assert!(!dll.exists());
    assert_eq!(installer.record().unwrap(), None);
}

#[test]
fn a_users_own_dll_is_backed_up_and_restored() {
    let dir = tempfile::tempdir().unwrap();
    let game = game(dir.path());
    let installer = Installer::new(&game, dir.path().join("state"));
    let dll = game.root.join(REFRAMEWORK_DLL);
    fs::write(&dll, b"user's dll").unwrap();

    let record = installer.install(&release(b"zip"), b"ours").unwrap();
    assert!(record.backed_up);
    installer.install(&release(b"zip"), b"ours v2").unwrap();

    let report = installer.uninstall().unwrap();
    assert!(report.removed && report.restored_backup);
    assert_eq!(fs::read(&dll).unwrap(), b"user's dll");
}

#[test]
fn a_dll_changed_after_install_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let game = game(dir.path());
    let installer = Installer::new(&game, dir.path().join("state"));
    let dll = game.root.join(REFRAMEWORK_DLL);
    fs::write(&dll, b"user's dll").unwrap();
    installer.install(&release(b"zip"), b"ours").unwrap();
    fs::write(&dll, b"replaced by hand").unwrap();

    let report = installer.uninstall().unwrap();
    assert!(!report.removed && report.kept_modified);
    assert_eq!(fs::read(&dll).unwrap(), b"replaced by hand");
    // The original is not lost.
    let backup = report.backup_left.unwrap();
    assert_eq!(fs::read(backup).unwrap(), b"user's dll");
}
