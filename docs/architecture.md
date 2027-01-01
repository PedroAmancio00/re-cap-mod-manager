# Architecture

The project is a Cargo workspace with three crates and strict layering:

```
app (egui GUI)  ──▶  sf6-core (domain logic)  ──▶  ree-pak (PAK format)
```

- `ree-pak` knows nothing about any particular game.
- `sf6-core` knows nothing about egui.
- `app` contains no file-format logic.

## Supported games (`sf6-core::games`)

Everything that differs between games is in one `GameDefinition` per game:
Steam app id, executable, base PAK, REFramework archive names, characters and
weapon words used to categorize mods, and where the game's data is kept. The
rest of the code only reads the definition. To add an RE Engine game, add a
`GameId` and its definition.

| Game | App id | Executable | Data directory |
|---|---|---|---|
| Street Fighter 6 | 1364780 | `StreetFighter6.exe` | `~/.local/share/sf6-mod-manager/` |
| Resident Evil 4 (2023) | 2050650 | `re4.exe` | `~/.local/share/sf6-mod-manager/games/re4/` |

SF6 keeps the top-level data directory, and the app its `sf6-mod-manager`
directory name, so that existing installs need no migration.

The config file has the active game and a `[games.<id>]` table for each game.
Older files, with SF6's settings at the top level, are still read.

## Data locations (XDG)

The paths below are for SF6; other games have the same layout in their own
data directory.

| What | Path |
|---|---|
| Config | `~/.config/sf6-mod-manager/config.toml` |
| Mod library | `~/.local/share/sf6-mod-manager/mods/<mod_id>/` |
| Profiles | `~/.local/share/sf6-mod-manager/profiles/*.toml` |
| Deploy manifest | `~/.local/share/sf6-mod-manager/deploy.json` |
| REFramework install record | `~/.local/share/sf6-mod-manager/reframework.json` |
| Backup of a `dinput8.dll` found before installing REFramework | `~/.local/share/sf6-mod-manager/reframework-backup/` |

## Safety rules

- Never write to the original game PAKs.
- Deploys are atomic: build in a temporary directory, move into place, roll back on failure.
- The previous deploy manifest is backed up before every deploy.
- No game assets in the repository, including test fixtures.
- The network is used only when the user presses the REFramework download button.

## Deploy (`sf6-core::deploy`)

1. **Plan.** Enabled mods are taken in load order, and later mods win. Each mod's `.pak` files are applied in file-name order, then its loose `natives/` files, all keyed by path hash. `reframework/` files become plain copies. Any target provided by more than one mod is reported as a conflict.
2. **Undo the previous deploy.** If a manifest exists, it is copied to `deploy.json.bak` and that deploy is undone first.
3. **Pre-check.** Deploy refuses to overwrite any existing file it did not create.
4. **Write.**
   - The merged patch PAK is built in a temporary file inside the game directory, then moved to `<base PAK>.patch_<next>.pak` without overwriting anything.
   - REFramework files are copied in the same way.
   - Every created file is recorded with its SHA-256 hash.
5. **Commit or roll back.** `deploy.json` is written atomically. If any step fails, every file created so far is deleted.

**Undeploy** deletes only the files in the manifest whose hash still matches. A file that changed is kept and reported; for example, a game update may have reused our patch number. Folders created for REFramework files are left in place.

**Restore vanilla** runs undeploy, then recommends Steam's "Verify integrity of game files" in two cases: a deployed file had changed, or patch PAKs exist after a gap in the numbering.

**Game updates** are detected by comparing the Steam build id stored in the manifest with the current one.

## REFramework install (`sf6-core::reframework::install`)

The REFramework window can download REFramework from its official GitHub
releases: `praydog/REFramework-nightly` (default) or `praydog/REFramework`.

1. Ask the GitHub API for the latest release and pick the game's own archive (`SF6.zip`, `RE4.zip`), or else the
   all-games `REFramework.zip` that newer nightlies ship.
2. Download it (at most 256 MiB), then check its size and the SHA-256 that
   GitHub publishes for release assets, when the release has one.
3. Take only `dinput8.dll` out of the archive, as REFramework's instructions
   say for non-VR use, and write it into the game folder through a temporary
   file and a rename.
4. Record the release and the DLL's SHA-256 in `reframework.json`. A
   `dinput8.dll` that was there before (not ours) is backed up once.

Uninstall (and Restore vanilla) deletes the DLL only if it still matches the
record, then puts the backup back. A DLL changed by hand is left alone.
