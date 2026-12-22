//! Reading titles, years, seasons and episodes from file and folder names.
//!
//! Handles tidy libraries ("Show (2015)/Season 01/Show - S01E02 - Pilot.mkv"),
//! release names ("The.Matrix.1999.1080p.BluRay.x264-GRP.mkv") and the id tags
//! that Plex and Jellyfin libraries use ("{tmdb-603}", "[tvdbid-121361]").

use anyhow::{Context, Result, bail};
use chrono::{Datelike, NaiveDate};

use super::matching::{match_key, same_title, title_contains};
use super::model::{EpisodeSeed, MetadataSeed, MovieSeed, TitleRef};

/// Folder names that group shows and never name one.
const GROUPING_FOLDERS: &[&str] = &[
    "tv",
    "tvshows",
    "tvseries",
    "television",
    "shows",
    "series",
    "anime",
    "cartoons",
    "kids",
    "downloads",
    "completed",
    "torrents",
    "media",
    "video",
    "videos",
];
const EXTRA_FOLDERS: &[&str] = &[
    "extras",
    "featurettes",
    "behindthescenes",
    "deletedscenes",
    "interviews",
    "trailers",
];

/// Works out what a file is from its path inside the library.
pub fn parse_media_path(relative_path: &str) -> Result<MetadataSeed> {
    let path = relative_path.replace('\\', "/");
    let mut folders: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let file = folders
        .pop()
        .context("media source path has no file name")?;
    let stem = match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => file,
    };
    if let Some(episode) = parse_episode(&folders, stem) {
        return Ok(MetadataSeed::Episode(episode));
    }
    Ok(MetadataSeed::Movie(parse_movie(&folders, stem)?))
}

/// The database id written into a file or folder name, if any. A tag on an episode
/// file may name the episode, so only folders count for shows.
pub fn tagged_id(relative_path: &str, episode: bool) -> Option<TitleRef> {
    let path = relative_path.replace('\\', "/");
    path.split('/')
        .rev()
        .skip(usize::from(episode))
        .find_map(|part| bracket_groups(part).find_map(|(_, _, inner)| parse_id_tag(inner)))
}

const EDITIONS: &[(&[&str], &str)] = &[
    (&["director's cut", "directors cut"], "Director's Cut"),
    (&["theatrical"], "Theatrical"),
    (&["final cut"], "Final Cut"),
    (&["ultimate cut"], "Ultimate Cut"),
    (&["ultimate edition"], "Ultimate Edition"),
    (&["special edition"], "Special Edition"),
    (&["extended"], "Extended"),
    (&["unrated"], "Unrated"),
    (&["uncut"], "Uncut"),
    (&["imax"], "IMAX"),
    (&["criterion"], "Criterion"),
    (&["remastered"], "Remastered"),
];

/// The edition a movie file's name gives, such as "Director's Cut". Plex's
/// "{edition-…}" tag wins over the words release names use.
pub fn edition(relative_path: &str) -> Option<String> {
    let path = relative_path.replace('\\', "/");
    let file = path.rsplit('/').next()?;
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    if let Some(name) = bracket_groups(stem).find_map(|(_, _, inner)| edition_tag(inner)) {
        return Some(name.to_string());
    }
    let cleaned = clean_title(&without_leading_group(&without_id_tags(stem)));
    let (title, _) = split_movie_title_and_year(&cleaned);
    // A title such as "The Extended Family" is not an edition.
    let rest = format!(
        " {} ",
        cleaned
            .strip_prefix(&title)?
            .to_lowercase()
            .replace('\u{2019}', "'")
            .split(|character: char| !character.is_alphanumeric() && character != '\'')
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    );
    EDITIONS
        .iter()
        .find(|(names, _)| names.iter().any(|name| rest.contains(&format!(" {name} "))))
        .map(|(_, label)| label.to_string())
}

fn edition_tag(inner: &str) -> Option<&str> {
    let (label, name) = inner.split_once('-')?;
    (label.trim().eq_ignore_ascii_case("edition") && !name.trim().is_empty()).then(|| name.trim())
}

/// Replaces file name separators with spaces. A dot before a space, as in
/// "Mr. Nobody", is punctuation and stays.
pub fn clean_title(raw: &str) -> String {
    let mut spaced = String::with_capacity(raw.len());
    let mut characters = raw.chars().peekable();
    while let Some(character) = characters.next() {
        let separator = match character {
            '_' => true,
            '.' => characters.peek().is_none_or(|next| !next.is_whitespace()),
            _ => false,
        };
        spaced.push(if separator { ' ' } else { character });
    }
    spaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|character: char| matches!(character, '-' | ' '))
        .to_string()
}

