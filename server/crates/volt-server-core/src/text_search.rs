//! How typed searches are compared with names: capitals, accents and apostrophes don't matter.

use unicode_normalization::UnicodeNormalization;

/// `value` in small letters without accents, so that "amelie" finds "Amélie" and "oceans"
/// finds "Ocean’s". Both the search and the name have to be folded.
pub fn fold(value: &str) -> String {
    if value.is_ascii() {
        let mut folded = value.to_ascii_lowercase();
        folded.retain(|letter| !is_apostrophe(letter));
        return folded;
    }
    let mut folded = String::with_capacity(value.len());
    // Only Latin, Greek and Cyrillic accents are dropped. Marks of other scripts change
    // the word (for example Japanese voicing marks), so they stay.
    let letters = value
        .chars()
        .filter(|character| !is_apostrophe(*character))
        .nfkd()
        .filter(|character| !('\u{0300}'..='\u{036f}').contains(character))
        .nfc()
        .flat_map(char::to_lowercase);
    for letter in letters {
        match letter {
            // Letters that Unicode does not see as a plain letter with an accent.
            'ø' => folded.push('o'),
            'ł' => folded.push('l'),
            'đ' | 'ð' => folded.push('d'),
            'ħ' => folded.push('h'),
            'ı' => folded.push('i'),
            'æ' => folded.push_str("ae"),
            'œ' => folded.push_str("oe"),
            'ß' => folded.push_str("ss"),
            'þ' => folded.push_str("th"),
            // Greek writes this letter differently at the end of a word.
            'ς' => folded.push('σ'),
            letter => folded.push(letter),
        }
    }
    folded
}

/// Everything that people type, or that metadata uses, for the mark in "Ocean’s".
fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '’' | '‘' | '`' | '´' | 'ʼ' | 'ʻ' | '′' | '＇')
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn accents_capitals_and_apostrophes_do_not_matter() {
        for (name, typed) in [
            ("Amélie", "amelie"),
            ("AMÉLIE", "amélie"),
            ("Ame\u{301}lie", "Amélie"),
            ("Ocean’s Eleven", "oceans eleven"),
            ("Ocean's Eleven", "ocean’s eleven"),
            ("Çoğunluk", "cogunluk"),
            ("Kød & Æbler", "kod & aebler"),
            ("Zimna wojna: Łódź", "zimna wojna: lodz"),
            ("Straße", "STRASSE"),
            ("İstanbul", "istanbul"),
            ("ISTANBUL", "ıstanbul"),
            ("Ocean`s", "oceans"),
            ("Ocean´s", "oceans"),
            ("Moʻolelo", "moolelo"),
            ("ΟΔΥΣΣΕΥΣ", "Οδυσσεύς"),
            ("Ёлки", "елки"),
            ("Phở", "pho"),
            ("Pokémon 4Ever: ½", "POKEMON 4EVER: ½"),
        ] {
            assert_eq!(fold(name), fold(typed), "{name}");
        }
    }

    #[test]
    fn marks_that_make_another_letter_stay() {
        assert_ne!(fold("ガ"), fold("カ"));
        // Korean syllables stay whole, and names compare equal however they are stored.
        assert_eq!(fold("기생충"), "기생충");
        assert_eq!(fold("カ\u{3099}"), fold("ガ"));
        assert_eq!(fold("千と千尋の神隠し"), "千と千尋の神隠し");
    }
}
