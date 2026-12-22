//! Hands approved requests to the owner's own Radarr or Sonarr, through their v3 API.

use std::fmt;

use anyhow::{Result, bail};
use reqwest::Method;
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

use super::{LinkedService, RequestKind};
use crate::integrations::outbound::{self, JsonAnswer};
use crate::metadata::model::TitleRef;

const MAX_ERROR_LENGTH: usize = 300;
const MAX_KEY_LENGTH: usize = 200;
/// Sonarr's own names. The first one is the default.
const SHOW_MONITORS: [&str; 5] = ["all", "future", "firstSeason", "lastSeason", "pilot"];
/// When Radarr starts looking for a movie, in Radarr's own names.
const MOVIE_MONITORS: [&str; 3] = ["released", "inCinemas", "announced"];
/// Older versions want settings that VOLT doesn't ask for.
const OLDEST_SONARR: u32 = 4;

#[derive(Clone)]
pub(super) struct Service {
    pub link: LinkedService,
    pub api_key: String,
}

impl fmt::Debug for Service {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Service")
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

/// What the owner enters. Without a key, the saved one is used.
#[derive(Debug, Clone)]
pub struct ServiceInput {
    pub kind: RequestKind,
    pub url: String,
    pub api_key: Option<String>,
    pub allow_home_network: bool,
    pub quality_profile_id: Option<i64>,
    pub root_folder: Option<String>,
    pub monitor: Option<String>,
    pub search_now: bool,
}

/// What a working Radarr or Sonarr offers to choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceCheck {
    pub version: String,
    pub quality_profiles: Vec<QualityProfile>,
    pub root_folders: Vec<RootFolder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QualityProfile {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootFolder {
    pub path: String,
    pub free_bytes: Option<i64>,
}

/// Why a call didn't work, as a sentence for the owner.
#[derive(Debug)]
pub(super) enum Failure {
    /// May work later, such as when the other computer is off.
    ForNow(String),
    /// Somebody has to change something first.
    ForGood(String),
}

impl Failure {
    pub fn message(self) -> String {
        match self {
            Self::ForNow(message) | Self::ForGood(message) => message,
        }
    }
}

type Answer<T> = std::result::Result<T, Failure>;

/// Checks an address and tidies it, so that a path can be added.
pub(super) fn tidy_address(raw: &str) -> Result<String> {
    let mut url = outbound::parse_address(raw)?;
    url.set_query(None);
    let path = url.path().trim_end_matches('/').to_string();
    url.set_path(&path);
    Ok(url.as_str().trim_end_matches('/').to_string())
}

pub(super) fn tidy_key(raw: &str) -> Result<String> {
    let key = raw.trim();
    if key.is_empty() {
        bail!("Enter the API key. You find it under Settings, General.");
    }
    if key.len() > MAX_KEY_LENGTH || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        bail!("That doesn’t look like an API key.");
    }
    Ok(key.to_string())
}

pub(super) fn known_monitor(kind: RequestKind, chosen: Option<&str>) -> Result<String> {
    let known: &[&str] = match kind {
        RequestKind::Movie => &MOVIE_MONITORS,
        RequestKind::Series => &SHOW_MONITORS,
    };
    let chosen = chosen.unwrap_or(known[0]);
    if !known.contains(&chosen) {
        bail!("Choose what to look for.");
    }
    Ok(chosen.to_string())
}

impl Service {
    fn name(&self) -> &'static str {
        self.link.kind.service_name()
    }