/// Splits "The Movie (2024)" or "The Movie 2024 1080p WEB-DL" into title and year.
pub fn split_movie_title_and_year(cleaned: &str) -> (String, Option<u16>) {
    if let Some((title, year)) = split_parenthesized_year(cleaned) {
        return (title, Some(year));
    }
    let words = cleaned.split(' ').collect::<Vec<_>>();
    let end = release_tags_start(&words, 1);
    let latest_year = u16::try_from(chrono::Utc::now().year())
        .unwrap_or(2100)
        .saturating_add(2);
    let year_at = (1..end).rev().find(|index| {
        parse_year(bare(words[*index])).is_some_and(|year| year <= latest_year)
            && words[..end]
                .get(index + 1)
                .is_none_or(|next| is_edition_word(next))
    });
    if let Some(index) = year_at {
        let title = tidy_edges(&words[..index].join(" "));
        if !title.is_empty() {
            return (title, parse_year(bare(words[index])));
        }
    }
    let title = tidy_edges(&words[..end].join(" "));
    if title.is_empty() {
        (cleaned.to_string(), None)
    } else {
        (title, None)
    }
}

fn parse_movie(folders: &[&str], stem: &str) -> Result<MovieSeed> {
    let cleaned = clean_title(&without_leading_group(&without_id_tags(stem)));
    if cleaned.is_empty() {
        bail!("movie title could not be derived from filename");
    }
    let (title, release_year) = split_movie_title_and_year(&cleaned);
    if title.is_empty() {
        bail!("movie title could not be derived from filename");
    }
    // "The Matrix (1999)/The Matrix.mkv": the folder knows the year.
    if release_year.is_none() {
        if let Some(folder) = folders.last() {
            let (folder_title, folder_year) =
                split_movie_title_and_year(&clean_title(&without_id_tags(folder)));
            if folder_year.is_some()
                && (title_contains(&title, &folder_title)
                    || matches!(match_key(&title).as_str(), "" | "movie" | "video" | "film"))
            {
                return Ok(MovieSeed {
                    title: folder_title,
                    release_year: folder_year,
                });
            }
        }
    }
    Ok(MovieSeed {
        title,
        release_year,
    })
}

fn parse_episode(folders: &[&str], stem: &str) -> Option<EpisodeSeed> {
    let stem = without_leading_group(&without_id_tags(stem));
    let in_file = find_marker(&stem).filter(|marker| {
        // "10x10 (2018)/10x10 (2018).mkv" is a film, not season 10.
        !marker.cross
            || marker.start > 0
            || folders
                .last()
                .is_some_and(|folder| find_marker(folder).is_none())
    });
    if let Some(marker) = in_file {
        let prefix = series_name(&stem[..marker.start]);
        return Some(EpisodeSeed {
            series_title: series_title(folders, &prefix)?,
            season_number: marker.season,
            episode_number: marker.episode,
            episode_title: episode_title(&stem[marker.end..], marker.episode),
            aired_on: None,
        });
    }

    if let Some(daily) = parse_daily_episode(folders, &stem) {
        return Some(daily);
    }

    let folder_marker = folders.iter().rev().find_map(|folder| {
        find_marker(folder)
            .filter(|marker| !marker.cross)
            .map(|marker| (*folder, marker))
    });
    if let Some((folder, marker)) = folder_marker {
        let prefix = series_name(&folder[..marker.start]);
        return Some(EpisodeSeed {
            series_title: series_title(folders, &prefix)?,
            season_number: marker.season,
            episode_number: marker.episode,
            episode_title: episode_title(&folder[marker.end..], marker.episode),
            aired_on: None,
        });
    }

    let season_number = folders
        .iter()
        .rev()
        .find_map(|folder| season_folder(folder))?
        .1;
    let series_title = series_title(folders, "")?;
    let cleaned = clean_title(&stem);
    let words = cleaned.split(' ').collect::<Vec<_>>();
    let end = release_tags_start(&words, 1);
    let named = (1..=end).find(|count| same_title(&words[..*count].join(" "), &series_title));
    let words = &words[named.unwrap_or_default().min(end)..end];
    let (number_at, episode_number) = episode_number(words)?;
    let rest = words[number_at + 1..].join(" ");
    let title = tidy_edges(&rest);
    Some(EpisodeSeed {
        series_title,
        season_number,
        episode_number,
        episode_title: if title.is_empty() {
            format!("Episode {episode_number}")
        } else {
            title
        },
        aired_on: None,
    })
}

