//! Low-priority, paged hydration. No client account or SMG request is involved.
use super::{TrailerCache, TrailerIdentity, TrailerSource};
use crate::config::AppConfig;
use crate::library::{persistence::StoreLibraryRepository, repository::LibraryRepository};
use anyhow::Result;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::sync::watch;
use volt_model::library::LibraryItemKind;

pub(crate) fn cached_identity(
    config: &AppConfig,
    repo: &dyn LibraryRepository,
    kind: LibraryItemKind,
    id: &str,
    title: String,
    poster: Option<&str>,
) -> Result<TrailerIdentity> {
    let refs = repo.list_external_refs_for_owner(kind, id)?;
    let external = |namespace: &str| {
        refs.iter()
            .find(|r| r.namespace.eq_ignore_ascii_case(namespace))
            .map(|r| r.value.clone())
    };
    let presentation = crate::metadata::artwork_cache::presentation(config, poster);
    let metadata = &presentation["recommendationMetadata"];
    let id_number = |value: &serde_json::Value| {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
    };
    let candidates: Vec<TrailerSource> =
        serde_json::from_value(presentation["trailerCandidates"].clone()).unwrap_or_default();
    Ok(TrailerIdentity {
        kind: kind.as_str().into(),
        title,
        language: crate::trailers::normalize_language(&config.smg_default_language),
        imdb_id: external("imdb").or_else(|| metadata["imdb_id"].as_str().map(str::to_string)),
        tmdb_id: external("tmdb")
            .and_then(|v| v.parse().ok())
            .or_else(|| id_number(&metadata["tmdb_id"])),
        tvdb_id: external("tvdb")
            .and_then(|v| v.parse().ok())
            .or_else(|| id_number(&metadata["tvdb_id"])),
        candidates,
    })
}

struct WarmTitle {
    kind: LibraryItemKind,
    id: String,
    title: String,
    poster: Option<String>,
}
#[derive(Default)]
struct Cursor {
    movies: u32,
    series: u32,
    movies_done: bool,
    series_done: bool,
    pending: VecDeque<WarmTitle>,
    refresh_after: Option<Instant>,
}
impl Cursor {
    fn step(
        &mut self,
        config: &AppConfig,
        repo: &StoreLibraryRepository,
        cache: &TrailerCache,
    ) -> Result<()> {
        if !TrailerCache::background_slot_free() {
            return Ok(());
        }
        if self.refresh_after.is_some_and(|time| time > Instant::now()) {
            return Ok(());
        }
        if self.pending.is_empty() {
            if self.movies_done && self.series_done {
                *self = Self {
                    refresh_after: Some(Instant::now() + Duration::from_secs(60)),
                    ..Self::default()
                };
                return Ok(());
            }
            let roots: Vec<_> = repo
                .list_roots()?
                .into_iter()
                .filter(|r| r.enabled)
                .map(|r| r.id)
                .collect();
            if roots.is_empty() {
                self.refresh_after = Some(Instant::now() + Duration::from_secs(60));
                return Ok(());
            }
            // Interleave bounded pages so a large movie library never starves series.
            let movies = if self.movies_done {
                vec![]
            } else {
                repo.list_movies_page(&roots, 16, self.movies)?
            };
            let series = if self.series_done {
                vec![]
            } else {
                repo.list_series_page(&roots, 16, self.series)?
            };
            self.movies += movies.len() as u32;
            self.series += series.len() as u32;
            self.movies_done |= movies.len() < 16;
            self.series_done |= series.len() < 16;
            let mut movies = movies.into_iter();
            let mut series = series.into_iter();
            loop {
                let movie = movies.next();
                let show = series.next();
                if movie.is_none() && show.is_none() {
                    break;
                }
                if let Some(m) = movie {
                    self.pending.push_back(WarmTitle {
                        kind: LibraryItemKind::Movie,
                        id: m.id.to_string(),
                        title: m.title,
                        poster: m.poster_url,
                    });
                }
                if let Some(m) = show {
                    self.pending.push_back(WarmTitle {
                        kind: LibraryItemKind::Series,
                        id: m.id.to_string(),
                        title: m.title,
                        poster: m.poster_url,
                    });
                }
            }
        }
        for _ in 0..32 {
            let Some(title) = self.pending.pop_front() else {
                break;
            };
            // Recheck presence and the root before starting a queued title: roots may
            // have been disabled or media removed since the page was read.
            let root = match title.kind {
                LibraryItemKind::Movie => repo
                    .get_movie(title.id.parse()?)?
                    .map(|m| m.library_root_id),
                LibraryItemKind::Series => repo
                    .get_series(title.id.parse()?)?
                    .map(|m| m.library_root_id),
                _ => None,
            };
            if !root
                .and_then(|id| repo.get_root(id).ok().flatten())
                .is_some_and(|r| r.enabled)
            {
                continue;
            }
            let identity = cached_identity(
                config,
                repo,
                title.kind,
                &title.id,
                title.title,
                title.poster.as_deref(),
            )?;
            if cache.warm(identity).state == "PREPARING" {
                break;
            }
        }
        Ok(())
    }
}

