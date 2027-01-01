//! Integration tests against a fake game directory.

use std::fs;
use std::io::Cursor;

use ree_pak::{PakReader, PathHash};

use super::*;
use crate::games::{RE4, SF6};
use crate::model::ModId;

const OFFICIAL_1: &[u8] = b"official patch 1";
const OFFICIAL_2: &[u8] = b"official patch 2";

struct Fixture {
    _dir: tempfile::TempDir,
    game: GameInstall,
    library: ModLibrary,
    manifest: PathBuf,
    mods: HashMap<&'static str, Mod>,
}

impl Fixture {
    fn deployer(&self) -> Deployer<'_> {
        Deployer::new(&self.game, &self.library, self.manifest.clone())
    }

    fn mods(&self, names: &[&str]) -> Vec<Mod> {
        names.iter().map(|n| self.mods[n].clone()).collect()
    }

    fn root(&self) -> &Path {
        &self.game.root
    }
}

fn touch(path: &Path, content: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn pak_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = PakWriter::new(
        Cursor::new(Vec::new()),
        entries.len() as u32,
        WriteCompression::Store,
    )
    .unwrap();
    for (path, data) in entries {
        writer.add(path, data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// Game dir with two official patches, and three mods:
/// - `loose`: loose files `a` and `shared`
/// - `pak`: a PAK with `shared` and `b`
/// - `script`: a REFramework script
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    touch(&root.join(SF6.executable), b"");
    touch(&root.join("re_chunk_000.pak"), b"base");
    touch(&root.join("re_chunk_000.pak.patch_001.pak"), OFFICIAL_1);
    touch(&root.join("re_chunk_000.pak.patch_002.pak"), OFFICIAL_2);

    let src = dir.path().join("src");
    touch(&src.join("loose/natives/stm/a.tex.1"), b"A");
    touch(
        &src.join("loose/natives/stm/shared.tex.1"),
        b"shared from loose",
    );
    touch(
        &src.join("pak/costume.pak"),
        &pak_bytes(&[
            ("natives/stm/shared.tex.1", b"shared from pak"),
            ("natives/stm/b.tex.1", b"B"),
        ]),
    );
    touch(&src.join("script/reframework/autorun/hud.lua"), b"-- lua");

    let library = ModLibrary::new(dir.path().join("library"), &SF6);
    let mut mods = HashMap::new();
    for name in ["loose", "pak", "script"] {
        let m = library.import(&src.join(name)).unwrap().remove(0);
        mods.insert(name, m);
    }

    Fixture {
        game: GameInstall {
            game: &SF6,
            root,
            version_hint: Some("100".into()),
        },
        library,
        manifest: dir.path().join("state/deploy.json"),
        mods,
        _dir: dir,
    }
}

fn read_patch(root: &Path, name: &str, path: &str) -> Option<Vec<u8>> {
    let file = File::open(root.join(name)).unwrap();
    PakReader::new(BufReader::new(file))
        .unwrap()
        .read_path(path)
        .unwrap()
}

const PATCH_3: &str = "re_chunk_000.pak.patch_003.pak";

#[test]
fn deploys_merged_pak_and_scripts() {
    let fx = fixture();
    let report = fx
        .deployer()
        .deploy(&fx.mods(&["loose", "pak", "script"]))
        .unwrap();

    assert_eq!(report.pak_file, Some(PathBuf::from(PATCH_3)));
    assert_eq!(report.pak_entries, 3);
    assert_eq!(report.copied_files, 1);
    assert_eq!(
        read_patch(fx.root(), PATCH_3, "natives/stm/shared.tex.1").unwrap(),
        b"shared from pak",
        "later mod wins"
    );
    assert_eq!(
        read_patch(fx.root(), PATCH_3, "natives/stm/a.tex.1").unwrap(),
        b"A"
    );
    assert_eq!(
        read_patch(fx.root(), PATCH_3, "natives/stm/b.tex.1").unwrap(),
        b"B"
    );
    assert_eq!(
        fs::read(fx.root().join("reframework/autorun/hud.lua")).unwrap(),
        b"-- lua"
    );

    assert_eq!(report.conflicts.len(), 1);
    let conflict = &report.conflicts[0];
    assert_eq!(
        conflict.target,
        ConflictTarget::PakEntry {
            hash: PathHash::of("natives/stm/shared.tex.1"),
            path: Some("natives/stm/shared.tex.1".into()),
        }
    );
    assert_eq!(conflict.winner(), &ModId("pak".into()));

    // Like community patch PAKs: stored entries, table sorted by hash.
    let pak = File::open(fx.root().join(PATCH_3)).unwrap();
    let reader = PakReader::new(BufReader::new(pak)).unwrap();
    assert!(reader
        .entries()
        .iter()
        .all(|e| matches!(e.compression(), Ok(ree_pak::Compression::None))));
    assert!(reader
        .entries()
        .windows(2)
        .all(|w| w[0].hash.as_u64() < w[1].hash.as_u64()));

    let manifest = fx.deployer().manifest().unwrap().unwrap();
    assert_eq!(manifest.created_files.len(), 2);
    assert_eq!(manifest.game_build_id.as_deref(), Some("100"));

    // Official files are untouched.
    assert_eq!(
        fs::read(fx.root().join("re_chunk_000.pak.patch_002.pak")).unwrap(),
        OFFICIAL_2
    );
}

#[test]
fn redeploy_replaces_previous_and_keeps_backup() {
    let fx = fixture();
    fx.deployer().deploy(&fx.mods(&["loose", "pak"])).unwrap();
    let report = fx.deployer().deploy(&fx.mods(&["pak", "loose"])).unwrap();

    assert_eq!(report.previous.unwrap().removed, [PathBuf::from(PATCH_3)]);
    assert_eq!(report.pak_file, Some(PathBuf::from(PATCH_3)));
    assert_eq!(
        read_patch(fx.root(), PATCH_3, "natives/stm/shared.tex.1").unwrap(),
        b"shared from loose"
    );
    assert!(fx.deployer().backup_path().is_file());
    assert!(!fx.root().join("re_chunk_000.pak.patch_004.pak").exists());
}

#[test]
fn undeploy_restores_original_state() {
    let fx = fixture();
    let before = listing(fx.root());
    fx.deployer()
        .deploy(&fx.mods(&["loose", "pak", "script"]))
        .unwrap();
    let report = fx.deployer().undeploy().unwrap();

    assert_eq!(report.removed.len(), 2);
    assert!(report.modified.is_empty() && report.missing.is_empty());
    assert!(fx.deployer().manifest().unwrap().is_none());
    // Only the (now empty) script folders remain.
    let after: Vec<_> = listing(fx.root())
        .into_iter()
        .filter(|p| !p.starts_with("reframework"))
        .collect();
    assert_eq!(after, before);
    // Undeploy with nothing deployed is a no-op.
    assert_eq!(fx.deployer().undeploy().unwrap(), UndeployReport::default());
}

#[test]
fn files_changed_by_a_game_update_are_kept() {
    let mut fx = fixture();
    fx.deployer().deploy(&fx.mods(&["pak"])).unwrap();

    // A game update ships its own patch_003, replacing ours.
    fs::write(fx.root().join(PATCH_3), b"official patch 3").unwrap();
    fx.game.version_hint = Some("101".into());

    assert_eq!(
        fx.deployer().check_game_update().unwrap(),
        Some(GameUpdate {
            deployed_build: "100".into(),
            current_build: "101".into()
        })
    );
    let report = fx.deployer().restore_vanilla().unwrap();
    assert_eq!(report.undeploy.modified, [PathBuf::from(PATCH_3)]);
    assert!(report.suggest_verify);
    assert_eq!(
        fs::read(fx.root().join(PATCH_3)).unwrap(),
        b"official patch 3"
    );
    assert_eq!(fx.deployer().check_game_update().unwrap(), None);
}

#[test]
fn refuses_to_overwrite_user_files() {
    let fx = fixture();
    touch(
        &fx.root().join("reframework/autorun/hud.lua"),
        b"user script",
    );
    let before = listing(fx.root());

    let err = fx
        .deployer()
        .deploy(&fx.mods(&["pak", "script"]))
        .unwrap_err();
    assert!(matches!(err, DeployError::WouldOverwrite(_)));
    assert_eq!(listing(fx.root()), before);
    assert!(fx.deployer().manifest().unwrap().is_none());
}

#[test]
fn failure_midway_rolls_back() {
    let fx = fixture();
    // A file where the script folder should be makes the copy step fail
    // after the patch PAK was written.
    touch(&fx.root().join("reframework"), b"not a folder");
    let before = listing(fx.root());

    assert!(fx.deployer().deploy(&fx.mods(&["pak", "script"])).is_err());
    assert_eq!(listing(fx.root()), before);
    assert!(fx.deployer().manifest().unwrap().is_none());
}

#[test]
fn scripts_only_deploy_writes_no_pak() {
    let fx = fixture();
    let report = fx.deployer().deploy(&fx.mods(&["script"])).unwrap();
    assert_eq!(report.pak_file, None);
    assert!(!fx.root().join(PATCH_3).exists());
}

#[test]
fn reports_unreachable_patches() {
    let fx = fixture();
    touch(&fx.root().join("re_chunk_000.pak.patch_007.pak"), b"stray");
    let report = fx.deployer().deploy(&fx.mods(&["pak"])).unwrap();
    assert_eq!(report.pak_file, Some(PathBuf::from(PATCH_3)));
    assert_eq!(report.unreachable_patches, [7]);
    assert!(fx.deployer().restore_vanilla().unwrap().suggest_verify);
}

/// All files under `root`, relative and sorted; temp files would show up here.
fn listing(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path.strip_prefix(root).unwrap().to_path_buf());
            }
        }
    }
    out.sort();
    out
}

