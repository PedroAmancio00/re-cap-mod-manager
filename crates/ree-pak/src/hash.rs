//! Path hashing used to identify PAK entries.

use std::fmt;

/// Seed used by RE Engine for path hashes.
const SEED: u32 = 0xFFFF_FFFF;

/// The pair of hashes that identifies an entry in a PAK.
///
/// Paths are not stored in PAK files; entries are looked up by the murmur3
/// hash of their UTF-16LE path, once lower-cased and once upper-cased.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathHash {
    pub lower: u32,
    pub upper: u32,
}

impl PathHash {
    /// Hashes a game path such as `natives/stm/foo.tex.123`.
    ///
    /// Backslashes are normalized to forward slashes. Only ASCII letters change case,
    /// as in the game.
    pub fn of(path: &str) -> Self {
        let normalized = path.replace('\\', "/");
        Self {
            lower: hash_utf16(&normalized.to_ascii_lowercase()),
            upper: hash_utf16(&normalized.to_ascii_uppercase()),
        }
    }

    /// Combined 64-bit key: `upper << 32 | lower`.
    pub fn as_u64(self) -> u64 {
        (u64::from(self.upper) << 32) | u64::from(self.lower)
    }

    /// Inverse of [`PathHash::as_u64`].
    pub fn from_u64(key: u64) -> Self {
        Self {
            lower: key as u32,
            upper: (key >> 32) as u32,
        }
    }
}

impl fmt::Display for PathHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08x}{:08x}", self.upper, self.lower)
    }
}

fn hash_utf16(text: &str) -> u32 {
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    murmur3_32(&bytes, SEED)
}

/// MurmurHash3, x86 32-bit variant.
pub fn murmur3_32(data: &[u8], seed: u32) -> u32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;

    let mix = |k: u32| k.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);

    let mut h = seed;
    let mut blocks = data.chunks_exact(4);
    for block in &mut blocks {
        let k = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
        h ^= mix(k);
        h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }

    let tail = blocks.remainder();
    if !tail.is_empty() {
        let k = tail
            .iter()
            .enumerate()
            .fold(0u32, |k, (i, &b)| k | (u32::from(b) << (8 * i)));
        h ^= mix(k);
    }

    h ^= data.len() as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur3_reference_vectors() {
        // Standard MurmurHash3_x86_32 test vectors.
        assert_eq!(murmur3_32(b"", 0), 0);
        assert_eq!(murmur3_32(b"", 1), 0x514e_28b7);
        assert_eq!(murmur3_32(b"", 0xffff_ffff), 0x81f1_6f39);
        assert_eq!(murmur3_32(b"\x21\x43\x65\x87", 0), 0xf55b_516b);
        assert_eq!(murmur3_32(b"\x21\x43\x65", 0), 0x7e4a_8634);
        assert_eq!(murmur3_32(b"\x21\x43", 0), 0xa0f7_b07a);
        assert_eq!(murmur3_32(b"\x21", 0), 0x7266_1cf4);
        assert_eq!(murmur3_32(b"Hello, world!", 1234), 0xfaf6_cdb3);
    }

    #[test]
    fn known_game_path_hash() {
        // Value from eigeen/ree-pak-rs, see docs/pak-format.md.
        let hash = PathHash::of("natives/stm/camera/collisionfilter/defaultcamera.cfil.7");
        assert_eq!(hash.lower, 0x65B4_86A1);
        assert_eq!(hash.upper, 0x958E_DD0C);
        assert_eq!(hash.as_u64(), 0x958E_DD0C_65B4_86A1);
        assert_eq!(PathHash::from_u64(hash.as_u64()), hash);
    }

    #[test]
    fn hash_ignores_case_and_separator_style() {
        let a = PathHash::of("natives/STM/Camera/CollisionFilter/DefaultCamera.cfil.7");
        let b = PathHash::of(r"natives\stm\camera\collisionfilter\defaultcamera.cfil.7");
        assert_eq!(a, b);
        assert_eq!(
            a,
            PathHash::of("natives/stm/camera/collisionfilter/defaultcamera.cfil.7")
        );
    }
}
