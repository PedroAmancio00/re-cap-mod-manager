# re-cap-mod-manager

A native Linux mod manager for **Street Fighter 6** (Steam + Proton), inspired by
Fluffy Mod Manager. Written in Rust with [egui](https://github.com/emilk/egui).

> **Status:** early development. Nothing is usable yet.

## Goals (v1)

- Detect the SF6 Steam install automatically (multiple libraries, Flatpak Steam).
- Import mods from `.zip`, `.7z` or folders into a managed library.
- Enable, disable and reorder mods; group them by character or category.
- Deploy by generating a patch PAK. The original game PAKs are never modified.
- Profiles, and a one-click **Restore vanilla**.
- Detect REFramework and check the Proton DLL override.

Support for other RE Engine games may come later; the PAK crate is kept game-agnostic.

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

## Safety

Using mods online may carry risk. Prefer offline modes when playing with mods.

## License

[AGPL-3.0](LICENSE).
