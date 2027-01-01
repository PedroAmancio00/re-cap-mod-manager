use std::fs::{self, File};
use std::io::Write;

use super::*;
use crate::model::{Category, ModKind};

fn touch(root: &Path, rel: &str, content: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn zip_dir(src: &Path, dest: &Path) {
    let mut zip = zip::ZipWriter::new(File::create(dest).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    let mut stack = vec![src.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(src)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                zip.add_directory(&name, options).unwrap();
                stack.push(path);
            } else {
                zip.start_file(&name, options).unwrap();
                zip.write_all(&fs::read(&path).unwrap()).unwrap();
            }
        }
    }
    zip.finish().unwrap();
}

/// A Fluffy-style pack with two variants and a screenshot.
fn sample_pack(dir: &Path) -> PathBuf {
    let src = dir.join("src");
    touch(&src, "Ryu Gi/modinfo.ini", b"name=Ryu Gi\nauthor=Tester\n");
    touch(
        &src,
        "Ryu Gi/White/modinfo.ini",
        b"name=Ryu White Gi\nscreenshot=shot.jpg\n",
    );
    touch(&src, "Ryu Gi/White/shot.jpg", b"jpg");
    touch(&src, "Ryu Gi/White/natives/stm/chara/a.tex.1", b"white");
    touch(&src, "Ryu Gi/Black/modinfo.ini", b"name=Ryu Black Gi\n");
    touch(&src, "Ryu Gi/Black/black.pak", b"KPKA");
    src
}

fn option_ids(m: &Mod) -> Vec<&str> {
    m.options.iter().map(|o| o.id.as_str()).collect()
}

#[test]
fn imports_zip_with_variants_as_one_mod() {
    let dir = tempfile::tempdir().unwrap();
    let src = sample_pack(dir.path());
    let archive = dir.path().join("ryu_gi_pack.zip");
    zip_dir(&src, &archive);

    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    let mods = library.import(&archive).unwrap();
    assert_eq!(mods.len(), 1);

    let ryu = &mods[0];
    assert_eq!(ryu.id, ModId("ryu-gi".into()));
    assert_eq!(ryu.name, "Ryu Gi");
    assert_eq!(ryu.author.as_deref(), Some("Tester"));
    assert_eq!(ryu.category, Category::Character("Ryu".into()));
    assert_eq!(ryu.source_archive, "ryu_gi_pack.zip");
    assert_eq!(ryu.screenshot.as_deref(), Some("screenshot.jpg"));
    assert!(library.root().join("ryu-gi/screenshot.jpg").is_file());

    assert_eq!(option_ids(ryu), ["ryu-black-gi", "ryu-white-gi"]);
    let (black, white) = (&ryu.options[0], &ryu.options[1]);
    assert_eq!(black.name, "Ryu Black Gi");
    assert_eq!(black.kind, ModKind::Pak);
    assert_eq!(black.role, OptionRole::Variant);
    assert_eq!(white.kind, ModKind::LooseFiles);
    assert_eq!(ryu.kind(), ModKind::Pak);
    assert_eq!(
        fs::read(
            library
                .option_dir(&ryu.id, &white.id)
                .join("natives/stm/chara/a.tex.1")
        )
        .unwrap(),
        b"white"
    );
    // A PAK variant and a loose-file variant do not overlap: both on.
    assert_eq!(ryu.default_options(), ["ryu-black-gi", "ryu-white-gi"]);

    // Round trip through mod.toml.
    assert_eq!(library.list().unwrap(), mods);
    // Staging directories are cleaned up.
    let leftovers: Vec<_> = fs::read_dir(library.root())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty());
}

/// The layout of a common Nexus download: sibling option folders with their
/// own `modinfo.ini`, one of them an addon, and no enclosing `modinfo.ini`.
#[test]
fn groups_sibling_folders_and_detects_addons() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    touch(
        &src,
        "Mai Outfit.3 Retouching/modinfo.ini",
        b"name=Mai Outfit.3 Retouching\nauthor=Someone\nversion=1.3\n",
    );
    touch(
        &src,
        "Mai Outfit.3 Retouching/natives/stm/mai/body.mesh.1",
        b"base",
    );
    touch(
        &src,
        "zAddon. Remove the coat/modinfo.ini",
        b"name=zAddon. Remove the coat\nauthor=Someone\nversion=1.3\ndescription=No coat\n",
    );
    touch(
        &src,
        "zAddon. Remove the coat/natives/stm/mai/body.mesh.1",
        b"no coat",
    );
    let archive = dir
        .path()
        .join("Mai Outfit.3 Retouching-2715-1-3-1754655935.zip");
    zip_dir(&src, &archive);

    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    let mods = library.import(&archive).unwrap();
    assert_eq!(mods.len(), 1);
    let mai = &mods[0];
    assert_eq!(mai.name, "Mai Outfit.3 Retouching");
    assert_eq!(mai.author.as_deref(), Some("Someone"));
    assert_eq!(mai.version.as_deref(), Some("1.3"));
    assert_eq!(mai.description, None);
    assert_eq!(mai.category, Category::Character("Mai".into()));
    assert_eq!(
        option_ids(mai),
        ["mai-outfit-3-retouching", "zaddon-remove-the-coat"]
    );
    assert_eq!(mai.options[1].role, OptionRole::Addon);
    assert_eq!(mai.options[1].description.as_deref(), Some("No coat"));
    // The base is on by default, the addon is not.
    assert_eq!(mai.default_options(), ["mai-outfit-3-retouching"]);
}

