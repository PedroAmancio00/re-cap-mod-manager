//! A plain-text report of the game folder and the last deploy, for users to
//! paste into a bug report. It reads files only; nothing is changed.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;

use std::collections::HashSet;
use std::path::PathBuf;

use ree_pak::{Compression, PakReader, PathHash};

use crate::deploy::DeployManifest;
use crate::model::Mod;
use crate::reframework::REFRAMEWORK_DLL;
use crate::GameInstall;

/// The asset hashes of the game's own PAKs, to tell whether a mod's file
/// replaces something the game has.
#[derive(Debug, Default)]
pub struct GameIndex {
    hashes: HashSet<PathHash>,
    /// PAKs that could not be read (e.g. encrypted tables), with the reason.
    pub unreadable: Vec<(String, String)>,
    /// PAKs that were read.
    pub read: Vec<String>,
}

impl GameIndex {
    /// Reads the entry tables of every `*.pak` in the game folder except
    /// `skip` (the files this tool wrote).
    pub fn load(game: &GameInstall, skip: &[PathBuf]) -> Self {
        let mut index = Self::default();
        let mut names: Vec<String> = fs::read_dir(&game.root)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.to_ascii_lowercase().ends_with(".pak"))
            .filter(|n| !skip.iter().any(|s| s.as_os_str() == n.as_str()))
            .collect();
        names.sort();
        for name in names {
            let reader = File::open(game.root.join(&name))
                .map_err(|e| e.to_string())
                .and_then(|f| PakReader::new(BufReader::new(f)).map_err(|e| e.to_string()));
            match reader {
                Ok(reader) => {
                    index.hashes.extend(reader.entries().iter().map(|e| e.hash));
                    index.read.push(name);
                }
                Err(err) => index.unreadable.push((name, err)),
            }
        }
        index
    }

    /// Whether every game PAK was read. If not, a file that seems to be
    /// missing may be in a PAK that could not be read.
    pub fn is_complete(&self) -> bool {
        !self.read.is_empty() && self.unreadable.is_empty()
    }

    pub fn contains(&self, game_path: &str) -> bool {
        self.hashes.contains(&PathHash::of(game_path))
    }

    /// The loose `natives/` files of `m` that no game PAK has. Such files are
    /// never loaded unless something else refers to them, so they usually
    /// mean the mod was made for another game version.
    pub fn missing_files(&self, m: &Mod) -> Vec<String> {
        m.options
            .iter()
            .flat_map(|o| &o.files)
            .map(|f| f.0.as_str())
            .filter(|f| f.starts_with("natives/") && !self.contains(f))
            .map(str::to_owned)
            .collect()
    }
}

/// Builds the report. `manifest` is the current deploy manifest, if any, and
/// `mods` the library, used to check the deployed mods' files against the
/// game's own PAKs.
pub fn report(game: &GameInstall, manifest: Option<&DeployManifest>, mods: &[Mod]) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "RE:CAP Mod Manager {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "Game: {}", game.game.name);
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
            let mod_ids: Vec<&str> = m.mods.iter().map(|id| id.0.as_str()).collect();
            let _ = writeln!(out, "  mods: {}", mod_ids.join(", "));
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

            let ours: Vec<PathBuf> = m.created_files.iter().map(|f| f.path.clone()).collect();
            let index = GameIndex::load(game, &ours);
            let _ = writeln!(out, "\nDeployed files checked against the game's own PAKs:");
            for (name, err) in &index.unreadable {
                let _ = writeln!(out, "  could not read {name}: {err}");
            }
            if !index.is_complete() {
                let _ = writeln!(out, "  (not checked: not every game PAK is readable)");
            } else {
                for id in &m.mods {
                    let Some(library_mod) = mods.iter().find(|x| &x.id == id) else {
                        continue;
                    };
                    write_mod_check(&mut out, &index, library_mod);
                }
            }
        }
    }
    out
}

fn write_mod_check(out: &mut String, index: &GameIndex, m: &Mod) {
    let loose = m
        .options
        .iter()
        .flat_map(|o| &o.files)
        .filter(|f| f.0.starts_with("natives/"))
        .count();
    let missing = index.missing_files(m);
    let _ = writeln!(
        out,
        "  {}: {} of {} loose files exist in the game",
        m.id.0,
        loose - missing.len(),
        loose
    );
    for path in missing.iter().take(25) {
        let _ = writeln!(out, "    not in the game: {path}");
    }
    if missing.len() > 25 {
        let _ = writeln!(out, "    ... and {} more", missing.len() - 25);
    }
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
            game: &crate::games::SF6,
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
        let text = report(&game, Some(&manifest), &[]);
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
        // The fake base PAK has a bad table, so it is reported as unreadable.
        assert!(text.contains("could not read re_chunk_000.pak"), "{text}");
    }

    #[test]
    fn finds_mod_files_missing_from_the_game() {
        use crate::model::{Category, ModFile, ModKind, ModOption, OptionRole};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let file = File::create(root.join("re_chunk_000.pak")).unwrap();
        let mut writer = PakWriter::new(file, 2, WriteCompression::Store).unwrap();
        writer
            .add("natives/STM/streaming/part/title_start.mov.1", b"m")
            .unwrap();
        writer.add("natives/stm/gui/title.gui.1.x64", b"g").unwrap();
        writer.finish().unwrap();
        let game = GameInstall {
            root,
            game: &crate::games::SF6,
            version_hint: None,
        };
        let m = Mod {
            id: ModId("fs".into()),
            name: "fs".into(),
            author: None,
            version: None,
            description: None,
            category: Category::Ui,
            source_archive: String::new(),
            screenshot: None,
            options: vec![ModOption {
                id: "main".into(),
                name: "fs".into(),
                description: None,
                role: OptionRole::Variant,
                kind: ModKind::LooseFiles,
                files: [
                    "natives/stm/streaming/part/TITLE_START.mov.1",
                    "natives/stm/gui/title.gui.1.x64",
                    "natives/stm/gui/title.gui.2.x64",
                ]
                .iter()
                .map(|f| ModFile((*f).into()))
                .collect(),
            }],
        };
        let index = GameIndex::load(&game, &[]);
        assert!(index.is_complete());
        assert_eq!(index.read, ["re_chunk_000.pak"]);
        assert_eq!(index.missing_files(&m), ["natives/stm/gui/title.gui.2.x64"]);
    }

    #[test]
    fn an_encrypted_game_pak_makes_the_index_incomplete() {
        // RE4's PAKs have encrypted entry tables (flag 0x08). A readable mod
        // PAK next to them must not make the check look conclusive.
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("re_chunk_000.pak"),
            b"KPKA\x04\x00\x08\x00\x00\x00\x00\x00hash",
        )
        .unwrap();
        let file = File::create(dir.path().join("re_chunk_000.pak.patch_001.pak")).unwrap();
        PakWriter::new(file, 0, WriteCompression::Store)
            .unwrap()
            .finish()
            .unwrap();
        let game = GameInstall {
            game: &crate::games::RE4,
            root: dir.path().to_path_buf(),
            version_hint: None,
        };
        let index = GameIndex::load(&game, &[]);
        assert_eq!(index.read.len(), 1);
        assert_eq!(index.unreadable.len(), 1);
        assert!(!index.is_complete());
    }
}