/// "The Daily Show 2024.05.01 Guest.mkv". A date alone is not proof of a show, because
/// home videos have dates too, so the folder or release tags have to agree.
fn parse_daily_episode(folders: &[&str], stem: &str) -> Option<EpisodeSeed> {
    let (start, end, date) = find_date(stem)?;
    let prefix = series_name(&stem[..start]);
    let show = split_movie_title_and_year(&prefix).0;
    let in_season = folders.iter().any(|folder| season_folder(folder).is_some());
    let in_show_folder = folders
        .iter()
        .any(|folder| title_contains(&split_movie_title_and_year(&series_name(folder)).0, &show));
    let rest = clean_title(&stem[end..]);
    let words = rest.split(' ').collect::<Vec<_>>();
    let is_release = !prefix.is_empty() && release_tags_start(&words, 0) < words.len();
    if !in_season && !in_show_folder && !is_release {
        return None;
    }
    let title = tidy_edges(&words[..release_tags_start(&words, 0)].join(" "));
    Some(EpisodeSeed {
        series_title: series_title(folders, &prefix)?,
        season_number: u32::try_from(date.year()).ok()?,
        episode_number: date.month() * 100 + date.day(),
        episode_title: if title.is_empty() {
            date.format("%-d %B %Y").to_string()
        } else {
            title
        },
        aired_on: Some(date.to_string()),
    })
}

/// Finds YYYY-MM-DD, also written with dots, spaces or underscores.
fn find_date(value: &str) -> Option<(usize, usize, NaiveDate)> {
    let bytes = value.as_bytes();
    (0..bytes.len()).find_map(|start| {
        if start > 0 && bytes[start - 1].is_ascii_alphanumeric() {
            return None;
        }
        let end = start + 10;
        let text = value.get(start..end)?;
        let separator = |at: usize| matches!(bytes[at], b'-' | b'.' | b' ' | b'_');
        if !separator(start + 4)
            || !separator(start + 7)
            || bytes.get(end).is_some_and(u8::is_ascii_alphanumeric)
        {
            return None;
        }
        let year = text.get(..4)?;
        parse_year(year)?;
        let date = NaiveDate::from_ymd_opt(
            year.parse().ok()?,
            text.get(5..7)?.parse().ok()?,
            text.get(8..)?.parse().ok()?,
        )?;
        Some((start, end, date))
    })
}

/// True for trailers, interviews and other extras kept inside a title's folder. They
/// belong to the title and are not films of their own.
pub fn is_extra(relative_path: &str) -> bool {
    let path = relative_path.replace('\\', "/");
    let mut folders = path.split('/').collect::<Vec<_>>();
    folders.pop();
    folders
        .iter()
        .skip(1)
        .any(|folder| EXTRA_FOLDERS.contains(&match_key(folder).as_str()))
}

/// "Episode 4", "Ep04", "E04", or the first plain number.
fn episode_number(words: &[&str]) -> Option<(usize, u32)> {
    let after = |prefix: &str| {
        words.iter().enumerate().find_map(|(index, word)| {
            let word = bare(word).to_ascii_lowercase();
            let digits = word.strip_prefix(prefix)?;
            if digits.is_empty() {
                let next = bare(words.get(index + 1)?);
                return Some((index + 1, whole_number(next)?));
            }
            Some((index, whole_number(digits)?))
        })
    };
    after("episode")
        .or_else(|| after("ep"))
        .or_else(|| after("e"))
        .or_else(|| {
            words
                .iter()
                .enumerate()
                .find_map(|(index, word)| Some((index, whole_number(bare(word))?)))
        })
}

