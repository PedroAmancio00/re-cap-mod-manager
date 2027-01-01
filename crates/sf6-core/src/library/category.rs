//! Best-effort categorization of mods.
//!
//! PAK contents are hashed, so the only reliable signals are names (mod name,
//! folder name, archive name) and loose-file paths. The result is a guess the
//! user can change later.

use crate::games::GameDefinition;
use crate::model::Category;

/// Guesses a category from human-readable names, then loose-file paths.
///
/// In names a weapon word beats a character ("Krauser's knife"); in paths a
/// character's own folder beats the general ones, as costume mods often touch
/// UI files too.
pub fn guess_category<'a>(
    game: &GameDefinition,
    names: impl IntoIterator<Item = &'a str>,
    paths: impl IntoIterator<Item = &'a str>,
) -> Category {
    for name in names {
        if has_weapon_word(game, name) {
            return Category::Weapon;
        }
        if let Some(character) = find_character(game, name) {
            return Category::Character(character.to_owned());
        }
    }
    let mut general = None;
    for path in paths {
        if let Some(character) = character_from_path(game, path) {
            return Category::Character(character.to_owned());
        }
        if general.is_none() {
            general = category_from_path(path);
        }
    }
    general.unwrap_or(Category::Other)
}

fn has_weapon_word(game: &GameDefinition, text: &str) -> bool {
    let text = normalize(text);
    game.weapon_words
        .iter()
        .any(|word| contains_word(&text, word))
}

fn character_from_path(game: &GameDefinition, path: &str) -> Option<&'static str> {
    path.split('/').find_map(|segment| {
        game.character_folders
            .iter()
            .find(|(folder, _)| segment.eq_ignore_ascii_case(folder))
            .map(|(_, name)| *name)
    })
}

/// Finds a character alias appearing as a whole word in `text`.
fn find_character(game: &GameDefinition, text: &str) -> Option<&'static str> {
    let text = normalize(text);
    game.characters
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
    } else if has("wp") {
        Some(Category::Weapon)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{RE4, SF6};

    fn character(name: &str) -> Category {
        guess_category(&SF6, [name], [])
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
            guess_category(&SF6, ["Cool mod"], ["natives/stm/gui/title/logo.tex.1"]),
            Category::Ui
        );
        assert_eq!(
            guess_category(&SF6, ["Cool mod"], ["natives/stm/sound/bgm.bnk.2"]),
            Category::Audio
        );
        assert_eq!(
            guess_category(&SF6, ["Cool mod"], ["natives/stm/x"]),
            Category::Other
        );
    }

    #[test]
    fn re4_names_and_paths() {
        let by_name = |name| guess_category(&RE4, [name], []);
        assert_eq!(by_name("Ada Red Dress"), Category::Character("Ada".into()));
        assert_eq!(by_name("Krauser's Knife"), Category::Weapon);
        assert_eq!(by_name("Adaptive HUD"), Category::Other);
        // Street Fighter characters mean nothing here, and vice versa.
        assert_eq!(by_name("Ryu gi"), Category::Other);
        assert_eq!(character("Leon outfit"), Category::Other);

        let by_path =
            |paths: &[&'static str]| guess_category(&RE4, ["Cool mod"], paths.iter().copied());
        assert_eq!(
            by_path(&[
                "natives/STM/_Chainsaw/UI/icon.tex.143221013",
                "natives/STM/_Chainsaw/Character/ch/cha1/cha100/body.mesh.221108797",
            ]),
            Category::Character("Ashley".into())
        );
        assert_eq!(
            by_path(&["natives/STM/_Chainsaw/Character/wp/wp40/wp4000.mesh.221108797"]),
            Category::Weapon
        );
        assert_eq!(
            by_path(&["natives/STM/_Chainsaw/Environment/st/st40/a.tex.143221013"]),
            Category::Stage
        );
    }
}