    async fn call(
        &self,
        own_port: u16,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Answer<JsonAnswer> {
        let broken = |error: anyhow::Error| Failure::ForNow(format!("{error:#}"));
        let mut url: Url = outbound::parse_address(&format!("{}/api/v3/{path}", self.link.url))
            .map_err(|error| Failure::ForGood(format!("{error:#}")))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let destination = outbound::resolve(&url, self.link.allow_home_network)
            .await
            .map_err(broken)?;
        // VOLT trusts requests from this computer more than others.
        if destination.is_on_this_computer(own_port) {
            return Err(Failure::ForGood(
                "That address is this VOLT server itself.".into(),
            ));
        }
        destination
            .json(
                method,
                &[
                    ("X-Api-Key", self.api_key.clone()),
                    ("Accept", "application/json".into()),
                ],
                body.map(Value::to_string),
            )
            .await
            .map_err(broken)
    }

    /// Reads something. `None` when the service has no such thing.
    async fn read(
        &self,
        own_port: u16,
        path: &str,
        query: &[(&str, String)],
    ) -> Answer<Option<Value>> {
        let answer = self.call(own_port, Method::GET, path, query, None).await?;
        match answer.status {
            200..=299 => answer.body.map(Some).ok_or_else(|| self.stranger()),
            404 => Ok(None),
            _ => Err(self.refusal(answer)),
        }
    }

    fn stranger(&self) -> Failure {
        let name = self.name();
        Failure::ForGood(format!(
            "What answers at that address isn’t {name}. Check the port, and add {name}’s URL base if it has one."
        ))
    }

    fn refusal(&self, answer: JsonAnswer) -> Failure {
        let name = self.name();
        match answer.status {
            300..=399 => Failure::ForGood(format!(
                "{name} sent VOLT to another address. Enter the final address instead, with {name}’s URL base if it has one."
            )),
            401 | 403 => Failure::ForGood(format!("{name} didn’t accept the API key.")),
            429 => Failure::ForNow(format!("{name} asked VOLT to slow down.")),
            500..=599 => Failure::ForNow(format!(
                "{name} had a problem of its own (HTTP {}).",
                answer.status
            )),
            status => Failure::ForGood(match reasons(answer.body.as_ref()) {
                Some(reasons) => format!("{name} said: {reasons}"),
                None => format!("{name} didn’t accept the request (HTTP {status})."),
            }),
        }
    }

    pub async fn check(&self, own_port: u16) -> Answer<ServiceCheck> {
        let status = self
            .read(own_port, "system/status", &[])
            .await?
            .ok_or_else(|| self.stranger())?;
        let name = self.name();
        match status["appName"].as_str() {
            Some(app) if app.eq_ignore_ascii_case(name) => {}
            Some(app @ ("Radarr" | "Sonarr")) => {
                return Err(Failure::ForGood(format!(
                    "That is {app}. This needs the address of {name}."
                )));
            }
            _ => return Err(self.stranger()),
        }
        let version = status["version"].as_str().unwrap_or_default().to_string();
        let major = version
            .split('.')
            .next()
            .and_then(|major| major.parse::<u32>().ok());
        if self.link.kind == RequestKind::Series && major.is_some_and(|major| major < OLDEST_SONARR)
        {
            return Err(Failure::ForGood(format!(
                "This is Sonarr {version}. VOLT needs Sonarr {OLDEST_SONARR} or newer."
            )));
        }
        let profiles = self
            .read(own_port, "qualityprofile", &[])
            .await?
            .ok_or_else(|| self.stranger())?;
        let folders = self
            .read(own_port, "rootfolder", &[])
            .await?
            .ok_or_else(|| self.stranger())?;
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        Ok(ServiceCheck {
            version,
            quality_profiles: list(&profiles)
                .iter()
                .filter_map(|profile| {
                    Some(QualityProfile {
                        id: profile["id"].as_i64()?,
                        name: profile["name"].as_str()?.to_string(),
                    })
                })
                .collect(),
            root_folders: list(&folders)
                .iter()
                .filter_map(|folder| {
                    Some(RootFolder {
                        path: folder["path"].as_str()?.to_string(),
                        free_bytes: folder["freeSpace"].as_i64(),
                    })
                })
                .collect(),
        })
    }

    /// Adds a title. Returns something the owner should know about it, if anything.
    pub async fn add(&self, own_port: u16, references: &[TitleRef]) -> Answer<Option<String>> {
        let (path, found) = match self.link.kind {
            RequestKind::Movie => ("movie", self.find_movie(own_port, references).await?),
            RequestKind::Series => ("series", self.find_show(own_port, references).await?),
        };
        let name = self.name();
        let Some(mut title) = found else {
            return Err(Failure::ForGood(format!("{name} doesn’t know this title.")));
        };
        let id_name = match self.link.kind {
            RequestKind::Movie => "tmdbId",
            RequestKind::Series => "tvdbId",
        };
        let Some(id) = title[id_name].as_i64().filter(|id| *id > 0) else {
            return Err(Failure::ForGood(format!("{name} doesn’t know this title.")));
        };
        // A request can be sent twice, for example when the answer to the first got lost.
        let existing = self
            .read(own_port, path, &[(id_name, id.to_string())])
            .await?;
        let existing = existing
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|titles| {
                titles
                    .iter()
                    .find(|title| title[id_name].as_i64() == Some(id))
            });
        if let Some(existing) = existing {
            return Ok(Some(if existing["monitored"] == false {
                format!(
                    "{name} already had it, but isn’t looking for it. Turn on monitoring for it there."
                )
            } else {
                format!("{name} already had it.")
            }));
        }
        title["qualityProfileId"] = json!(self.link.quality_profile_id);
        title["rootFolderPath"] = json!(self.link.root_folder);
        title["monitored"] = json!(true);
        match self.link.kind {
            RequestKind::Movie => {
                title["minimumAvailability"] = json!(self.link.monitor);
                title["addOptions"] =
                    json!({ "monitor": "movieOnly", "searchForMovie": self.link.search_now });
            }
            RequestKind::Series => {
                title["seasonFolder"] = json!(true);
                title["addOptions"] = json!({
                    "monitor": self.link.monitor,
                    "searchForMissingEpisodes": self.link.search_now,
                });
            }
        }
        let answer = self
            .call(own_port, Method::POST, path, &[], Some(&title))
            .await?;
        match answer.status {
            200..=299 if answer.body.is_some() => Ok(None),
            200..=299 => Err(self.stranger()),
            _ => Err(self.refusal(answer)),
        }
    }

