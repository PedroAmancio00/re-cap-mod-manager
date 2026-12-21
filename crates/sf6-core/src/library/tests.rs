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

#[test]
fn imports_zip_with_variants() {
    let dir = tempfile::tempdir().unwrap();
    let src = sample_pack(dir.path());
    let archive = dir.path().join("ryu_gi_pack.zip");
    zip_dir(&src, &archive);

    let library = ModLibrary::new(dir.path().join("library"));
    let mods = library.import(&archive).unwrap();
    assert_eq!(mods.len(), 2);

    let black = &mods[0];
    assert_eq!(black.id, ModId("ryu-black-gi".into()));
    assert_eq!(black.kind, ModKind::Pak);
    assert_eq!(black.author.as_deref(), Some("Tester"));
    assert_eq!(black.category, Category::Character("Ryu".into()));
    assert_eq!(black.source_archive, "ryu_gi_pack.zip");

    let white = &mods[1];
    assert_eq!(white.kind, ModKind::LooseFiles);
    assert_eq!(white.screenshot.as_deref(), Some("screenshot.jpg"));
    assert_eq!(
        fs::read(
            library
                .files_dir(&white.id)
                .join("natives/stm/chara/a.tex.1")
        )
        .unwrap(),
        b"white"
    );
    assert!(library.root().join("ryu-white-gi/screenshot.jpg").is_file());

    // Round trip through mod.toml.
    assert_eq!(library.list().unwrap(), {
        let mut sorted = mods.clone();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        sorted
    });
    // Staging directories are cleaned up.
    let leftovers: Vec<_> = fs::read_dir(library.root())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn imports_7z_and_folder() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("Cammy HUD");
    touch(&src, "reframework/autorun/cammy_hud.lua", b"-- lua");

    let library = ModLibrary::new(dir.path().join("library"));
    let from_folder = library.import(&src).unwrap();
    assert_eq!(from_folder.len(), 1);
    assert_eq!(from_folder[0].name, "Cammy HUD");
    assert_eq!(from_folder[0].kind, ModKind::REFrameworkScript);
    assert_eq!(from_folder[0].category, Category::Character("Cammy".into()));

    let archive = dir.path().join("cammy.7z");
    sevenz_rust2::compress_to_path(&src, &archive).unwrap();
    let from_7z = library.import(&archive).unwrap();
    assert_eq!(from_7z.len(), 1);
    // Content at the archive root is named after the archive.
    assert_eq!(from_7z[0].id, ModId("cammy".into()));
    assert_eq!(from_7z[0].files, from_folder[0].files);

    // Importing the same name again gets a distinct id.
    let again = library.import(&src).unwrap();
    assert_eq!(again[0].id, ModId("cammy-hud-2".into()));
}

#[test]
fn failed_import_leaves_library_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("empty");
    touch(&src, "readme.txt", b"nothing here");

    let library = ModLibrary::new(dir.path().join("library"));
    assert!(matches!(
        library.import(&src),
        Err(ImportError::NoModContent)
    ));
    assert!(matches!(
        library.import(&dir.path().join("mod.rar")),
        Err(ImportError::UnsupportedSource(_))
    ));
    assert_eq!(fs::read_dir(library.root()).unwrap().count(), 0);
}

#[test]
fn removes_mods_and_rejects_bad_ids() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("Stage Mod");
    touch(&src, "natives/stm/stage/s.tex.1", b"s");

    let library = ModLibrary::new(dir.path().join("library"));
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
