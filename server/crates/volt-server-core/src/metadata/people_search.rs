//! Finds cast and crew by name.
//!
//! Names are matched in memory rather than in SQL, because SQLite only folds ASCII letters
//! and "penelope" has to find "Penélope".

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;
use parking_lot::Mutex;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use super::title_store::{PersonName, TitleStore};

/// Shorter searches match half the cast list, which helps nobody.
const MIN_SEARCH_CHARS: usize = 2;
/// People whose titles are looked up at once.
const BATCH: usize = 100;

/// A person found by name, with how many titles of theirs the viewer can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonMatch {
    pub id: String,
    pub name: String,
    pub has_photo: bool,
    pub title_count: u32,
}

#[derive(Debug)]
struct IndexedPerson {
    person: PersonName,
    words: Vec<String>,
}

type NameIndex = Arc<Vec<IndexedPerson>>;

/// The names of everyone in the library, read again only after they change.
#[derive(Debug, Clone, Default)]
pub(super) struct PeopleSearch {
    index: Arc<Mutex<Option<(String, NameIndex)>>>,
}

impl PeopleSearch {
    /// People whose name has a word starting with each word of `query`, best match first.
    /// Someone with no title in `visible_titles` is left out.
    pub(super) fn find(
        &self,
        store: &TitleStore,
        query: &str,
        visible_titles: &HashSet<String>,
        limit: usize,
    ) -> Result<Vec<PersonMatch>> {
        let terms = words(query);
        if limit == 0 || terms.iter().map(|term| term.chars().count()).sum::<usize>() < MIN_SEARCH_CHARS {
            return Ok(Vec::new());
        }
        let index = self.names(store)?;
        let mut found = index
            .iter()
            .filter_map(|entry| rank(&entry.words, &terms).map(|rank| (rank, &entry.person)))
            .collect::<Vec<_>>();
        found.sort_by(|(left_rank, left), (right_rank, right)| {
            left_rank
                .cmp(right_rank)
                .then(right.credits.cmp(&left.credits))
                .then_with(|| left.name.cmp(&right.name))
                .then_with(|| left.id.cmp(&right.id))
        });

        let mut matches = Vec::new();
        for batch in found.chunks(BATCH) {
            let ids = batch.iter().map(|(_, person)| person.id.as_str()).collect::<Vec<_>>();
            let mut titles = HashMap::<String, HashSet<String>>::new();
            for (person, title) in store.titles_of_people(&ids)? {
                if visible_titles.contains(&title) {
                    titles.entry(person).or_default().insert(title);
                }
            }
            for (_, person) in batch {
                let Some(titles) = titles.get(&person.id) else {
                    continue;
                };
                matches.push(PersonMatch {
                    id: person.id.clone(),
                    name: person.name.clone(),
                    has_photo: person.has_photo,
                    title_count: titles.len() as u32,
                });
                if matches.len() == limit {
                    return Ok(matches);
                }
            }
        }
        Ok(matches)
    }

    fn names(&self, store: &TitleStore) -> Result<NameIndex> {
        let version = store.people_version()?;
        if let Some((known, index)) = &*self.index.lock()
            && *known == version
        {
            return Ok(index.clone());
        }
        let index = Arc::new(
            store
                .people_names()?
                .into_iter()
                .map(|person| IndexedPerson {
                    words: words(&person.name),
                    person,
                })
                .collect::<Vec<_>>(),
        );
        *self.index.lock() = Some((version, index.clone()));
        Ok(index)
    }
}

/// Lower-case words without accents. Dots and apostrophes join, so "J.J." is "jj".
fn words(value: &str) -> Vec<String> {
    let letters = value
        .nfkd()
        .filter(|character| !is_combining_mark(*character) && *character != '.')
        .collect::<String>();
    crate::text_search::fold(&letters)
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// How well a name fits, lowest first: the whole name, its beginning, then any words of it.
fn rank(name: &[String], terms: &[String]) -> Option<u8> {
    if name == terms {
        return Some(0);
    }
    let in_order = name.len() >= terms.len()
        && name.iter().zip(terms).all(|(word, term)| word.starts_with(term));
    if in_order {
        return Some(1);
    }
    terms
        .iter()
        .all(|term| name.iter().any(|word| word.starts_with(term)))
        .then_some(2)
}

#[cfg(test)]
mod tests {
    use super::{rank, words};

    fn matches(name: &str, query: &str) -> Option<u8> {
        rank(&words(name), &words(query))
    }

    #[test]
    fn names_match_by_word_without_accents_or_punctuation() {
        assert_eq!(matches("Penélope Cruz", "penelope cruz"), Some(0));
        assert_eq!(matches("Penélope Cruz", "PENÉ"), Some(1));
        assert_eq!(matches("Penélope Cruz", "cruz"), Some(2));
        assert_eq!(matches("Penélope Cruz", "cruz pen"), Some(2));
        assert_eq!(matches("J.J. Abrams", "jj ab"), Some(1));
        assert_eq!(matches("Peter O’Toole", "o'toole"), Some(2));
        assert_eq!(matches("Emma Thompson", "son"), None);
        assert_eq!(matches("Emma Thompson", "emma stone"), None);
    }
}