    async fn find_movie(&self, own_port: u16, references: &[TitleRef]) -> Answer<Option<Value>> {
        if let Some(id) = value_of(references, "tmdb") {
            let found = self
                .read(own_port, "movie/lookup/tmdb", &[("tmdbId", id.to_string())])
                .await?;
            return Ok(found.filter(|movie| {
                movie["tmdbId"].as_i64().map(|id| id.to_string()).as_deref() == Some(id)
            }));
        }
        let Some(id) = value_of(references, "imdb") else {
            return Ok(None);
        };
        let found = self
            .read(own_port, "movie/lookup", &[("term", format!("imdb:{id}"))])
            .await?;
        Ok(first_with(found, "imdbId", id))
    }

    async fn find_show(&self, own_port: u16, references: &[TitleRef]) -> Answer<Option<Value>> {
        for (namespace, field) in [("tvdb", "tvdbId"), ("tmdb", "tmdbId"), ("imdb", "imdbId")] {
            if let Some(id) = value_of(references, namespace) {
                let found = self
                    .read(
                        own_port,
                        "series/lookup",
                        &[("term", format!("{namespace}:{id}"))],
                    )
                    .await?;
                if let Some(show) = first_with(found, field, id) {
                    return Ok(Some(show));
                }
            }
        }
        Ok(None)
    }
}

fn value_of<'a>(references: &'a [TitleRef], namespace: &str) -> Option<&'a str> {
    references
        .iter()
        .find(|reference| reference.namespace == namespace)
        .map(|reference| reference.value.as_str())
}

/// A search can answer with other titles too, so only the one with this id counts.
fn first_with(found: Option<Value>, field: &str, id: &str) -> Option<Value> {
    let Some(Value::Array(titles)) = found else {
        return None;
    };
    titles.into_iter().find(|title| match &title[field] {
        Value::String(value) => value == id,
        Value::Number(value) => value.to_string() == id,
        _ => false,
    })
}

/// The messages of a refused form, such as "This movie has already been added".
fn reasons(body: Option<&Value>) -> Option<String> {
    let messages = match body? {
        Value::Array(errors) => errors
            .iter()
            .filter_map(|error| error["errorMessage"].as_str())
            .collect(),
        Value::Object(error) => error
            .get("message")
            .and_then(Value::as_str)
            .into_iter()
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let text = messages.join(" ");
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(MAX_ERROR_LENGTH).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_keep_their_url_base_and_lose_the_rest() {
        for (raw, tidy) in [
            ("http://192.168.1.5:7878", "http://192.168.1.5:7878"),
            (" http://192.168.1.5:7878/ ", "http://192.168.1.5:7878"),
            (
                "https://example.com/radarr/?a=b#c",
                "https://example.com/radarr",
            ),
        ] {
            assert_eq!(tidy_address(raw).unwrap(), tidy);
        }
        assert!(tidy_address("192.168.1.5:7878").is_err());
        assert!(tidy_address("http://user:pw@example.com").is_err());
    }

    #[test]
    fn keys_cannot_break_the_header() {
        assert_eq!(tidy_key(" abc123 ").unwrap(), "abc123");
        for bad in ["", "  ", "a b", "a\r\nX: y", "schlüssel"] {
            assert!(tidy_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_title_that_was_asked_for_counts() {
        let found = json!([{"tvdbId": 1, "title": "Other"}, {"tvdbId": 22, "title": "Mine"}]);
        assert_eq!(
            first_with(Some(found.clone()), "tvdbId", "22").unwrap()["title"],
            "Mine"
        );
        assert!(first_with(Some(found), "tvdbId", "2").is_none());
        assert!(first_with(Some(json!({"tvdbId": 2})), "tvdbId", "2").is_none());
    }

    #[test]
    fn refusals_are_read_in_both_forms() {
        assert_eq!(
            reasons(Some(
                &json!([{"propertyName": "Path", "errorMessage": "Folder is missing."}])
            ))
            .unwrap(),
            "Folder is missing."
        );
        assert_eq!(
            reasons(Some(&json!({"message": "NotFound"}))).unwrap(),
            "NotFound"
        );
        assert_eq!(reasons(Some(&json!([]))), None);
        assert_eq!(reasons(None), None);
    }
}
