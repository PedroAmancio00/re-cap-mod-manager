//! Parser for Fluffy Mod Manager style `modinfo.ini` files.
//!
//! The format is plain `key=value` lines; keys are case-insensitive, and
//! `;`/`#` comments and `[section]` headers are ignored.

use std::collections::HashMap;

/// Metadata read from `modinfo.ini`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModInfo {
    pub name: Option<String>,
    pub author: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    /// Screenshot path relative to the folder holding `modinfo.ini`.
    pub screenshot: Option<String>,
}

impl ModInfo {
    /// Parses raw file bytes; tolerates a UTF-8 BOM and invalid UTF-8.
    pub fn parse(bytes: &[u8]) -> Self {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let text = String::from_utf8_lossy(bytes);

        let mut fields: HashMap<String, String> = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with([';', '#', '[']) {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            if !value.is_empty() {
                fields.insert(key.trim().to_ascii_lowercase(), value.to_owned());
            }
        }

        let mut take = |key: &str| fields.remove(key);
        Self {
            name: take("name"),
            author: take("author"),
            version: take("version"),
            // Fluffy stores line breaks as literal `\n`.
            description: take("description").map(|d| d.replace("\\n", "\n")),
            screenshot: take("screenshot"),
        }
    }

    /// Fills fields missing here from `parent` (used for mod variants).
    pub fn inherit(mut self, parent: &ModInfo) -> Self {
        self.author = self.author.or_else(|| parent.author.clone());
        self.version = self.version.or_else(|| parent.version.clone());
        self.description = self.description.or_else(|| parent.description.clone());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fluffy_modinfo() {
        let info = ModInfo::parse(
            b"\xEF\xBB\xBFname=Classic Ryu\r\nAuthor = Someone\r\nversion=1.2\r\n\
              description=Line one\\nLine two\r\nscreenshot=preview.png\r\n; comment\r\n\
              NameAsBundle=Ryu outfits\r\n",
        );
        assert_eq!(
            info,
            ModInfo {
                name: Some("Classic Ryu".into()),
                author: Some("Someone".into()),
                version: Some("1.2".into()),
                description: Some("Line one\nLine two".into()),
                screenshot: Some("preview.png".into()),
            }
        );
    }

    #[test]
    fn tolerates_garbage_and_empty_values() {
        let info = ModInfo::parse(b"[section]\nno equals sign\nname=\n\xFF\xFE=x\n");
        assert_eq!(info, ModInfo::default());
    }

    #[test]
    fn inherits_missing_fields() {
        let parent = ModInfo::parse(b"name=Pack\nauthor=A\nversion=2");
        let child = ModInfo::parse(b"name=Variant\nversion=3").inherit(&parent);
        assert_eq!(child.name.as_deref(), Some("Variant"));
        assert_eq!(child.author.as_deref(), Some("A"));
        assert_eq!(child.version.as_deref(), Some("3"));
    }
}