fn whole_number(value: &str) -> Option<u32> {
    (!value.is_empty() && value.len() <= 4 && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

/// Chooses which folder names the show. `prefix` is what the file name says.
fn series_title(folders: &[&str], prefix: &str) -> Option<String> {
    let mut names = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        if let Some((before, _)) = season_folder(folder) {
            let before = series_name(before);
            if !before.is_empty() {
                names.push(before);
            } else if let Some(above) = index.checked_sub(1).and_then(|above| names.get(above)) {
                // The folder that holds "Season 1" is the show, whatever is above it.
                if !above.is_empty() {
                    return Some(above.clone());
                }
            }
            continue;
        }
        let before = find_marker(folder)
            .filter(|marker| !marker.cross)
            .map_or(*folder, |marker| &folder[..marker.start]);
        names.push(series_name(before));
    }
    let is_show = |name: &&String| {
        let key = match_key(name);
        !name.is_empty()
            && !GROUPING_FOLDERS.contains(&key.as_str())
            && !EXTRA_FOLDERS.contains(&key.as_str())
    };
    if !prefix.is_empty() {
        let plain = |name: &str| split_movie_title_and_year(name).0;
        let agreeing = names
            .iter()
            .rev()
            .filter(is_show)
            .find(|name| title_contains(&plain(name), &plain(prefix)));
        if let Some(name) = agreeing {
            return Some(name.clone());
        }
    }
    names
        .iter()
        .find(is_show)
        .cloned()
        .or_else(|| (!prefix.is_empty()).then(|| prefix.to_string()))
        .or_else(|| names.into_iter().find(|name| !name.is_empty()))
}

/// A show's name with its year but without id and release tags.
fn series_name(raw: &str) -> String {
    let cleaned = clean_title(&without_leading_group(&without_id_tags(raw)));
    let words = cleaned.split(' ').collect::<Vec<_>>();
    let end = release_tags_start(&words, 1);
    words[..end]
        .join(" ")
        .trim_matches(|character: char| matches!(character, '-' | ' ' | '[' | '{' | '('))
        .to_string()
}

fn episode_title(raw: &str, episode_number: u32) -> String {
    let cleaned = clean_title(raw);
    let words = cleaned.split(' ').collect::<Vec<_>>();
    let end = release_tags_start(&words, 0);
    let words = &words[..end];
    let title = tidy_edges(&words.join(" "));
    if title.is_empty() || words.iter().all(|word| is_edition_word(word)) {
        format!("Episode {episode_number}")
    } else {
        title
    }
}

/// Splits "Show Name Season 2" or "Show.Name.S02.1080p" into the text before the
/// season and its number. "Open Season (2006)" is not a season folder.
fn season_folder(name: &str) -> Option<(&str, u32)> {
    let words = words_with_offsets(name);
    let lowered: Vec<String> = words
        .iter()
        .map(|(_, word)| word.to_ascii_lowercase())
        .collect();
    if matches!(lowered.as_slice(), [only] if only == "specials" || only == "special") {
        return Some(("", 0));
    }
    for (index, word) in lowered.iter().enumerate() {
        for label in ["season", "staffel", "saison", "temporada", "series"] {
            let Some(digits) = word.strip_prefix(label) else {
                continue;
            };
            if label == "series" && index > 0 {
                continue;
            }
            let digits = if digits.is_empty() {
                // The number has to follow directly: "Season 2", not "Season (2006)".
                let Some((offset, next)) = words.get(index + 1) else {
                    continue;
                };
                let gap = &name[words[index].0 + words[index].1.len()..*offset];
                if gap.contains(['(', '[', '{']) {
                    continue;
                }
                next
            } else {
                digits
            };
            if let Some(number) = whole_number(digits) {
                return Some((&name[..words[index].0], number));
            }
        }
        let short = word
            .strip_prefix('s')
            .filter(|digits| digits.len() <= 2)
            .and_then(whole_number);
        if let Some(number) = short {
            let next = words.get(index + 1).map(|(_, next)| *next);
            if next.is_none_or(|next| is_release_tag(next, None) || is_edition_word(next)) {
                return Some((&name[..words[index].0], number));
            }
        }
    }
    None
}

fn words_with_offsets(value: &str) -> Vec<(usize, &str)> {
    let mut words = Vec::new();
    let mut start = None;
    for (index, character) in value.char_indices() {
        if character.is_alphanumeric() {
            start.get_or_insert(index);
        } else if let Some(begin) = start.take() {
            words.push((begin, &value[begin..index]));
        }
    }
    if let Some(begin) = start {
        words.push((begin, &value[begin..]));
    }
    words
}

#[derive(Debug, Clone, Copy)]
struct EpisodeMarker {
    start: usize,
    end: usize,
    season: u32,
    episode: u32,
    /// Written as "1x02".
    cross: bool,
}

/// Finds S01E02, S01.E02, s1e100, S01E01-E02 or 1x02.
fn find_marker(value: &str) -> Option<EpisodeMarker> {
    let bytes = value.as_bytes();
    let boundary = |index: usize| index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
    (0..bytes.len())
        .filter(|index| boundary(*index))
        .find_map(|index| season_episode_marker(bytes, index, true))
        // "ShowS01E02" has no separator, so ask for the full form.
        .or_else(|| {
            (0..bytes.len()).find_map(|index| {
                season_episode_marker(bytes, index, false)
                    .filter(|marker| marker.end - marker.start >= 6)
            })
        })
        .or_else(|| {
            (0..bytes.len())
                .filter(|index| boundary(*index))
                .find_map(|index| cross_marker(bytes, index))
        })
}

fn season_episode_marker(bytes: &[u8], start: usize, separators: bool) -> Option<EpisodeMarker> {
    if !bytes[start].eq_ignore_ascii_case(&b's') {
        return None;
    }
    let (season, mut at) = digits(bytes, start + 1, 4)?;
    if separators {
        let gap = bytes[at..]
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'.' | b'_' | b'-'))
            .count();
        at += gap.min(3);
    }
    if !bytes.get(at)?.eq_ignore_ascii_case(&b'e') {
        return None;
    }
    let (episode, mut end) = digits(bytes, at + 1, 4)?;
    // A file can hold several episodes; it is listed under the first one.
    loop {
        let dash = usize::from(bytes.get(end) == Some(&b'-'));
        let letter = usize::from(
            bytes
                .get(end + dash)
                .is_some_and(|byte| byte.eq_ignore_ascii_case(&b'e')),
        );
        if dash + letter == 0 {
            break;
        }
        match digits(bytes, end + dash + letter, 3) {
            Some((_, next))
                if next - (end + dash + letter) >= 2
                    && bytes.get(next).is_none_or(|byte| {
                        !byte.is_ascii_alphanumeric() || byte.eq_ignore_ascii_case(&b'e')
                    }) =>
            {
                end = next;
            }
            _ => break,
        }
    }
    Some(EpisodeMarker {
        start,
        end,
        season,
        episode,
        cross: false,
    })
}

