# Manual testing checklist

Run these on a real Street Fighter 6 install before a release. Use offline modes only.

## Setup
- [ ] Fresh start: no `~/.config/sf6-mod-manager` and no `~/.local/share/sf6-mod-manager`.
- [ ] The game is detected automatically: native Steam, a secondary library, and Flatpak Steam.

## PAK format (see `docs/pak-format.md`)
- [ ] Note the version and flags of the base and official patch PAKs, and the highest official `patch_NNN`.
- [ ] Check whether `re_chunk_000.pak.sub_*` files exist.

## Deploy
- [ ] Import one PAK mod, one loose-file mod and one REFramework script.
- [ ] Deploy creates exactly one `re_chunk_000.pak.patch_<max+1>.pak` and the script file.
- [ ] The game launches and shows the mods.
- [ ] Reordering two conflicting mods and redeploying changes which one wins in game.

## Undeploy / restore
- [ ] "Restore vanilla" removes everything listed in `deploy.json`.
- [ ] The game launches unmodded.
- [ ] Steam "Verify integrity" reports nothing to re-download.

## Game update
- [ ] After a game update, the app warns that the build id changed.
- [ ] Restore vanilla keeps any patch file that the update replaced.

## Packaging
- [ ] The AppImage starts, shows its icon in the launcher and finds the game.
- [ ] The Flatpak finds the game in `~/.local/share/Steam` and in Flatpak Steam.
- [ ] With the game on another drive, the Flatpak finds it after `flatpak override --filesystem=<library>`.
- [ ] Deploy and restore vanilla work from the Flatpak.
