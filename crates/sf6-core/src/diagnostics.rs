//! A plain-text report of the game folder and the last deploy, for users to
//! paste into a bug report. It reads files only; nothing is changed.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

use ree_pak::{Compression, PakReader};

use crate::deploy::DeployManifest;
use crate::reframework::REFRAMEWORK_DLL;
use crate::GameInstall;

/// Builds the report. `manifest` is the current deploy manifest, if any.
pub fn report(game: &GameInstall, manifest: Option<&DeployManifest>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "RE:CAP Mod Manager {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "Game folder: {}", game.root.display());
    let _ = writeln!(
        out,
        "Steam build id: {}",
        game.version_hint.as_deref().unwrap_or("unknown")
    );
    let _ = writeln!(
        out,
        "{REFRAMEWORK_DLL} present: {}",
        game.root.join(REFRAMEWORK_DLL).is_file()
    );

    let _ = writeln!(out, "\nPAK files in the game folder:");
    let mut paks: Vec<(String, u64)> = fs::read_dir(&game.root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let size = e.metadata().ok()?.len();
            name.to_ascii_lowercase()
                .ends_with(".pak")
                .then_some((name, size))
        })
        .collect();
    paks.sort();
    if paks.is_empty() {
        let _ = writeln!(out, "  (none)");
    }
    for (name, size) in &paks {
        let ours = manifest.is_some_and(|m| {
            m.created_files
                .iter()
                .any(|f| f.path.as_os_str() == name.as_str())
        });
        let _ = writeln!(
            out,
            "  {name}  {size} bytes  {}{}",
            raw_header(&game.root.join(name)),
            if ours { "  (written by this tool)" } else { "" }
        );
    }
    if paks
        .iter()
        .any(|(n, _)| n.to_ascii_lowercase().contains(".sub_"))
    {
        let _ = writeln!(
            out,
            "  Note: sub_ PAKs found; this layout is not handled by the deploy yet."
        );
    }

    let _ = writeln!(out, "\nLast deploy:");
    match manifest {
        None => {
            let _ = writeln!(out, "  none");
        }
        Some(m) => {
            let mods: Vec<&str> = m.mods.iter().map(|id| id.0.as_str()).collect();
            let _ = writeln!(out, "  mods: {}", mods.join(", "));
            let _ = writeln!(
                out,
                "  build id at deploy: {}",
                m.game_build_id.as_deref().unwrap_or("unknown")
            );
            for file in &m.created_files {
                let _ = writeln!(out, "  {}  {} bytes", file.path.display(), file.size);
                if file.path.extension().is_some_and(|e| e == "pak") {
                    let _ = writeln!(out, "    {}", describe_pak(&game.root.join(&file.path)));
                }
            }
        }
    }
    out
}

/// Version, feature flags and file count from a PAK's first 16 bytes,
/// without parsing the rest (official PAKs may have encrypted tables).
fn raw_header(path: &Path) -> String {
    let mut buf = [0u8; 16];
    let read = File::open(path).and_then(|mut f| f.read_exact(&mut buf));
    match read {
        Err(err) => format!("[unreadable: {err}]"),
        Ok(()) if &buf[..4] != b"KPKA" => "[not a KPKA PAK]".to_owned(),
        Ok(()) => format!(
            "[v{}.{} flags {:#06x} files {}]",
            buf[4],
            buf[5],
            u16::from_le_bytes([buf[6], buf[7]]),
            u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]])
        ),
    }
}

/// One line on a PAK's header and entries.
fn describe_pak(path: &Path) -> String {
    let reader = File::open(path)
        .map_err(|e| e.to_string())
        .and_then(|f| PakReader::new(BufReader::new(f)).map_err(|e| e.to_string()));
    let reader = match reader {
        Ok(reader) => reader,
        Err(err) => return format!("could not read: {err}"),
    };
    let entries = reader.entries();
    let compressed = entries
        .iter()
        .filter(|e| !matches!(e.compression(), Ok(Compression::None)))
        .count();
    let sorted = entries
        .windows(2)
        .all(|w| w[0].hash.as_u64() <= w[1].hash.as_u64());
    format!(
        "{} entries, {} compressed, table sorted: {}",
        entries.len(),
        compressed,
        sorted
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::DeployedFile;
    use crate::model::ModId;
    use ree_pak::{PakWriter, WriteCompression};

    #[test]
    fn describes_game_paks_and_the_deploy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let ours = "re_chunk_000.pak.patch_002.pak";
        let file = File::create(root.join(ours)).unwrap();
        let mut writer = PakWriter::new(file, 1, WriteCompression::Store).unwrap();
        writer.add("natives/stm/a.tex.1", b"a").unwrap();
        writer.finish().unwrap();
        fs::write(
            root.join("re_chunk_000.pak"),
            b"KPKA\x04\x02\x08\x00\x10\x00\x00\x00hash",
        )
        .unwrap();

        let game = GameInstall {
            root: root.clone(),
            app_id: crate::SF6_APP_ID,
            version_hint: Some("26450656".into()),
        };
        let manifest = DeployManifest {
            version: 1,
            game_root: root.clone(),
            game_build_id: Some("26450656".into()),
            timestamp: 0,
            mods: vec![ModId("faster-startup".into())],
            created_files: vec![DeployedFile {
                path: ours.into(),
                sha256: String::new(),
                size: 0,
            }],
        };
        let text = report(&game, Some(&manifest));
        assert!(
            text.contains("re_chunk_000.pak  16 bytes  [v4.2 flags 0x0008 files 16]"),
            "{text}"
        );
        assert!(text.contains("(written by this tool)"));
        assert!(
            text.contains("1 entries, 0 compressed, table sorted: true"),
            "{text}"
        );
        assert!(text.contains("mods: faster-startup"));
    }
}
