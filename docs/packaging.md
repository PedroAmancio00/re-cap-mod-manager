# Packaging

RE:CAP Mod Manager ships as an **AppImage** and as a **Flatpak**. Both use the
application id `io.github.pedroamancio00.ReCapModManager`.

Shared desktop integration files live in `packaging/linux/`:

| File | Purpose |
|---|---|
| `io.github.pedroamancio00.ReCapModManager.desktop` | Desktop entry |
| `io.github.pedroamancio00.ReCapModManager.metainfo.xml` | AppStream metadata |

The application icon is in `assets/icons/hicolor/<size>x<size>/apps/` as PNGs at
64, 128, 256 and 512 px. Both packages install these files, the `.desktop` file
finds them by application id, and the 256 px one is embedded in the binary as
the window icon.

When the version changes, update `Cargo.toml` and add a `<release>` entry to
the metainfo file.

## AppImage

Requirements: a Rust toolchain and
[appimagetool](https://github.com/AppImage/appimagetool/releases).

```sh
APPIMAGETOOL=/path/to/appimagetool packaging/appimage/build-appimage.sh
```

The script builds the release binary, assembles `target/AppDir` and writes
`dist/RE-CAP_Mod_Manager-<version>-x86_64.AppImage`. It runs appimagetool with
`--appimage-extract-and-run`, so FUSE is not needed at build time.

The release workflow (`.github/workflows/release.yml`) builds the AppImage on
Ubuntu 22.04 for every `v*` tag and attaches it to a draft GitHub release. The
binary only links `libc`, `libm` and `libgcc_s`; graphics and windowing
libraries are loaded at runtime from the host.

## Flatpak

The manifest is `packaging/flatpak/io.github.pedroamancio00.ReCapModManager.yml`.
It builds offline, so the crate sources must be generated from `Cargo.lock`
first with `flatpak-cargo-generator` from
[flatpak-builder-tools](https://github.com/flatpak/flatpak-builder-tools/tree/master/cargo):

```sh
python3 flatpak-cargo-generator.py Cargo.lock \
  -o packaging/flatpak/cargo-sources.json
```

Regenerate it whenever `Cargo.lock` changes. It is not committed.

Then build and install:

```sh
flatpak-builder --user --install --force-clean \
  --install-deps-from=flathub build-dir \
  packaging/flatpak/io.github.pedroamancio00.ReCapModManager.yml
flatpak run io.github.pedroamancio00.ReCapModManager
```

### Permissions

The app needs to read Steam's library list and the game's app manifest, read
launch options from `localconfig.vdf` (for the REFramework check), and write the
patch PAK and REFramework files into the game folder. The manifest grants:

| Permission | Why |
|---|---|
| `--filesystem=~/.local/share/Steam` | Native Steam (most distributions) |
| `--filesystem=~/.steam` | Native Steam symlinks used by some distributions |
| `--filesystem=~/.var/app/com.valvesoftware.Steam/.local/share/Steam` | Flatpak Steam |
| `--filesystem=~/.var/app/com.valvesoftware.Steam/data/Steam` | Flatpak Steam (older layout) |
| `--filesystem=~/.var/app/com.valvesoftware.Steam/.steam:ro` | Flatpak Steam's `registry.vdf`, read to tell whether the game is running |
| `--socket=wayland`, `--socket=fallback-x11`, `--share=ipc`, `--device=dri` | Window and GPU rendering |
| `--share=network` | Downloading REFramework from GitHub, only when the user presses the button in the REFramework window |

Inside the sandbox the app cannot see the game's process, so it reads Steam's
`registry.vdf` (`apps/1364780/Running`) to know whether the game is running.
Native builds check the process list instead.

The mod library, profiles, config and deploy manifest stay inside the
sandbox's own XDG directories (`~/.var/app/<app id>/`), so they need no extra
permission. File pickers go through the XDG desktop portal, so importing an
archive from anywhere works without extra access.

### Steam libraries on other drives

If SF6 is installed in a Steam library outside the paths above (for example
`/mnt/games/SteamLibrary`), grant that folder to the app:

```sh
flatpak override --user \
  --filesystem=/mnt/games/SteamLibrary \
  io.github.pedroamancio00.ReCapModManager
```

[Flatseal](https://flathub.org/apps/com.github.tchx84.Flatseal) can do the same
from a GUI. Without this, detection finds the library in `libraryfolders.vdf`
but cannot open it, and the app reports that the game was not found.