fn cross_marker(bytes: &[u8], start: usize) -> Option<EpisodeMarker> {
    let (season, at) = digits(bytes, start, 2)?;
    if !bytes.get(at)?.eq_ignore_ascii_case(&b'x') {
        return None;
    }
    let (episode, end) = digits(bytes, at + 1, 3)?;
    (end - at > 2
        && bytes
            .get(end)
            .is_none_or(|byte| !byte.is_ascii_alphanumeric()))
    .then_some(EpisodeMarker {
        start,
        end,
        season,
        episode,
        cross: true,
    })
}

/// Reads up to `max` digits, and nothing when more follow.
fn digits(bytes: &[u8], start: usize, max: usize) -> Option<(u32, usize)> {
    let count = bytes
        .get(start..)?
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if count == 0 || count > max {
        return None;
    }
    let text = std::str::from_utf8(&bytes[start..start + count]).ok()?;
    Some((text.parse().ok()?, start + count))
}

/// Index of the first release tag at or after `from`, else the number of words.
fn release_tags_start(words: &[&str], from: usize) -> usize {
    (from..words.len())
        .find(|index| is_release_tag(words[*index], words.get(index + 1).copied()))
        .unwrap_or(words.len())
}

fn is_release_tag(word: &str, next: Option<&str>) -> bool {
    let word = bare(word).to_ascii_lowercase();
    let known = |value: &str| {
        matches!(
            value,
            "480p"
                | "480i"
                | "540p"
                | "576p"
                | "576i"
                | "720p"
                | "1080p"
                | "1080i"
                | "2160p"
                | "4320p"
                | "4k"
                | "uhd"
                | "bluray"
                | "blu-ray"
                | "bdrip"
                | "brrip"
                | "bdremux"
                | "remux"
                | "webrip"
                | "web-rip"
                | "web-dl"
                | "webdl"
                | "hdtv"
                | "pdtv"
                | "sdtv"
                | "dvdrip"
                | "dvdscr"
                | "dvd5"
                | "dvd9"
                | "hdrip"
                | "hdcam"
                | "x264"
                | "x265"
                | "h264"
                | "h265"
                | "h.264"
                | "h.265"
                | "hevc"
                | "xvid"
                | "divx"
                | "10bit"
                | "8bit"
                | "hdr10"
                | "hdr10+"
        )
    };
    if known(&word) || word.split_once('-').is_some_and(|(head, _)| known(head)) {
        return true;
    }
    // Everyday words count only right before a definite tag: "WEB H264", "H 264".
    let next = next.map(|next| bare(next).to_ascii_lowercase());
    match (word.as_str(), next.as_deref()) {
        ("web" | "dvd" | "hdr" | "dv" | "amzn" | "nf" | "dsnp" | "hmax", Some(next)) => {
            known(next)
                || next.split_once('-').is_some_and(|(head, _)| known(head))
                || matches!(next, "web" | "h" | "x")
        }
        ("h" | "x", Some(next)) => next.starts_with("264") || next.starts_with("265"),
        _ => false,
    }
}

fn is_edition_word(word: &str) -> bool {
    matches!(
        bare(word).to_ascii_lowercase().as_str(),
        "extended"
            | "unrated"
            | "uncut"
            | "director's"
            | "directors"
            | "remastered"
            | "imax"
            | "proper"
            | "repack"
            | "rerip"
            | "internal"
            | "limited"
            | "theatrical"
            | "criterion"
            | "multi"
            | "dual"
            | "dubbed"
            | "subbed"
            | "french"
            | "german"
            | "italian"
            | "spanish"
            | "english"
            | "nordic"
            | "complete"
            | "3d"
            | "hdr"
            | "dv"
            | "web"
            | "dvd"
            | "amzn"
            | "nf"
            | "dsnp"
            | "hmax"
            | "edition"
            | "cut"
    )
}

