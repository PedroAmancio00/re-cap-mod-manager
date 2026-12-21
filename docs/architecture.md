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
