# re-cap-mod-manager

A native Linux mod manager for **Street Fighter 6** and **Resident Evil 4** (the 2023
remake) on Steam + Proton, inspired by
Fluffy Mod Manager. Written in Rust with [egui](https://github.com/emilk/egui).

> **Status:** early development. Nothing is usable yet.

## Goals (v1)

- Detect the Steam install of each game automatically (multiple libraries, Flatpak Steam).
- Import mods from `.zip`, `.7z`, `.rar` or folders into a managed library.
- Enable, disable and reorder mods; group them by character or category.
- Deploy by generating a patch PAK. The original game PAKs are never modified.
- Profiles, and a one-click **Restore vanilla**.
- Detect REFramework and check the Proton DLL override.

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

Checks run in CI:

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