fn bare(word: &str) -> &str {
    word.trim_matches(|character: char| {
        matches!(character, '(' | ')' | '[' | ']' | '{' | '}' | ',' | '-')
    })
}

fn tidy_edges(value: &str) -> String {
    let trimmed = value
        .trim_matches(|character: char| matches!(character, '-' | ' ' | '–' | '—'))
        .trim_end_matches(['(', '[', '{'])
        .trim_end();
    // Drop a closing bracket whose opening one was cut away.
    let trimmed = match trimmed.chars().next() {
        Some(')' | ']' | '}') => &trimmed[1..],
        _ => trimmed,
    };
    clean_title(trimmed)
}

fn split_parenthesized_year(value: &str) -> Option<(String, u16)> {
    // Release names can end in a copy number or edition, e.g. Movie (2007) ... (104).
    // Find the first actual year instead of treating the last parentheses as the year.
    for (open, _, inner) in bracket_groups(value) {
        let Some(year) = parse_year(inner) else {
            continue;
        };
        let title = clean_title(value[..open].trim());
        if !title.is_empty() {
            return Some((title, year));
        }
    }
    None
}

fn parse_year(value: &str) -> Option<u16> {
    if value.len() != 4 {
        return None;
    }
    let year = value.parse::<u16>().ok()?;
    (1880..=2100).contains(&year).then_some(year)
}

/// Every "(…)", "[…]" and "{…}" as (start, end, text inside).
fn bracket_groups(value: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    value.char_indices().filter_map(move |(open, character)| {
        let close = match character {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            _ => return None,
        };
        let length = value[open + 1..].find(close)?;
        let end = open + 1 + length;
        Some((open, end + 1, &value[open + 1..end]))
    })
}

fn parse_id_tag(inner: &str) -> Option<TitleRef> {
    let inner = inner.trim().to_ascii_lowercase();
    if is_imdb_id(&inner) {
        return Some(TitleRef::new("imdb", inner));
    }
    let (label, value) = inner.split_once(['-', '=', ':'])?;
    let value = value.trim();
    let numeric =
        !value.is_empty() && value.len() <= 10 && value.bytes().all(|byte| byte.is_ascii_digit());
    match label.trim() {
        "tmdb" | "tmdbid" if numeric => Some(TitleRef::new("tmdb", value)),
        "tvdb" | "tvdbid" if numeric => Some(TitleRef::new("tvdb", value)),
        "imdb" | "imdbid" if is_imdb_id(value) => Some(TitleRef::new("imdb", value)),
        _ => None,
    }
}