#[test]
fn addon_options_override_their_base_without_a_conflict() {
    let fx = fixture();
    let src = fx._dir.path().join("src/Outfit");
    touch(&src.join("Outfit/modinfo.ini"), b"name=Outfit\n");
    touch(&src.join("Outfit/natives/stm/body.mesh.1"), b"coat");
    touch(&src.join("Outfit/natives/stm/hat.mesh.1"), b"hat");
    touch(
        &src.join("Addon - no coat/modinfo.ini"),
        b"name=Addon - no coat\n",
    );
    touch(
        &src.join("Addon - no coat/natives/stm/body.mesh.1"),
        b"no coat",
    );
    let outfit = fx.library.import(&src).unwrap().remove(0);
    let ids: Vec<String> = outfit.options.iter().map(|o| o.id.clone()).collect();

    // Base only: the coat stays.
    let report = fx
        .deployer()
        .deploy(&[outfit.with_options(&ids[..1])])
        .unwrap();
    assert_eq!(report.pak_entries, 2);
    assert_eq!(
        read_patch(fx.root(), PATCH_3, "natives/stm/body.mesh.1").unwrap(),
        b"coat"
    );

    // Base and addon: the addon wins, and that is not a conflict.
    let report = fx.deployer().deploy(&[outfit.with_options(&ids)]).unwrap();
    assert_eq!(report.pak_entries, 2);
    assert!(report.conflicts.is_empty());
    assert_eq!(
        read_patch(fx.root(), PATCH_3, "natives/stm/body.mesh.1").unwrap(),
        b"no coat"
    );
    assert_eq!(
        read_patch(fx.root(), PATCH_3, "natives/stm/hat.mesh.1").unwrap(),
        b"hat"
    );
}

