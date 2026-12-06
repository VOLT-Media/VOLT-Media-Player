use super::*;
use crate::recommendations::{
    features,
    store::{json as sql_json, number, text},
};
use anyhow::Result;
use serde_json::json;

/// Shared by every candidate path; availability is checked against authoritative sources.
// Nested existence checks keep the series lookup on its series_id index. A join here
// can make SQLite scan every episode source once per candidate in a mixed catalogue.
pub(super) const AVAILABLE: &str = "((t.kind = 'movie' AND EXISTS (SELECT 1 FROM media_sources ms WHERE ms.owner_kind = 'movie' AND ms.owner_id = substr(t.item_ref,7) AND ms.availability_status = 'available')) OR (t.kind = 'series' AND EXISTS (SELECT 1 FROM episodes e WHERE e.series_id = substr(t.item_ref,8) AND EXISTS (SELECT 1 FROM media_sources ms WHERE ms.owner_kind = 'episode' AND ms.owner_id = e.episode_id AND ms.availability_status = 'available'))))";

impl RecommendationService {
    pub(super) fn index_library_batch(&self, limit: u64) -> Result<usize> {
        self.index_catalog_batch(limit, None)
    }
    pub(super) fn index_catalog_batch(&self, limit: u64, item: Option<&str>) -> Result<usize> {
        let mut indexed = 0;
        for (table, id, kind, year, studio, country) in [
            (
                "movies",
                "movie_id",
                "movie",
                "release_year",
                "studio",
                "NULL",
            ),
            (
                "series",
                "series_id",
                "series",
                "year",
                "network",
                "m.country",
            ),
        ] {
            let filter = if item.is_some() {
                format!(" AND '{kind}:' || m.{id} = {{}} ")
            } else {
                String::new()
            };
            let mut args = Vec::new();
            if let Some(item) = item {
                args.push(text(item));
            }
            args.push(number(limit));
            let source_updated = if kind == "series" {
                "CASE WHEN (SELECT MAX(e.updated_at_ms) FROM episodes e WHERE e.series_id=m.series_id)>m.updated_at_ms THEN (SELECT MAX(e.updated_at_ms) FROM episodes e WHERE e.series_id=m.series_id) ELSE m.updated_at_ms END"
            } else { "m.updated_at_ms" };
            let rows=self.store.read(format!("SELECT m.{id} AS id,m.library_root_id,m.title,m.summary,m.{year} AS year,m.runtime_ms,m.poster_url,m.{studio} AS studio,m.language,{country} AS country,m.created_at_ms,{source_updated} AS updated_at_ms FROM {table} m LEFT JOIN recommendation_titles t ON t.item_ref = '{kind}:' || m.{id} WHERE (t.item_ref IS NULL OR t.source_updated_at_ms < {source_updated} OR t.data_json NOT LIKE '%\"shelfVersion\":2%') {filter} ORDER BY {source_updated},m.{id} LIMIT {{}}"),args)?;
            for row in rows {
                let poster = row.opt_text("poster_url")?;
                let cached =
                    crate::metadata::artwork_cache::presentation(&self.config, poster.as_deref());
                let mut raw = if cached["recommendationMetadata"].is_object() {
                    cached["recommendationMetadata"].clone()
                } else {
                    json!({})
                };
                for (key, value) in [
                    ("studio", json!(row.opt_text("studio")?)),
                    ("country", json!(row.opt_text("country")?)),
                    ("language", json!(row.opt_text("language")?)),
                    ("overview", json!(row.opt_text("summary")?)),
                ] {
                    if raw[key].is_null() {
                        raw[key] = value;
                    }
                }
                for key in ["genres", "combinedRating", "officialRating"] {
                    if raw[key].is_null() {
                        raw[key] = cached[key].clone();
                    }
                }
                let id = row.text("id")?;
                if kind == "movie" && raw["genres"].as_array().is_none_or(Vec::is_empty) {
                    raw["genres"]=json!(self.store.read("SELECT genre FROM movie_genres WHERE movie_id = {} ORDER BY position_index",vec![text(&id)])?.iter().map(|r|r.text("genre")).collect::<Result<Vec<_>>>()?);
                }
                let title = TitleFeatures {
                    item_ref: format!("{kind}:{id}"),
                    library_id: row.text("library_root_id")?,
                    title: row.text("title")?,
                    kind: kind.into(),
                    year: row.opt_i64("year")?.map(|y| y as i32),
                    runtime_ms: row.opt_i64("runtime_ms")?.map(|r| r.max(0) as u64),
                    poster_url: poster.clone(),
                    backdrop_url: crate::metadata::artwork_cache::background_url(poster.as_deref()),
                    summary: row.opt_text("summary")?,
                    available: true,
                    previously_available: true,
                    added_at_ms: row.i64("created_at_ms")?.max(0) as u64,
                    updated_at_ms: row.i64("updated_at_ms")?.max(0) as u64,
                    ..Default::default()
                };
                let mut title = features::enrich(title, &raw);
                if kind == "series" {
                    let counts = self.store.read("SELECT COUNT(*) AS n,MAX(e.created_at_ms) AS latest FROM episodes e WHERE e.series_id={} AND EXISTS (SELECT 1 FROM media_sources ms WHERE ms.owner_kind='episode' AND ms.owner_id=e.episode_id AND ms.availability_status='available')",vec![text(&id)])?;
                    title.available_episode_count = counts[0].i64("n")?.max(0) as u64;
                    title.latest_episode_at_ms = counts[0].opt_i64("latest")?.map(|v|v.max(0) as u64);
                }
                self.index_title(title)?;
                indexed += 1;
            }
        }
        Ok(indexed)
    }
    /// Reusable ingestion seam for metadata batches. No request-time SMG access.
    pub fn index_title(&self, title: TitleFeatures) -> Result<()> {
        ensure!(
            title.features.len() <= MAX_FEATURES
                && title.title.len() <= 1024
                && title.item_ref.len() <= 128,
            "recommendation title exceeds bounds"
        );
        ensure!(
            title
                .features
                .iter()
                .all(|(k, v)| k.len() <= 256 && v.is_finite() && (0.0..=1.0).contains(v))
                && title.quality.is_finite()
                && title.confidence.is_finite(),
            "invalid metadata feature numbers"
        );
        ensure!(
            title.embedding.len() <= 512
                && title
                    .embedding
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= 1_000_000.0)
                && title.related.len() <= 32
                && title.related.iter().all(|id| id.len() <= 128)
                && title.popularity.is_finite(),
            "invalid metadata relationship bounds"
        );
        self.store.transaction("index_recommendation_title",move|tx| {let title=title.clone();Box::pin(async move {
            tx.execute("INSERT INTO recommendation_titles(item_ref,library_id,kind,source_updated_at_ms,added_at_ms,quality,data_json) VALUES ({},{},{},{},{},{},{}) ON CONFLICT(item_ref) DO UPDATE SET library_id=excluded.library_id,kind=excluded.kind,source_updated_at_ms=excluded.source_updated_at_ms,added_at_ms=excluded.added_at_ms,quality=excluded.quality,data_json=excluded.data_json",&[text(&title.item_ref),text(&title.library_id),text(&title.kind),number(title.updated_at_ms),number(title.added_at_ms),SqlArg::F64(title.quality),sql_json(&title)?]).await?;
            tx.execute("DELETE FROM recommendation_features WHERE item_ref = {}",&[text(&title.item_ref)]).await?;
            // A separate index projection keeps category aliases out of learned
            // title features, avoiding double-counted genre signals.
            for category in crate::recommendations::categories::assigned(&title) {
                tx.execute("INSERT INTO recommendation_features(feature,item_ref,weight) VALUES ({},{},0)",&[text(format!("category:{category}")),text(&title.item_ref)]).await?;
            }
            for (feature,weight) in &title.features {tx.execute("INSERT INTO recommendation_features(feature,item_ref,weight) VALUES ({},{},{})",&[text(feature),text(&title.item_ref),SqlArg::F64(*weight)]).await?;}
            Ok(())
        })})
    }
}
