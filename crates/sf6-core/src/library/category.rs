//! Best-effort categorization of mods.
//!
//! PAK contents are hashed, so the only reliable signals are names (mod name,
//! folder name, archive name) and loose-file paths. The result is a guess the
//! user can change later.

use crate::model::Category;

/// Playable characters and the lowercase aliases that identify them.
const ROSTER: &[(&str, &[&str])] = &[
    ("Ryu", &["ryu"]),
    ("Ken", &["ken"]),
    ("Chun-Li", &["chun-li", "chun li", "chunli"]),
    ("Guile", &["guile"]),
    ("Luke", &["luke"]),
    ("Jamie", &["jamie"]),
    ("Kimberly", &["kimberly"]),
    ("Juri", &["juri"]),
    ("Dee Jay", &["dee jay", "deejay", "dee-jay"]),
    ("Cammy", &["cammy"]),
    ("Manon", &["manon"]),
    ("Marisa", &["marisa"]),
    ("JP", &["jp"]),
    ("Zangief", &["zangief", "gief"]),
    ("Lily", &["lily"]),
    ("Dhalsim", &["dhalsim"]),
    ("E. Honda", &["e. honda", "e.honda", "ehonda", "honda"]),
    ("Blanka", &["blanka"]),
    ("Rashid", &["rashid"]),
    ("A.K.I.", &["a.k.i.", "a.k.i", "aki"]),
    ("Ed", &["ed"]),
    ("Akuma", &["akuma", "gouki"]),
    ("M. Bison", &["m. bison", "m.bison", "bison", "vega"]),
    ("Terry", &["terry"]),
    ("Mai", &["mai"]),
    ("Elena", &["elena"]),
    ("Sagat", &["sagat"]),
    ("C. Viper", &["c. viper", "c.viper", "cviper", "viper"]),
    ("Alex", &["alex"]),
    ("Ingrid", &["ingrid"]),
];

/// Guesses a category from human-readable names, then loose-file paths.
pub fn guess_category<'a>(
    names: impl IntoIterator<Item = &'a str>,
    paths: impl IntoIterator<Item = &'a str>,
) -> Category {
    for name in names {
        if let Some(character) = find_character(name) {
            return Category::Character(character.to_owned());
        }
    }
    for path in paths {
        if let Some(category) = category_from_path(path) {
            return category;
        }
    }
    Category::Other
}

/// Finds a roster alias appearing as a whole word in `text`.
fn find_character(text: &str) -> Option<&'static str> {
    let text = normalize(text);
    ROSTER
        .iter()
        .find(|(_, aliases)| {
            aliases
                .iter()
                .any(|alias| contains_word(&text, &normalize(alias)))
        })
        .map(|(name, _)| *name)
}

/// Lower-cases and treats `_` and `-` as spaces, so `chun_li` matches `chun-li`.
fn normalize(text: &str) -> String {
    text.to_lowercase().replace(['_', '-'], " ")
}

fn contains_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric();
    text.match_indices(word).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + word.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

fn category_from_path(path: &str) -> Option<Category> {
    let lower = path.to_ascii_lowercase();
    let has = |segment: &str| lower.split('/').any(|s| s == segment);
    if has("gui") || has("ui") {
        Some(Category::Ui)
    } else if has("sound") || has("audio") {
        Some(Category::Audio)
    } else if has("stage") || has("environment") {
        Some(Category::Stage)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(name: &str) -> Category {
        guess_category([name], [])
    }

    #[test]
    fn matches_whole_words_only() {
        assert_eq!(
            character("Classic Ryu Outfit"),
            Category::Character("Ryu".into())
        );
        assert_eq!(
            character("chun_li-alt"),
            Category::Character("Chun-Li".into())
        );
        assert_eq!(
            character("Chun-Li alt"),
            Category::Character("Chun-Li".into())
        );
        assert_eq!(character("Edited menus"), Category::Other);
        assert_eq!(character("Kenshiro"), Category::Other);
        assert_eq!(character("[Ed] Boxer"), Category::Character("Ed".into()));
        assert_eq!(
            character("AKI Costume 2"),
            Category::Character("A.K.I.".into())
        );
    }

    #[test]
    fn falls_back_to_paths() {
        assert_eq!(
            guess_category(["Cool mod"], ["natives/stm/gui/title/logo.tex.1"]),
            Category::Ui
        );
        assert_eq!(
            guess_category(["Cool mod"], ["natives/stm/sound/bgm.bnk.2"]),
            Category::Audio
        );
        assert_eq!(
            guess_category(["Cool mod"], ["natives/stm/x"]),
            Category::Other
        );
    }
}
