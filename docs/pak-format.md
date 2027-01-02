# RE Engine PAK format

Notes on the PAK archive format used by RE Engine games, including Street Fighter 6,
as far as this project needs it. All values are little-endian.

Status: implemented in `ree-pak`. The format comes from public sources; findings from real
installs are noted where they exist. Items marked _verify locally_ are still unconfirmed.

On a real SF6 install (reported on 2026-12-21), `re_chunk_000.pak` was v4.0 with an
unencrypted table (flags `0`), there were no official patch PAKs, and the game started
with our `patch_001` deployed.

## Sources

| Ref | Source | Notes |
|---|---|---|
| [S1] | [eigeen/ree-pak-rs](https://github.com/eigeen/ree-pak-rs) (MIT), `ree-pak-core/src/{spec,pak,read,write}` | Most complete open-source reader/writer. Primary reference. |
| [S2] | [Ekey/REE.PAK.Tool](https://github.com/Ekey/REE.PAK.Tool) | C# unpacker/packer; packer README shows mods written as `re_chunk_000.pak.patch_NNN.pak`. |
| [S3] | [Steam guide: Modding Monster Hunter Rise Safely](https://steamcommunity.com/sharedfiles/filedetails/?id=2791694098) | Patch PAK numbering must be unbroken; official updates can take over "mod" numbers. |
| [S4] | [SF6 store page, app 1364780](https://store.steampowered.com/app/1364780/Street_Fighter_6) | App id. |

## Layout overview

```
+-------------------------+  offset 0
| Header (16 bytes)       |
+-------------------------+
| Entry table             |  total_files * entry_size (48 bytes for v4)
+-------------------------+
| optional trailers       |  depend on feature flags, see below
+-------------------------+
| file payloads           |  each at entry.offset, possibly compressed
+-------------------------+
```

File names are **not stored**; entries are identified only by two hashes of their path.

## Header (16 bytes) [S1 `spec/header.rs`]

| Offset | Type | Field |
|---|---|---|
| 0 | `[u8; 4]` | magic `KPKA` |
| 4 | `u8` | major version (`4` for current games; `2` for very old ones) |
| 5 | `u8` | minor version (`0`, `1`, `2` seen) |
| 6 | `u16` | feature flags |
| 8 | `u32` | total files |
| 12 | `u32` | hash (writers set `0`) |

### Feature flags [S1 `pak/flag.rs`]

| Bit | Meaning | Trailer read after the entry table, in this order |
|---|---|---|
| `0x10` | extra u32 | `u32` |
| `0x04` | extra data (RE9 and later) | 9 bytes |
| `0x40` | entry remap table | `u64 count`, then `count * 16` bytes |
| `0x08` | encrypted entry table | 128-byte RSA-encrypted key (see below) |
| `0x20` | chunk table | chunk table; some entry offsets become chunk indices |

Other bits are unknown; the reader rejects them.

## Entry (v4.x, 48 bytes) [S1 `spec/entry.rs`]

| Offset | Type | Field |
|---|---|---|
| 0 | `u32` | hash of lower-cased path |
| 4 | `u32` | hash of upper-cased path |
| 8 | `u64` | offset of payload |
| 16 | `u64` | compressed size |
| 24 | `u64` | uncompressed size |
| 32 | `u64` | attributes |
| 40 | `u64` | checksum (writers set `0`) |

Version 2.0 uses a 24-byte entry (`offset`, `uncompressed_size`, `hash_lower`, `hash_upper`)
with no compression. Out of scope.

### Attributes [S1 `pak/flag.rs`, `KnownAttr`]

| Bits | Meaning |
|---|---|
| `0x0000_000F` | compression: `0` none, `1` raw deflate (no zlib header), `2` zstd |
| `0x00FF_0000` | per-file resource encryption type |
| `0x0100_0000` | `offset` is a chunk index (only with the chunk-table flag) |

## Path hashing [S1 `utf16_hash.rs`]

```
hash_lower = murmur3_32(utf16le(ascii_lowercase(path)), seed = 0xFFFFFFFF)
hash_upper = murmur3_32(utf16le(ascii_uppercase(path)), seed = 0xFFFFFFFF)
```

- Paths use forward slashes and start at `natives/`, e.g.
  `natives/stm/camera/collisionfilter/defaultcamera.cfil.7`.
- Only ASCII letters change case.
- Known value [S1 test `test_compatibility_with_known_values`]: the path above gives
  `lower = 0x65B486A1`, `upper = 0x958EDD0C`. This was re-checked with an independent
  implementation during this research.
- A 64-bit key `(upper << 32) | lower` identifies an entry; merging and conflict detection
  can work on this key without knowing the path.

## Encrypted entry table (flag `0x08`) [S1 `pak/cipher/pak.rs`]

The 128 bytes after the trailers are an RSA-encrypted key. Decrypting it, a plain modpow
with the public modulus and exponent `65537` from [S1], gives `key`. Then
`table[i] ^= (i + key[i % 32] * key[i % 29]) as u8`.

Game PAKs use this. **Patch PAKs do not need it.** Community packers write unencrypted
v4.0 tables and the game loads them [S1 `write/mod.rs`, S2]. We only need decryption to
read official PAKs, which v1 does not do (see Scope).

Per-file resource encryption (attribute bits `0x00FF_0000`) exists for some file types.
Mod PAKs do not use it. The v1 reader reports such entries as unsupported.

## Patch PAK loading and naming

- The game loads `re_chunk_000.pak`, then `re_chunk_000.pak.patch_001.pak`,
  `..._002.pak`, and so on in order. A later PAK overrides earlier entries with the same
  hash [S2, S3].
- **The chain must be unbroken.** Loading stops at the first missing number [S3].
- **Official updates also ship patch PAKs** with the next free number. A mod PAK sitting at
  that number gets overwritten by the update or shadows it [S3].
- Some newer RE Engine titles also use `re_chunk_000.pak.sub_000.pak` (and patches of it).
  _Verify locally_ which base PAKs the current SF6 build ships.

### Rule for this project

1. Scan the game root for `re_chunk_000.pak.patch_(\d{3}).pak`.
2. Take the highest number in the contiguous run that starts at 001, ignoring our own PAK
   (recorded in the deploy manifest), and use `max + 1`.
3. Write exactly **one** merged PAK there. Record its name and hash in the manifest.
4. On startup, compare the Steam build id with the manifest. If it changed, warn the user
   before anything else. An update may have reused our number, so the user must undeploy
   and redeploy.
5. Undeploy deletes only the file named in the manifest, and only if its hash still matches.
6. A patch PAK after a gap (e.g. `001, 002, 004`) is never loaded by the game. Report such
   files to the user; do not fill the gap blindly, because that would also activate the
   stray PAK after it.

Implemented in `ree_pak::patch` (`PatchScan`, `patch_file_name`).

### Resident Evil 4 (2023)

Read from a real install, Steam build 22377325, on 2026-12-27:

| PAK | Version | Flags | Entries |
|---|---|---|---|
| `re_chunk_000.pak` | 4.0 | `0x08` (encrypted table) | 142124 |
| `re_chunk_000.pak.patch_001.pak` to `patch_006.pak` | 4.0 | `0x08` | 701 to 19296 |
| `dlc/re_dlc_stm_<app id>.pak` | 4.0 | none | 23 and 25 |

- The naming rule is the same as SF6's: `re4.exe` contains the format string
  `%ls.patch_%03d.pak`. With six official patches, a deploy writes `patch_007`.
- Asset paths also start at `natives/stm/`, and the path hash is the same: 47 of the 48
  entries of the DLC PAKs match paths from the RE4 file list in [S2].
- The app cannot check a mod's files against the game, because the official entry tables
  are encrypted. It says so instead of reporting files as missing.
- _Verify locally:_ that this build loads our unencrypted patch PAK without REFramework.
  REFramework has code that restores loading of unencrypted PAKs in some newer RE Engine
  games; whether RE4 needs it is not known.

## Loose-file mods (`natives/...` folders)

SF6 does not read loose files on its own. Fluffy-style loose-file mods can therefore be
**packed into our merged patch PAK**: each file's path relative to the mod root (starting at
`natives/`) is hashed as above. This avoids needing a loose-file loader plugin.

## Implementation scope for `ree-pak`

| In v1 | Out of v1 |
|---|---|
| Read v4.x header and plain entry table; flags `0x10`/`0x04`/`0x40` accepted (their trailers are not needed) | Decrypting entry tables (`0x08`) |
| Extract entries: none / deflate / zstd | Chunk tables (`0x20`) |
| Path → hash | Per-file resource decryption |
| Write v4.0, no flags, stored or zstd payloads (`PakWriter`); entry table sorted by hash | v2.0 archives |

Deploys write **stored** (uncompressed) entries, like ree-pak-rs's writer [S1]. REE.Packer
(Ekey's REE.PAK.Tool) compresses some entries, but never movies, Wwise banks or packages
(magic `0x75B22630`, `REMV`, `BKHD`, `AKPK`, or `ftyp` at offset 4), because the game streams
those straight from the PAK. It also sorts the entry table by the 64-bit hash
(`upper << 32 | lower`), and so do we. An early build of this tool zstd-compressed every entry
and wrote the table unsorted, and the game hung on a grey screen with a mod that replaces the
title movies.

Reading official game PAKs is not needed for v1. We only read **mod** PAKs, to merge them,
and our own output. An encrypted or chunked PAK gives a clear "unsupported" error.

Implementation: our own code, written from this document. `ree-pak-rs` is not on crates.io
(checked 2026-12-21), and our needs are a small subset of it. Its MIT license allows
adapting small parts with attribution if needed. Tests use synthetic PAKs only.

## To verify on a real install (manual, `docs/manual-testing.md`)

- [ ] Version/flags of current SF6 base and official patch PAKs.
- [ ] Highest official `patch_NNN` at the time of testing; whether `sub_` PAKs exist.
- [ ] Game loads an unencrypted v4.0 PAK with stored entries at `max + 1`.
- [ ] A mod that replaces `.mov` files (e.g. a faster start-up mod) gets past the title screen.
