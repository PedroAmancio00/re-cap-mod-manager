# Architecture

The project is a Cargo workspace with three crates and strict layering:

```
app (egui GUI)  ──▶  sf6-core (domain logic)  ──▶  ree-pak (PAK format)
```

- `ree-pak` knows nothing about Street Fighter 6.
- `sf6-core` knows nothing about egui.
- `app` contains no file-format logic.

## Data locations (XDG)

| What | Path |
|---|---|
| Config | `~/.config/sf6-mod-manager/config.toml` |
| Mod library | `~/.local/share/sf6-mod-manager/mods/<mod_id>/` |
| Profiles | `~/.local/share/sf6-mod-manager/profiles/*.toml` |
| Deploy manifest | `~/.local/share/sf6-mod-manager/deploy.json` |

## Safety rules

- Never write to the original game PAKs.
- Deploys are atomic: build in a temporary directory, move into place, roll back on failure.
- The previous deploy manifest is backed up before every deploy.
- No game assets in the repository, including test fixtures.

## Deploy (`sf6-core::deploy`)

1. **Plan.** Enabled mods are taken in load order, and later mods win. Each mod's `.pak` files are applied in file-name order, then its loose `natives/` files, all keyed by path hash. `reframework/` files become plain copies. Any target provided by more than one mod is reported as a conflict.
2. **Undo the previous deploy.** If a manifest exists, it is copied to `deploy.json.bak` and that deploy is undone first.
3. **Pre-check.** Deploy refuses to overwrite any existing file it did not create.
4. **Write.**
   - The merged patch PAK is built in a temporary file inside the game directory, then moved to `re_chunk_000.pak.patch_<next>.pak` without overwriting anything.
   - REFramework files are copied in the same way.
   - Every created file is recorded with its SHA-256 hash.
5. **Commit or roll back.** `deploy.json` is written atomically. If any step fails, every file created so far is deleted.

**Undeploy** deletes only the files in the manifest whose hash still matches. A file that changed is kept and reported; for example, a game update may have reused our patch number. Folders created for REFramework files are left in place.

**Restore vanilla** runs undeploy, then recommends Steam's "Verify integrity of game files" in two cases: a deployed file had changed, or patch PAKs exist after a gap in the numbering.

**Game updates** are detected by comparing the Steam build id stored in the manifest with the current one.
