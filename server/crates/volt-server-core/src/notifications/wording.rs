//! What notifications say.

use serde::{Deserialize, Serialize};
use volt_model::server_events::AddedTitle;

const LISTED_MOVIES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct TitleLine {
    pub id: String,
    pub title: String,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
}

impl From<&AddedTitle> for TitleLine {
    fn from(title: &AddedTitle) -> Self {
        Self {
            id: title.item_id.clone(),
            title: title.title.clone(),
            year: title.year,
            season: title.season_number,
            episode: title.episode_number,
        }
    }
}

pub(super) fn episodes(series: &str, episodes: &[TitleLine]) -> (String, String) {
    if let [episode] = episodes {
        let place = match (episode.season, episode.episode) {
            (Some(0), Some(number)) => format!("Special {number}"),
            (Some(season), Some(number)) => format!("Season {season}, episode {number}"),
            _ => String::new(),
        };
        let unnamed = episode.title.trim().is_empty()
            || episode
                .episode
                .is_some_and(|number| episode.title.trim() == format!("Episode {number}"));
        let body = match (place.is_empty(), unnamed) {
            (_, true) => place,
            (true, false) => episode.title.clone(),
            (false, false) => format!("{place}: {}", episode.title),
        };
        return (format!("New episode of {series}"), body);
    }
    let mut seasons: Vec<i32> = episodes
        .iter()
        .filter_map(|episode| episode.season)
        .collect();
    seasons.sort_unstable();
    seasons.dedup();
    let body = match seasons[..] {
        [season] => {
            let mut numbers: Vec<i32> = episodes
                .iter()
                .filter_map(|episode| episode.episode)
                .collect();
            numbers.sort_unstable();
            numbers.dedup();
            let name = if season == 0 {
                "Specials".to_string()
            } else {
                format!("Season {season}")
            };
            if numbers.len() < 2 {
                name
            } else if season == 0 {
                format!("{name} {}", number_list(&numbers))
            } else {
                format!("{name}, episodes {}", number_list(&numbers))
            }
        }
        [] => String::new(),
        _ => format!("Seasons {}", number_list(&seasons)),
    };
    (format!("{} new episodes of {series}", episodes.len()), body)
}

pub(super) fn movies(movies: &[TitleLine]) -> (String, String) {
    let name = |movie: &TitleLine| named(&movie.title, movie.year);
    if let [movie] = movies {
        return (
            format!("New movie: {}", movie.title),
            format!("{} is ready to watch.", name(movie)),
        );
    }
    let mut names: Vec<String> = movies.iter().take(LISTED_MOVIES).map(name).collect();
    if movies.len() > LISTED_MOVIES {
        names.push(format!("{} more", movies.len() - LISTED_MOVIES));
    }
    (format!("{} new movies", movies.len()), joined(&names))
}

/// "Dune (2021)".
pub(super) fn named(title: &str, year: Option<i32>) -> String {
    match year {
        Some(year) => format!("{title} ({year})"),
        None => title.to_string(),
    }
}

/// "4 to 6" for a run of three or more, otherwise "1, 3 and 7".
fn number_list(numbers: &[i32]) -> String {
    let (first, last) = (numbers[0], numbers[numbers.len() - 1]);
    if numbers.len() > 2 && usize::try_from(last - first).is_ok_and(|gap| gap + 1 == numbers.len())
    {
        return format!("{first} to {last}");
    }
    // A long list with gaps says no more than its ends.
    if numbers.len() > 6 {
        return format!("between {first} and {last}");
    }
    joined(&numbers.iter().map(i32::to_string).collect::<Vec<_>>())
}

fn joined(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [only] => only.clone(),
        [start @ .., last] => format!("{} and {last}", start.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(season: i32, episode: i32, title: &str) -> TitleLine {
        TitleLine {
            id: format!("{season}-{episode}"),
            title: title.into(),
            year: None,
            season: Some(season),
            episode: Some(episode),
        }
    }

    fn body(places: &[(i32, i32)]) -> String {
        let lines: Vec<_> = places.iter().map(|(s, e)| line(*s, *e, "x")).collect();
        episodes("Show", &lines).1
    }

    #[test]
    fn episodes_say_where_they_belong() {
        assert_eq!(
            episodes("Dark", &[line(2, 5, "The Trip")]),
            (
                "New episode of Dark".into(),
                "Season 2, episode 5: The Trip".into()
            )
        );
        assert_eq!(
            episodes("Dark", &[line(2, 5, "Episode 5")]).1,
            "Season 2, episode 5"
        );
        assert_eq!(
            episodes("Dark", &[line(0, 1, "Pilot")]).1,
            "Special 1: Pilot"
        );
        assert_eq!(body(&[(2, 6), (2, 4), (2, 5)]), "Season 2, episodes 4 to 6");
        assert_eq!(body(&[(2, 1), (2, 2)]), "Season 2, episodes 1 and 2");
        assert_eq!(
            body(&[(1, 1), (1, 3), (1, 7)]),
            "Season 1, episodes 1, 3 and 7"
        );
        assert_eq!(body(&[(1, 1), (2, 1), (3, 1)]), "Seasons 1 to 3");
        assert_eq!(body(&[(0, 1), (0, 2)]), "Specials 1 and 2");
    }

    #[test]
    fn movies_are_named_until_there_are_too_many() {
        let movie = |title: &str| TitleLine {
            id: title.into(),
            title: title.into(),
            year: Some(1999),
            season: None,
            episode: None,
        };
        assert_eq!(movies(&[movie("A")]).1, "A (1999) is ready to watch.");
        assert_eq!(
            movies(&[movie("A"), movie("B")]),
            ("2 new movies".into(), "A (1999) and B (1999)".into())
        );
        let many: Vec<_> = ["A", "B", "C", "D", "E"].into_iter().map(movie).collect();
        assert_eq!(movies(&many).1, "A (1999), B (1999), C (1999) and 2 more");
    }
}
