# re-cap-mod-manager

A native Linux mod manager for **Street Fighter 6** and **Resident Evil 4** (the 2023
remake) on Steam + Proton, inspired by
Fluffy Mod Manager. Written in Rust with [egui](https://github.com/emilk/egui).

> **Status:** early development, not released yet. Version 0.1.0 runs from source.

## Features

- Detects the Steam install of each game (multiple libraries, Flatpak Steam), with a manual override.
- Imports mods from `.zip`, `.7z`, `.rar` or folders into a managed library.
- Enables, disables and reorders mods, groups them by character or category, and reports conflicts.
- Deploys by generating a patch PAK. The original game PAKs are never modified.
- Profiles, and a one-click **Restore vanilla**.
- Installs and checks REFramework, including the Proton DLL override.
- Blocks changes to the game folder while the game is running.

## Project status

Last updated 2027-01-02.

**Done:** milestones M0 to M8 of the original plan (game detection, PAK reader and writer,
library, deploy, GUI, profiles, AppImage and Flatpak packaging), plus mod options, the
REFramework download button, checking mod files against the game, per-file exclusion,
Resident Evil 4 support and `.rar` import.

**Waiting on tests on a real install** (see [docs/manual-testing.md](docs/manual-testing.md)):

- SF6: "Faster Startup 1.3" freezes the game after the Capcom logo, while the game works
  without it. Next step: run **Check against game** on it, then leave out its `.gui` files,
  and then its `.mov` files, to find the cause.
- RE4: confirm that the game loads our patch PAK (`patch_007`), first without REFramework.
- Import a real `.rar` mod through the GUI.
- Build and try the AppImage and the Flatpak. No release has been published.

**CI:** the `CI` workflow is disabled on GitHub, so run the checks below locally before
pushing. Re-enable it with `gh workflow enable CI`. The release workflow is still active.

## Documentation

| Document | Contents |
|---|---|
| [docs/architecture.md](docs/architecture.md) | Layering, supported games, data locations, deploy and safety rules |
| [docs/pak-format.md](docs/pak-format.md) | PAK format notes, sources and findings from real installs |
| [docs/manual-testing.md](docs/manual-testing.md) | Checklist for testing on a real install |
| [docs/packaging.md](docs/packaging.md) | AppImage and Flatpak builds and permissions |

Code, comments, docs and commit messages are in English, and commits follow
[Conventional Commits](https://www.conventionalcommits.org/).

## Supported games

Each supported game is a `GameDefinition` in `crates/sf6-core/src/games.rs`; the PAK crate
is kept game-agnostic.

## Workspace layout

| Crate | Purpose |
|---|---|
| `crates/ree-pak` | RE Engine PAK reader/writer. No game-specific logic. |
| `crates/sf6-core` | Game detection, mod library, deploy, profiles. No GUI code. |
| `crates/app` | egui/eframe GUI binary (`re-cap-mod-manager`). No file-format logic. |

## Building

Requires Rust 1.95 or newer.

```sh
cargo build --release
./target/release/re-cap-mod-manager
```

Checks (the same ones CI runs):

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

AppImage and Flatpak builds are described in [docs/packaging.md](docs/packaging.md).

## Using it

1. Start `re-cap-mod-manager`. Pick the game in the top bar; each game has its own mods and profiles. It is detected automatically, or you can set its folder in **Settings**.
2. Add mods with **Import archive…** (`.zip`/`.7z`/`.rar`) or **Import folder…**. One archive is one mod. Fluffy-style variant and addon folders inside it become options of that mod, chosen with the checkboxes under it. Variants that replace the same files are alternatives; addons (folders named "addon" or "optional") load after the variants and start off.
3. Tick the mods you want. Drag **☰** to change load order; mods lower in the list win conflicts, which are marked with ⚠.
4. Press **Deploy**. Press **Restore vanilla** to remove everything the manager created.
5. Script and plugin mods need REFramework. The **REFramework** panel checks the install and Steam's launch options, and shows the line to paste. Its **Download and install** button fetches the latest official build from GitHub, verifies it and installs `dinput8.dll`. It can update or uninstall it later, and **Restore vanilla** removes it too.

The window fits the Steam Deck screen in Desktop Mode.

## Safety

Using mods online may carry risk. Prefer offline modes when playing with mods.

## License

[AGPL-3.0](LICENSE).
