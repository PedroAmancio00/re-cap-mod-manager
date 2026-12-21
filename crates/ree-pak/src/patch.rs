//! Naming and numbering of patch PAKs.
//!
//! RE Engine loads `<base>.patch_001.pak`, `<base>.patch_002.pak`, ... after
//! `<base>` and stops at the first missing number. Official updates also add
//! patch PAKs. See `docs/pak-format.md`.

use std::path::Path;

/// Base archive most RE Engine games patch.
pub const DEFAULT_BASE_PAK: &str = "re_chunk_000.pak";

/// File name of patch number `number` for `base`, e.g. `re_chunk_000.pak.patch_004.pak`.
pub fn patch_file_name(base: &str, number: u32) -> String {
    format!("{base}.patch_{number:03}.pak")
}

/// Parses the patch number out of a file name for `base`.
pub fn parse_patch_number(base: &str, file_name: &str) -> Option<u32> {
    let digits = file_name
        .strip_prefix(base)?
        .strip_prefix(".patch_")?
        .strip_suffix(".pak")?;
    if digits.len() < 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Patch PAKs present in a game directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PatchScan {
    /// Highest number in the unbroken run starting at 1; 0 if there is none.
    pub contiguous_max: u32,
    /// Numbers present after a gap. The game does not load them.
    pub unreachable: Vec<u32>,
}

impl PatchScan {
    /// Builds a scan from the patch numbers present.
    pub fn from_numbers(numbers: impl IntoIterator<Item = u32>) -> Self {
        let mut numbers: Vec<u32> = numbers.into_iter().filter(|&n| n > 0).collect();
        numbers.sort_unstable();
        numbers.dedup();

        let mut contiguous_max = 0;
        for &n in &numbers {
            if n == contiguous_max + 1 {
                contiguous_max = n;
            } else {
                break;
            }
        }
        let unreachable = numbers
            .into_iter()
            .filter(|&n| n > contiguous_max)
            .collect();
        Self {
            contiguous_max,
            unreachable,
        }
    }

    /// Lists `dir` and collects the patch numbers of `base`, skipping file
    /// names in `ignore` (for example a PAK this tool deployed earlier).
    pub fn scan_dir(dir: &Path, base: &str, ignore: &[&str]) -> std::io::Result<Self> {
        let mut numbers = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if ignore.contains(&name) || !entry.file_type()?.is_file() {
                continue;
            }
            if let Some(n) = parse_patch_number(base, name) {
                numbers.push(n);
            }
        }
        Ok(Self::from_numbers(numbers))
    }

    /// The number a new patch PAK should use so the game loads it last.
    pub fn next_number(&self) -> u32 {
        self.contiguous_max + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses_names() {
        assert_eq!(
            patch_file_name(DEFAULT_BASE_PAK, 4),
            "re_chunk_000.pak.patch_004.pak"
        );
        assert_eq!(
            patch_file_name(DEFAULT_BASE_PAK, 1234),
            "re_chunk_000.pak.patch_1234.pak"
        );
        assert_eq!(
            parse_patch_number(DEFAULT_BASE_PAK, "re_chunk_000.pak.patch_012.pak"),
            Some(12)
        );
        for bad in [
            "re_chunk_000.pak",
            "re_chunk_000.pak.patch_12.pak",
            "re_chunk_000.pak.patch_0x1.pak",
            "re_chunk_000.pak.patch_001.pak.bak",
            "re_chunk_000.pak.sub_000.pak",
        ] {
            assert_eq!(parse_patch_number(DEFAULT_BASE_PAK, bad), None, "{bad}");
        }
    }

    #[test]
    fn next_number_follows_unbroken_run() {
        assert_eq!(PatchScan::from_numbers([]).next_number(), 1);
        assert_eq!(PatchScan::from_numbers([1, 2, 3]).next_number(), 4);
        assert_eq!(PatchScan::from_numbers([3, 1, 2, 2]).next_number(), 4);

        let scan = PatchScan::from_numbers([1, 2, 4, 7]);
        assert_eq!(scan.next_number(), 3);
        assert_eq!(scan.unreachable, vec![4, 7]);

        let scan = PatchScan::from_numbers([2, 3]);
        assert_eq!(scan.contiguous_max, 0);
        assert_eq!(scan.unreachable, vec![2, 3]);
    }

    #[test]
    fn scans_directory_and_honours_ignore_list() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "re_chunk_000.pak",
            "re_chunk_000.pak.patch_001.pak",
            "re_chunk_000.pak.patch_002.pak",
            "re_chunk_000.pak.patch_003.pak",
            "notes.txt",
        ] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }
        std::fs::create_dir(dir.path().join("re_chunk_000.pak.patch_004.pak")).unwrap();

        let scan = PatchScan::scan_dir(dir.path(), DEFAULT_BASE_PAK, &[]).unwrap();
        assert_eq!(scan.next_number(), 4);

        let scan = PatchScan::scan_dir(
            dir.path(),
            DEFAULT_BASE_PAK,
            &["re_chunk_000.pak.patch_003.pak"],
        )
        .unwrap();
        assert_eq!(scan.next_number(), 3);
    }
}