pub(crate) fn is_imdb_id(value: &str) -> bool {
    value.strip_prefix("tt").is_some_and(|digits| {
        (7..=10).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn without_id_tags(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut kept = 0;
    for (open, end, inner) in bracket_groups(value) {
        if open >= kept && (parse_id_tag(inner).is_some() || edition_tag(inner).is_some()) {
            result.push_str(&value[kept..open]);
            kept = end;
        }
    }
    result.push_str(&value[kept..]);
    result
}

/// "[Group] Title" loses the group, unless nothing else is left.
fn without_leading_group(value: &str) -> String {
    let trimmed = value.trim_start();
    if trimmed.starts_with('[') {
        if let Some((0, end, _)) = bracket_groups(trimmed).next() {
            let rest = trimmed[end..].trim_start_matches([' ', '.', '_', '-']);
            if !match_key(rest).is_empty() {
                return rest.to_string();
            }
        }
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie(path: &str) -> (String, Option<u16>) {
        match parse_media_path(path).unwrap() {
            MetadataSeed::Movie(seed) => (seed.title, seed.release_year),
            MetadataSeed::Episode(seed) => panic!("{path} parsed as an episode: {seed:?}"),
        }
    }

    fn episode(path: &str) -> (String, u32, u32, String) {
        match parse_media_path(path).unwrap() {
            MetadataSeed::Episode(seed) => (
                seed.series_title,
                seed.season_number,
                seed.episode_number,
                seed.episode_title,
            ),
            MetadataSeed::Movie(seed) => panic!("{path} parsed as a movie: {seed:?}"),
        }
    }

    #[test]
    fn clean_title_normalizes_common_filename_separators() {
        assert_eq!(clean_title("The.Show_S01E02"), "The Show S01E02");
        assert_eq!(clean_title("Mr. Nobody"), "Mr. Nobody");
    }

    #[test]
    fn editions_are_read_from_tags_and_release_names() {
        for (path, expected) in [
            ("Film (2010) - Director's Cut.mkv", Some("Director's Cut")),
            ("Film.2010.Directors.Cut.1080p.mkv", Some("Director's Cut")),
            ("Film (2010) {edition-Fan Restoration}.mkv", Some("Fan Restoration")),
            ("Film (2010)/Film.2010.EXTENDED.1080p.mkv", Some("Extended")),
            ("Film (2010) - 1080p.mkv", None),
            ("The Extended Family (2010).mkv", None),
            ("Film {edition-Final Cut}.mkv", Some("Final Cut")),
        ] {
            assert_eq!(edition(path).as_deref(), expected, "{path}");
        }
    }

    #[test]
    fn movies_are_read_from_tidy_and_release_names() {
        for (path, title, year) in [
            ("The Movie (2024).mkv", "The Movie", Some(2024)),
            ("Just A Movie.mp4", "Just A Movie", None),
            (
                "The.Matrix.1999.1080p.BluRay.x264-GRP.mkv",
                "The Matrix",
                Some(1999),
            ),
            (
                "The Matrix (1999)/The.Matrix.1080p.mkv",
                "The Matrix",
                Some(1999),
            ),
            ("The Matrix (1999)/movie.mkv", "The Matrix", Some(1999)),
            (
                "2001.A.Space.Odyssey.1968.2160p.UHD.mkv",
                "2001 A Space Odyssey",
                Some(1968),
            ),
            ("1917.2019.720p.WEB-DL.mkv", "1917", Some(2019)),
            ("Blade Runner 2049.mkv", "Blade Runner 2049", None),
            (
                "Blade.Runner.2049.2017.1080p.mkv",
                "Blade Runner 2049",
                Some(2017),
            ),
            ("Movie.2010.EXTENDED.1080p.mkv", "Movie", Some(2010)),
            ("Movie (2010) - Director's Cut.mkv", "Movie", Some(2010)),
            ("Movie {edition-Final Cut}.mkv", "Movie", None),
            ("Amélie [2001] [1080p].mkv", "Amélie", Some(2001)),
            ("Open Season (2006).mkv", "Open Season", Some(2006)),
            (
                "Open Season (2006)/Open Season (2006).mkv",
                "Open Season",
                Some(2006),
            ),
            ("10x10 (2018)/10x10 (2018).mkv", "10x10", Some(2018)),
            (
                "Alien (1979) {tmdb-348}/Alien (1979) {tmdb-348}.mkv",
                "Alien",
                Some(1979),
            ),
            (
                "The Simpsons Movie (2007) - 1080p - release (104).mkv",
                "The Simpsons Movie",
                Some(2007),
            ),
            (
                "(500) Days of Summer (2009) (Director's Cut).mkv",
                "(500) Days of Summer",
                Some(2009),
            ),
            (
                "千と千尋の神隠し (2001).mkv",
                "千と千尋の神隠し",
                Some(2001),
            ),
        ] {
            assert_eq!(movie(path), (title.to_string(), year), "{path}");
        }
    }

    #[test]
    fn episodes_are_read_from_common_layouts() {
        for (path, series, season, number, title) in [
            (
                "Show Name/Season 01/Show Name - S01E02 - Pilot.mkv",
                "Show Name",
                1,
                2,
                "Pilot",
            ),
            (
                "Show.Name.S01E02.The.One.1080p.WEB.H264-GRP.mkv",
                "Show Name",
                1,
                2,
                "The One",
            ),
            (
                "Show.Name.S01.1080p.BluRay/Show.Name.S01E03.mkv",
                "Show Name",
                1,
                3,
                "Episode 3",
            ),
            (
                "One Piece (1999)/Season 21/One Piece - S21E1000.mkv",
                "One Piece (1999)",
                21,
                1000,
                "Episode 1000",
            ),
            ("Naruto/S01E100.mkv", "Naruto", 1, 100, "Episode 100"),
            (
                "Friends/1x02 - The Sonogram.avi",
                "Friends",
                1,
                2,
                "The Sonogram",
            ),
            (
                "TV Shows/Friends/Season 1/Friends S01E02.mkv",
                "Friends",
                1,
                2,
                "Episode 2",
            ),
            ("Drama/Lost/Season 2/04.mkv", "Lost", 2, 4, "Episode 4"),
            ("TV/Lost.S01E04.mkv", "Lost", 1, 4, "Episode 4"),
            (
                "Lost/Season 2/04 - Everybody.mkv",
                "Lost",
                2,
                4,
                "Everybody",
            ),
            (
                "Lost/Season 2/Episode 5 The Hatch.mkv",
                "Lost",
                2,
                5,
                "The Hatch",
            ),
            ("Lost/Specials/Lost S00E01.mkv", "Lost", 0, 1, "Episode 1"),
            (
                "Lost/Season 1/S01E01-E02 - Pilot.mkv",
                "Lost",
                1,
                1,
                "Pilot",
            ),
            (
                "Lost/Season 1/Lost.S01E04.HDTV/a.mkv",
                "Lost",
                1,
                4,
                "Episode 4",
            ),
            (
                "Lost {tvdb-73739}/Season 1/Lost - S01E05.mkv",
                "Lost",
                1,
                5,
                "Episode 5",
            ),
        ] {
            assert_eq!(
                episode(path),
                (series.to_string(), season, number, title.to_string()),
                "{path}"
            );
        }
    }

    #[test]
    fn names_from_the_bug_hunt_are_read_correctly() {
        for (path, series, season, number, title) in [
            (
                "Show/Show.S01E02.1080p.WEB/abc.mkv",
                "Show",
                1,
                2,
                "Episode 2",
            ),
            ("Show - S01E01.mkv", "Show", 1, 1, "Episode 1"),
            (
                "Show.S01E01.1080p.WEB.x264-GRP.mkv",
                "Show",
                1,
                1,
                "Episode 1",
            ),
            (
                "Other.Show/other.show.2x03.hdtv.mkv",
                "Other Show",
                2,
                3,
                "Episode 3",
            ),
            ("Show/S01E04-E05 - Double.mkv", "Show", 1, 4, "Double"),
            ("Open Season/S01E01.mkv", "Open Season", 1, 1, "Episode 1"),
        ] {
            assert_eq!(
                episode(path),
                (series.to_string(), season, number, title.to_string()),
                "{path}"
            );
        }
        assert_eq!(
            movie("1917.2019.2160p.BluRay.x265-GRP.mkv"),
            ("1917".to_string(), Some(2019))
        );
    }

    #[test]
    fn daily_shows_are_episodes_but_dated_home_videos_are_not() {
        for path in [
            "Show/Show.2024.05.01.mkv",
            "Show/Season 2024/2024-05-01.mkv",
            "Show.2024.05.01.720p.HDTV.mkv",
        ] {
            let MetadataSeed::Episode(seed) = parse_media_path(path).unwrap() else {
                panic!("{path} is not an episode");
            };
            assert_eq!(seed.series_title, "Show", "{path}");
            assert_eq!((seed.season_number, seed.episode_number), (2024, 501));
            assert_eq!(seed.aired_on.as_deref(), Some("2024-05-01"));
            assert_eq!(seed.episode_title, "1 May 2024");
        }
        movie("Holiday/Beach 2024-05-01.mkv");
        movie("2024-05-01.mkv");
    }

    #[test]
    fn extras_belong_to_their_title() {
        assert!(is_extra("Alien (1979)/Extras/Behind the scenes.mkv"));
        assert!(is_extra("Alien (1979)/Behind The Scenes/one.mkv"));
        assert!(!is_extra("Extras/S01E01.mkv"));
        assert!(!is_extra("Alien (1979)/Alien (1979).mkv"));
        assert!(!is_extra("Show/Specials/S00E01.mkv"));
    }

    #[test]
    fn library_ids_in_names_are_recognized() {
        assert_eq!(
            tagged_id("Alien (1979) {tmdb-348}/Alien.mkv", false),
            Some(TitleRef::new("tmdb", "348"))
        );
        assert_eq!(
            tagged_id("Alien (1979) [imdbid-tt0078748].mkv", false),
            Some(TitleRef::new("imdb", "tt0078748"))
        );
        assert_eq!(
            tagged_id("Lost [tvdbid=73739]/Season 1/S01E01 {tvdb-1}.mkv", true),
            Some(TitleRef::new("tvdb", "73739"))
        );
        assert_eq!(tagged_id("Movie [1080p] (2009).mkv", false), None);
        assert_eq!(tagged_id("Movie {edition-Director's Cut}.mkv", false), None);
    }

    #[test]
    fn odd_names_never_panic() {
        for path in [
            "é.mkv",
            "S01E02/é.mkv",
            "[]/().mkv",
            "SéE01.mkv",
            ".mkv",
            "S",
            "1x",
            "S01E",
            "[a.mkv",
            "Season/Season.mkv",
            "ſ01E02.mkv",
        ] {
            let _ = parse_media_path(path);
            let _ = tagged_id(path, true);
        }
        assert!(parse_media_path("").is_err());
    }
}