#[test]
fn re4_deploys_after_its_official_patches_and_restores() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    touch(&root.join(RE4.executable), b"");
    touch(&root.join("re_chunk_000.pak"), b"base");
    // The game ships six patches.
    for n in 1..=6 {
        touch(
            &root.join(format!("re_chunk_000.pak.patch_{n:03}.pak")),
            b"official",
        );
    }
    let src = dir.path().join("Leon suit");
    let asset = "natives/STM/_Chainsaw/Character/ch/cha0/cha000/body.tex.143221013";
    touch(&src.join(asset), b"suit");

    let library = ModLibrary::new(dir.path().join("library"), &RE4);
    let mods = library.import(&src).unwrap();
    assert_eq!(
        mods[0].category,
        crate::Category::Character("Leon".to_owned())
    );
    let game = GameInstall {
        game: &RE4,
        root: root.clone(),
        version_hint: None,
    };
    let deployer = Deployer::new(&game, &library, dir.path().join("deploy.json"));
    deployer.deploy(&mods).unwrap();
    let patch = "re_chunk_000.pak.patch_007.pak";
    assert_eq!(read_patch(&root, patch, asset).unwrap(), b"suit");

    let report = deployer.restore_vanilla().unwrap();
    assert_eq!(report.undeploy.removed, [PathBuf::from(patch)]);
    assert!(!report.suggest_verify);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 8);
}
