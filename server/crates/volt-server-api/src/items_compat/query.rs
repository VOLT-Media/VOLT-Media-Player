use std::cmp::Ordering;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;

/// `/Items` query options. Jellyfin reads parameter names in any case and accepts lists
/// either comma-separated or as a repeated parameter, so apps send all of these forms.
#[derive(Debug, Default)]
pub(crate) struct ItemsQuery {
    pub(super) user_id: Option<String>,
    pub(super) parent_id: Option<String>,
    pub(super) start_index: Option<u32>,
    pub(super) limit: Option<u32>,
    pub(super) recursive: Option<bool>,
    pub(super) search_term: Option<String>,
    pub(super) include_item_types: Option<String>,
    pub(super) exclude_item_types: Option<String>,
    pub(super) enable_user_data: Option<bool>,
    pub(super) is_favorite: Option<bool>,
    pub(super) is_played: Option<bool>,
    pub(super) is_resumable: Option<bool>,
    pub(super) ids: Option<String>,
    pub(super) years: Option<String>,
    pub(super) name_starts_with: Option<String>,
    pub(super) name_less_than: Option<String>,
    pub(super) sort_by: Vec<SortKey>,
    pub(super) sort_descending: Vec<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SortKey {
    Name,
    SeriesName,
    Year,
    DateCreated,
    DatePlayed,
    PlayCount,
    Runtime,
    Favorite,
    Played,
    Episode,
    Random,
}

impl ItemsQuery {
    pub(super) fn parse(raw: &str) -> Result<Self, StatusCode> {
        let mut query = Self::default();
        for (name, value) in url::form_urlencoded::parse(raw.as_bytes()) {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match name.to_ascii_lowercase().as_str() {
                "userid" => query.user_id = Some(value.to_string()),
                "parentid" => query.parent_id = Some(value.to_string()),
                "startindex" => query.start_index = Some(number(value)?),
                "limit" => query.limit = Some(number(value)?),
                "recursive" => query.recursive = Some(boolean(value)?),
                "searchterm" => query.search_term = Some(value.to_string()),
                "includeitemtypes" => append(&mut query.include_item_types, value),
                "excludeitemtypes" => append(&mut query.exclude_item_types, value),
                "enableuserdata" => query.enable_user_data = Some(boolean(value)?),
                "isfavorite" => query.is_favorite = Some(boolean(value)?),
                "isplayed" => query.is_played = Some(boolean(value)?),
                "filters" => query.add_filters(value),
                "ids" => append(&mut query.ids, value),
                "years" => append(&mut query.years, value),
                "namestartswith" => query.name_starts_with = Some(value.to_lowercase()),
                "namelessthan" => query.name_less_than = Some(value.to_lowercase()),
                "sortby" => query.sort_by.extend(value.split(',').filter_map(sort_key)),
                "sortorder" => query.sort_descending.extend(
                    value
                        .split(',')
                        .map(|order| order.trim().to_ascii_lowercase().starts_with("desc")),
                ),
                _ => {}
            }
        }
        Ok(query)
    }

    fn add_filters(&mut self, value: &str) {
        for filter in value.split(',') {
            match filter.trim().to_ascii_lowercase().as_str() {
                "isfavorite" | "isfavoriteorlikes" | "likes" => self.is_favorite = Some(true),
                "isplayed" => self.is_played = Some(true),
                "isunplayed" => self.is_played = Some(false),
                "isresumable" => self.is_resumable = Some(true),
                _ => {}
            }
        }
    }

    /// The direction for the sort key at `index`. A single order applies to every key.
    pub(super) fn direction(&self, index: usize, ordering: Ordering) -> Ordering {
        let descending = self
            .sort_descending
            .get(index)
            .or_else(|| self.sort_descending.last())
            .copied()
            .unwrap_or(false);
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ItemsQuery {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::parse(parts.uri.query().unwrap_or_default())
    }
}

fn append(list: &mut Option<String>, value: &str) {
    match list {
        Some(list) => {
            list.push(',');
            list.push_str(value);
        }
        None => *list = Some(value.to_string()),
    }
}

fn number(value: &str) -> Result<u32, StatusCode> {
    value.parse().map_err(|_| StatusCode::BAD_REQUEST)
}

fn boolean(value: &str) -> Result<bool, StatusCode> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

fn sort_key(value: &str) -> Option<SortKey> {
    Some(match value.trim().to_ascii_lowercase().as_str() {
        "sortname" | "name" => SortKey::Name,
        "seriessortname" => SortKey::SeriesName,
        "productionyear" | "premieredate" => SortKey::Year,
        "datecreated" | "datelastcontentadded" => SortKey::DateCreated,
        "dateplayed" | "seriesdateplayed" => SortKey::DatePlayed,
        "playcount" => SortKey::PlayCount,
        "runtime" => SortKey::Runtime,
        "isfavoriteorliked" => SortKey::Favorite,
        "isplayed" | "isunplayed" => SortKey::Played,
        "airedepisodeorder" | "parentindexnumber" | "indexnumber" => SortKey::Episode,
        "random" => SortKey::Random,
        // Ratings and the like are not on record, so they cannot order anything.
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_any_case_and_repeated_or_comma_separated_lists() {
        let query = ItemsQuery::parse(
            "includeItemTypes=Movie&includeItemTypes=Series&IDS=a,b&ids=c&Filters=IsUnplayed,IsFavorite\
             &sortBy=DateCreated,SortName&sortOrder=Descending,Ascending&Limit=500",
        )
        .expect("query should parse");
        assert_eq!(query.include_item_types.as_deref(), Some("Movie,Series"));
        assert_eq!(query.ids.as_deref(), Some("a,b,c"));
        assert_eq!(query.is_played, Some(false));
        assert_eq!(query.is_favorite, Some(true));
        assert_eq!(query.sort_by, [SortKey::DateCreated, SortKey::Name]);
        assert_eq!(query.limit, Some(500));
        assert_eq!(query.direction(0, Ordering::Less), Ordering::Greater);
        assert_eq!(query.direction(1, Ordering::Less), Ordering::Less);
        assert!(ItemsQuery::parse("Limit=-1").is_err());
    }
}
