//! Deciding whether a search result really is the title a file name describes.
//!
//! A wrong poster is worse than no poster, so a result is only accepted when its
//! name and year agree with the file. Everything else is left for an admin to
//! match by hand.

use unicode_normalization::UnicodeNormalization;

/// How many times more votes the best-known title needs before it wins over
/// another title with the same name.
const CLEAR_WINNER_FACTOR: u64 = 10;
const CLEAR_WINNER_MIN_VOTES: u64 = 50;

/// One search result, reduced to what matching needs.
#[derive(Debug, Clone, Default)]
pub struct MatchCandidate {
    pub id: i64,
    /// The localized name first, then the original name and known aliases.
    pub names: Vec<String>,
    pub year: Option<u16>,
    /// Number of public votes, when the source reports one.
    pub votes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchSelection {
    Selected(i64),
    NoMatch,
    Ambiguous,
}

/// Lower-case words without accents or punctuation, in any script.
pub fn match_words(value: &str) -> Vec<String> {
    let folded: String = value
        .nfkd()
        // Drop Latin, Greek and Cyrillic accents. Marks of other scripts change
        // the word (for example Japanese voicing marks), so they stay.
        .filter(|character| !('\u{0300}'..='\u{036f}').contains(character))
        .nfc()
        .flat_map(char::to_lowercase)
        .filter(|character| !matches!(character, '\'' | '’' | '‘' | '`' | 'ʼ'))
        .collect();
    folded
        .replace('&', " and ")
        .split(|character: char| !character.is_alphanumeric() && !is_word_mark(character))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Vowel signs and similar marks are part of the word in Indic, Thai and other scripts.
fn is_word_mark(character: char) -> bool {
    !character.is_ascii() && unicode_normalization::char::is_combining_mark(character)
}

/// Comparison key: "Spider-Man" and "Spider Man" are the same title. Empty when
/// the name has no letters or digits, and an empty key never matches anything.
pub fn match_key(value: &str) -> String {
    match_words(value).concat()
}

pub fn same_title(left: &str, right: &str) -> bool {
    let key = match_key(left);
    !key.is_empty() && key == match_key(right)
}

/// True when one title's words appear, in order, inside the other's, such as
/// "Star Wars" and "Star Wars: Episode IV - A New Hope".
pub fn title_contains(left: &str, right: &str) -> bool {
    let (left, right) = (match_words(left), match_words(right));
    let (short, long) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    !short.is_empty() && long.windows(short.len()).any(|window| window == short)
}

fn years_agree(left: Option<u16>, right: Option<u16>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.abs_diff(right) <= 1,
        _ => true,
    }
}

/// Picks the search result for a title, or reports why none is safe to use.
pub fn pick_match(
    title: &str,
    year: Option<u16>,
    candidates: &[MatchCandidate],
    total_results: usize,
) -> MatchSelection {
    let exact: Vec<&MatchCandidate> = candidates
        .iter()
        .filter(|candidate| candidate.names.iter().any(|name| same_title(name, title)))
        .collect();

    if year.is_some() {
        let same_year = exact.iter().copied().filter(|item| item.year == year);
        if let Some(selection) = pick_one(same_year.collect()) {
            return selection;
        }
        let near_year = exact
            .iter()
            .copied()
            .filter(|item| item.year.is_some() && years_agree(item.year, year));
        if let Some(selection) = pick_one(near_year.collect()) {
            return selection;
        }
        // The same name from another year is a remake or an unrelated title.
        let unknown_year = exact.iter().copied().filter(|item| item.year.is_none());
        if let Some(selection) = pick_one(unknown_year.collect()) {
            return selection;
        }
        // Subtitles are often left out of file names. With the year to confirm it,
        // a single longer or shorter name is still the same title.
        let mut related = candidates.iter().filter(|item| {
            item.year.is_some()
                && years_agree(item.year, year)
                && item.names.iter().any(|name| title_contains(name, title))
        });
        if let (Some(only), None) = (related.next(), related.next()) {
            return MatchSelection::Selected(only.id);
        }
        return MatchSelection::NoMatch;
    }

    if let Some(selection) = pick_one(exact) {
        return selection;
    }
    match candidates {
        [only]
            if total_results == 1 && only.names.iter().any(|name| title_contains(name, title)) =>
        {
            MatchSelection::Selected(only.id)
        }
        _ => MatchSelection::NoMatch,
    }
}

fn pick_one(mut matches: Vec<&MatchCandidate>) -> Option<MatchSelection> {
    match matches.len() {
        0 => return None,
        1 => return Some(MatchSelection::Selected(matches[0].id)),
        _ => {}
    }
    matches.sort_by_key(|item| std::cmp::Reverse(item.votes.unwrap_or_default()));
    let best = matches[0].votes.unwrap_or_default();
    let next = matches[1].votes.unwrap_or_default();
    Some(
        if best >= CLEAR_WINNER_MIN_VOTES && best >= next.saturating_mul(CLEAR_WINNER_FACTOR) {
            MatchSelection::Selected(matches[0].id)
        } else {
            MatchSelection::Ambiguous
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i64, name: &str, year: u16, votes: u64) -> MatchCandidate {
        MatchCandidate {
            id,
            names: vec![name.into()],
            year: Some(year),
            votes: Some(votes),
        }
    }

    #[test]
    fn keys_ignore_case_accents_and_punctuation_in_every_script() {
        assert!(same_title("The.Show_Name", "The Show: Name"));
        assert!(same_title("Amélie", "AMELIE"));
        assert!(same_title("Spider-Man", "Spiderman"));
        assert!(same_title("Fast & Furious", "Fast and Furious"));
        assert!(same_title("Ocean’s Eleven", "Oceans Eleven"));
        assert!(same_title("千と千尋の神隠し", "千と千尋の神隠し"));
        assert!(!same_title("千と千尋の神隠し", "もののけ姫"));
        assert!(!same_title("Солярис", "Сталкер"));
        assert!(!same_title("カガミ", "ガガミ"));
        assert!(!same_title("!!!", "???"));
    }

    #[test]
    fn the_year_decides_between_remakes() {
        let results = [
            item(1, "The Thing", 1982, 7000),
            item(2, "The Thing", 2011, 3000),
        ];
        let pick = |year| pick_match("The Thing", year, &results, 2);
        assert_eq!(pick(Some(1982)), MatchSelection::Selected(1));
        assert_eq!(pick(Some(2012)), MatchSelection::Selected(2));
        assert_eq!(pick(Some(1951)), MatchSelection::NoMatch);
        assert_eq!(pick(None), MatchSelection::Ambiguous);
    }

    #[test]
    fn a_far_better_known_title_wins_when_there_is_no_year() {
        let results = [item(1, "Heat", 1986, 60), item(2, "Heat", 1995, 7000)];
        assert_eq!(
            pick_match("Heat", None, &results, 2),
            MatchSelection::Selected(2)
        );
    }

    #[test]
    fn a_single_unrelated_result_is_not_accepted() {
        let results = [item(9, "Cooking With Friends", 2004, 3)];
        assert_eq!(
            pick_match("Holiday Clips", None, &results, 1),
            MatchSelection::NoMatch
        );
        assert_eq!(
            pick_match("Cooking With Friends", Some(1990), &results, 1),
            MatchSelection::NoMatch
        );
    }

    #[test]
    fn a_missing_subtitle_still_matches_when_the_year_agrees() {
        let results = [
            item(11, "Star Wars: Episode IV - A New Hope", 1977, 20000),
            item(12, "Star Wars: The Clone Wars", 2008, 2000),
        ];
        assert_eq!(
            pick_match("Star Wars", Some(1977), &results, 2),
            MatchSelection::Selected(11)
        );
        assert_eq!(
            pick_match("Star Wars", None, &results, 2),
            MatchSelection::NoMatch
        );
    }
}
