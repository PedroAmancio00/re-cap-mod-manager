#!/usr/bin/env bash
# Builds dist/RE-CAP_Mod_Manager-<version>-x86_64.AppImage.
#
# Requires: cargo, and appimagetool on PATH or in $APPIMAGETOOL
# (https://github.com/AppImage/appimagetool/releases/tag/continuous).
# The binary only links against glibc; graphics and windowing libraries
# (Vulkan/GL, Wayland, X11, xkbcommon) are loaded from the host at runtime.
set -euo pipefail

APP_ID="io.github.pedroamancio00.ReCapModManager"
BIN="re-cap-mod-manager"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

version="$(cargo metadata --no-deps --format-version 1 \
  | sed -n 's/.*"name":"re-cap-app","version":"\([^"]*\)".*/\1/p')"
appimagetool="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [[ -z "$appimagetool" ]]; then
  echo "appimagetool not found; set APPIMAGETOOL or add it to PATH" >&2
  exit 1
fi

cargo build --release --locked -p re-cap-app

appdir="$root/target/AppDir"
rm -rf "$appdir"
install -Dm755 "target/release/$BIN" "$appdir/usr/bin/$BIN"
install -Dm644 "packaging/linux/$APP_ID.desktop" "$appdir/usr/share/applications/$APP_ID.desktop"
install -Dm644 "packaging/linux/$APP_ID.svg" "$appdir/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg"
install -Dm644 "packaging/linux/$APP_ID.metainfo.xml" "$appdir/usr/share/metainfo/$APP_ID.appdata.xml"
cp "packaging/linux/$APP_ID.desktop" "$appdir/"
cp "packaging/linux/$APP_ID.svg" "$appdir/"
ln -s "$APP_ID.svg" "$appdir/.DirIcon"
ln -s "usr/bin/$BIN" "$appdir/AppRun"

mkdir -p dist
out="dist/RE-CAP_Mod_Manager-${version}-x86_64.AppImage"
# --appimage-extract-and-run lets appimagetool (itself an AppImage) run without FUSE.
ARCH=x86_64 "$appimagetool" --appimage-extract-and-run --no-appstream "$appdir" "$out"
echo "Built $out"