pub(crate) fn spawn(
    config: AppConfig,
    repo: StoreLibraryRepository,
    mut shutdown: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let cache = TrailerCache::new(&config);
        let mut cursor = Cursor::default();
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            if *shutdown.borrow() {
                break;
            }
            tokio::select! {
                changed = shutdown.changed() => { if changed.is_err() || *shutdown.borrow() { break; } }
                _ = interval.tick() => {
                    let config = config.clone(); let repo = repo.clone(); let cache = cache.clone();
                    match tokio::task::spawn_blocking(move || {
                        if let Err(error) = cursor.step(&config, &repo, &cache) {
                            tracing::warn!(%error, "background trailer hydration will retry");
                            cursor.refresh_after = Some(Instant::now() + Duration::from_secs(60));
                        }
                        cursor
                    }).await {
                        Ok(next) => cursor = next,
                        Err(_) => cursor = Cursor { refresh_after: Some(Instant::now() + Duration::from_secs(60)), ..Cursor::default() },
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, library::commands::AddLibraryRoot};
    #[tokio::test(flavor = "multi_thread")]
    async fn hydration_pages_both_media_types_excludes_disabled_libraries_and_stops() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let config = AppConfig {
            database_path: dir.path().join("volt.sqlite3"),
            search_data_dir: dir.path().join("search"),
            playback_hls_root_dir: dir.path().join("hls"),
            smg_base_url: None,
            ..AppConfig::default()
        };
        let app = App::new(config.clone())?;
        std::fs::create_dir_all(dir.path().join("enabled"))?;
        std::fs::create_dir_all(dir.path().join("disabled"))?;
        let root = app.add_library_root(
            &app.system_actor(),
            AddLibraryRoot {
                name: "Enabled".into(),
                path: dir.path().join("enabled").display().to_string(),
                collection_type: None,
            },
        )?;
        let disabled = app.add_library_root(
            &app.system_actor(),
            AddLibraryRoot {
                name: "Disabled".into(),
                path: dir.path().join("disabled").display().to_string(),
                collection_type: None,
            },
        )?;
        let pool = app.datastore().sqlite_services().unwrap().pool().clone();
        sqlx::query("UPDATE library_roots SET enabled=0 WHERE library_root_id=?")
            .bind(disabled.id.to_string())
            .execute(&pool)
            .await?;
        for library in [root.id, disabled.id] {
            for n in 0..17 {
                let movie = uuid::Uuid::now_v7().to_string();
                let show = uuid::Uuid::now_v7().to_string();
                let season = uuid::Uuid::now_v7().to_string();
                let episode = uuid::Uuid::now_v7().to_string();
                sqlx::query("INSERT INTO movies(movie_id,library_root_id,title,metadata_complete,created_at_ms,updated_at_ms) VALUES (?,?,?,1,1,1)")
                    .bind(&movie).bind(library.to_string()).bind(format!("No provider IDs {n}")).execute(&pool).await?;
                sqlx::query("INSERT INTO series(series_id,library_root_id,title,metadata_complete,created_at_ms,updated_at_ms) VALUES (?,?,?,1,1,1)")
                    .bind(&show).bind(library.to_string()).bind(format!("No provider IDs {n}")).execute(&pool).await?;
                sqlx::query("INSERT INTO seasons(season_id,series_id,season_number,title,created_at_ms,updated_at_ms) VALUES (?,?,1,'Season 1',1,1)")
                    .bind(&season).bind(&show).execute(&pool).await?;
                sqlx::query("INSERT INTO episodes(episode_id,series_id,season_id,title,episode_number,metadata_complete,created_at_ms,updated_at_ms) VALUES (?,?,?,'Episode 1',1,1,1,1)")
                    .bind(&episode).bind(&show).bind(&season).execute(&pool).await?;
                for (kind, owner) in [("movie", movie), ("episode", episode)] {
                    let source = uuid::Uuid::now_v7().to_string();
                    sqlx::query("INSERT INTO media_sources(media_source_id,library_root_id,owner_kind,owner_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES (?,?,?,?,?,?,?,100,1,'available','ready','[]','[]',1,1,1)")
                        .bind(&source).bind(library.to_string()).bind(kind).bind(owner).bind(dir.path().join(&source).display().to_string()).bind(&source).bind(&source).execute(&pool).await?;
                }
            }
        }
        let repo = StoreLibraryRepository::new(app.datastore().datastore());
        let cache = TrailerCache::new(&config);
        let mut cursor = Cursor::default();
        cursor.step(&config, &repo, &cache)?;
        assert_eq!((cursor.movies, cursor.series), (16, 16));
        cursor.step(&config, &repo, &cache)?;
        assert_eq!((cursor.movies, cursor.series), (17, 17));
        assert!(cursor.movies_done && cursor.series_done);
        cursor.step(&config, &repo, &cache)?;
        assert!(cursor.refresh_after.unwrap() > Instant::now());
        assert!(
            !dir.path().join("trailers").exists(),
            "unmatched titles must never contact providers"
        );
        let (_sender, receiver) = watch::channel(true);
        tokio::time::timeout(Duration::from_secs(2), spawn(config, repo, receiver)).await??;
        Ok(())
    }
}