#[test]
fn screenshot_names_ignore_case() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("Faster Startup 1.3");
    touch(
        &src,
        "modinfo.ini",
        b"name=Faster Startup 1.3\nscreenshot=skip.jpg\n",
    );
    touch(&src, "Skip.jpg", b"jpg");
    touch(&src, "natives/stm/product/gui/a.tex.1", b"a");

    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    let m = library.import(&src).unwrap().remove(0);
    assert_eq!(m.screenshot.as_deref(), Some("screenshot.jpg"));
    assert_eq!(
        fs::read(library.root().join(&m.id.0).join("screenshot.jpg")).unwrap(),
        b"jpg"
    );
}

#[test]
fn reads_nexus_upload_dates() {
    assert_eq!(
        nexus_upload_date("Faster Startup 1.3-164-1-3-1687205254.zip").as_deref(),
        Some("2023-06-19")
    );
    assert_eq!(
        nexus_upload_date("Mai Outfit.3 Retouching-2715-1-3-1754655935.7z").as_deref(),
        Some("2025-08-08")
    );
    assert_eq!(
        nexus_upload_date("Faster Startup 1.3-164-1-3-1687205254").as_deref(),
        Some("2023-06-19"),
        "folder names keep their dots"
    );
    assert_eq!(nexus_upload_date("ryu_gi_pack.zip"), None);
    assert_eq!(nexus_upload_date("Mod-2.zip"), None);
}

#[test]
fn download_suffixes_are_removed_from_names() {
    assert_eq!(
        clean_download_name("Mai Outfit.3 Retouching-2715-1-3-1754655935"),
        "Mai Outfit.3 Retouching"
    );
    assert_eq!(clean_download_name("Faster-Startup-2"), "Faster-Startup-2");
    assert_eq!(clean_download_name("1754655935"), "1754655935");
}

#[test]
fn migrates_mods_from_the_old_layout() {
    let dir = tempfile::tempdir().unwrap();
    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    let mod_dir = library.root().join("old");
    touch(&mod_dir, "files/natives/stm/a.tex.1", b"a");
    touch(
        &mod_dir,
        "mod.toml",
        br#"id = "old"
name = "Old Mod"
source_archive = "old.zip"
kind = "LooseFiles"
files = ["natives/stm/a.tex.1"]

[category]
type = "Other"
"#,
    );

    let m = library.get(&ModId("old".into())).unwrap();
    assert_eq!(option_ids(&m), ["main"]);
    assert_eq!(m.options[0].name, "Old Mod");
    assert_eq!(m.kind(), ModKind::LooseFiles);
    assert!(library
        .option_dir(&m.id, "main")
        .join("natives/stm/a.tex.1")
        .is_file());
    assert!(!mod_dir.join("files").exists());
    // The rewritten mod.toml reads back the same.
    assert_eq!(library.get(&m.id).unwrap(), m);
}

#[test]
fn imports_7z_and_folder() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("Cammy HUD");
    touch(&src, "reframework/autorun/cammy_hud.lua", b"-- lua");

    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    let from_folder = library.import(&src).unwrap();
    assert_eq!(from_folder.len(), 1);
    assert_eq!(from_folder[0].name, "Cammy HUD");
    assert_eq!(from_folder[0].kind(), ModKind::REFrameworkScript);
    assert!(!from_folder[0].has_options());
    assert_eq!(from_folder[0].category, Category::Character("Cammy".into()));

    let archive = dir.path().join("cammy.7z");
    sevenz_rust2::compress_to_path(&src, &archive).unwrap();
    let from_7z = library.import(&archive).unwrap();
    assert_eq!(from_7z.len(), 1);
    // Content at the archive root is named after the archive.
    assert_eq!(from_7z[0].id, ModId("cammy".into()));
    assert_eq!(from_7z[0].options[0].files, from_folder[0].options[0].files);

    // Importing the same name again gets a distinct id.
    let again = library.import(&src).unwrap();
    assert_eq!(again[0].id, ModId("cammy-hud-2".into()));
}

#[test]
fn imports_rar() {
    let dir = tempfile::tempdir().unwrap();
    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    let archive = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/rar/rar5-solid-references.rar");
    let mods = library.import(&archive).unwrap();
    assert_eq!(mods.len(), 1);
    assert_eq!(mods[0].name, "Cammy HUD");
    assert_eq!(mods[0].options[0].files.len(), 4);
}

#[test]
fn failed_import_leaves_library_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("empty");
    touch(&src, "readme.txt", b"nothing here");

    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    assert!(matches!(
        library.import(&src),
        Err(ImportError::NoModContent)
    ));
    assert!(matches!(
        library.import(&dir.path().join("mod.tar")),
        Err(ImportError::UnsupportedSource(_))
    ));
    assert_eq!(fs::read_dir(library.root()).unwrap().count(), 0);
}

#[test]
fn removes_mods_and_rejects_bad_ids() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("Stage Mod");
    touch(&src, "natives/stm/stage/s.tex.1", b"s");

    let library = ModLibrary::new(dir.path().join("library"), &crate::games::SF6);
    let id = library.import(&src).unwrap().remove(0).id;
    assert_eq!(library.get(&id).unwrap().category, Category::Stage);

    for bad in ["..", "../library", "", ".import-x", "a/b"] {
        assert!(matches!(
            library.remove(&ModId(bad.into())),
            Err(ImportError::NotFound(_))
        ));
    }
    library.remove(&id).unwrap();
    assert!(library.list().unwrap().is_empty());
}

#[test]
fn slugs_are_safe() {
    assert_eq!(slug("Ryu: Classic Gi (v2)!"), "ryu-classic-gi-v2");
    assert_eq!(slug("日本語"), "mod");
    assert_eq!(slug(&"a".repeat(100)).len(), 48);
}
