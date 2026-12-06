use super::*;
use crate::persistence::sql::runtime::StoreDatastore;
use crate::recommendations::{home::*, learning, ranking::Candidate, store::decode};
use std::collections::{BTreeMap, BTreeSet};

impl RecommendationService {
    pub(super) fn json_value(&self, column: &str, field: &str) -> String {
        match self.store.datastore {
            StoreDatastore::Sqlite { .. } => format!("json_extract({column}, '$.{field}')"),
            StoreDatastore::Postgres { .. } => format!("(CAST({column} AS jsonb)->>'{field}')"),
        }
    }
    pub(super) fn anime_filter(&self) -> String {
        match self.store.datastore {
            StoreDatastore::Sqlite { .. } => format!(
                "COALESCE({},0)=1",
                self.json_value("t.data_json", "isAnime")
            ),
            StoreDatastore::Postgres { .. } => format!(
                "COALESCE({},'false')='true'",
                self.json_value("t.data_json", "isAnime")
            ),
        }
    }
    pub(super) fn discovery_kind_filter(&self, kind: DiscoveryKind) -> String {
        let anime = self.anime_filter();
        match kind {
            DiscoveryKind::All => String::new(),
            DiscoveryKind::Movies => format!("AND t.kind='movie' AND NOT ({anime})"),
            DiscoveryKind::Shows => format!("AND t.kind='series' AND NOT ({anime})"),
            DiscoveryKind::Anime => format!("AND ({anime})"),
        }
    }
    pub fn discovery_navigation(&self, libraries: &[String]) -> Result<DiscoveryNavigation> {
        if libraries.is_empty() {
            return Ok(DiscoveryNavigation::default());
        }
        ensure!(libraries.len() <= 256, "too many library scopes");
        let available = self.available_filter();
        let scope = libraries.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
        let anime = self.anime_filter();
        let rows=self.store.read(format!("SELECT t.kind, CASE WHEN {anime} THEN 1 ELSE 0 END AS anime, COUNT(*) AS n FROM recommendation_titles t WHERE t.library_id IN ({scope}) AND {available} GROUP BY t.kind, CASE WHEN {anime} THEN 1 ELSE 0 END"), libraries.iter().map(text).collect())?;
        let mut navigation = DiscoveryNavigation::default();
        for row in rows {
            let n = row.i64("n")?.max(0) as u64;
            if row.i64("anime")? == 1 {
                navigation.anime += n;
            } else if row.text("kind")? == "movie" {
                navigation.movies += n;
            } else {
                navigation.shows += n;
            }
        }
        Ok(navigation)
    }
    pub fn discovery_catalog(
        &self,
        user: &str,
        libraries: &[String],
        kind: DiscoveryKind,
        offset: u64,
    ) -> Result<Value> {
        ensure!(offset <= 1_000_000, "catalogue offset exceeds bounds");
        let now = TimestampMs::now().0;
        let mut page = RecommendationPage {
            request_id: uuid::Uuid::now_v7().to_string(),
            model_version: MODEL_VERSION.into(),
            surface: Surface::ForYou,
            label: "All Titles".into(),
            anchor_title: None,
            confidence: 0.0,
            candidate_count: 0,
            generated_at_ms: now,
            items: vec![],
        };
        if libraries.is_empty() {
            return Ok(json!({"page":page,"hasMore":false}));
        }
        ensure!(libraries.len() <= 256, "too many library scopes");
        let available = self.available_filter();
        let scope = libraries.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
        let anime = self.anime_filter();
        let filter = match kind {
            DiscoveryKind::All => String::new(),
            DiscoveryKind::Movies => format!("AND t.kind='movie' AND NOT ({anime})"),
            DiscoveryKind::Shows => format!("AND t.kind='series' AND NOT ({anime})"),
            DiscoveryKind::Anime => format!("AND ({anime})"),
        };
        let title = self.json_value("t.data_json", "title");
        let mut args: Vec<_> = libraries.iter().map(text).collect();
        args.push(number(offset));
        let rows=self.store.read(format!("SELECT t.data_json FROM recommendation_titles t WHERE t.library_id IN ({scope}) AND {available} {filter} ORDER BY LOWER({title}),t.item_ref LIMIT 49 OFFSET {{}}"),args)?;
        let more = rows.len() > 48;
        for row in rows.into_iter().take(48) {
            let title: TitleFeatures = decode(&row)?;
            if !self.content_filter.allows(title.poster_url.as_deref()) {continue;}
            page.items.push(Recommendation {
                item_ref: title.item_ref,
                title: title.title,
                kind: title.kind,
                library_id: title.library_id,
                poster_url: title.poster_url,
                backdrop_url: title.backdrop_url,
                year: title.year,
                summary: title.summary,
                score: 0.0,
                confidence: 0.0,
                generators: vec!["catalogue".into()],
                signals: BTreeMap::new(),
                reasons: vec!["Available in your library".into()],
                exploration: false,
            });
        }
        page.candidate_count = page.items.len();
        let saved = page.clone();
        let user = user.to_string();
        self.store.transaction("issue_discovery_catalog",move|tx|{let page=saved.clone();let user=user.clone();Box::pin(async move{
            tx.execute("INSERT INTO recommendation_requests(request_id,user_id,created_at_ms,data_json) VALUES ({},{},{},{})",&[text(&page.request_id),text(&user),number(now),sql_json(&page)?]).await?;
            tx.execute("DELETE FROM recommendation_requests WHERE user_id={} AND request_id IN (SELECT request_id FROM recommendation_requests WHERE user_id={} ORDER BY created_at_ms DESC,request_id DESC LIMIT 1000000 OFFSET 100)",&[text(&user),text(&user)]).await?;
            Ok(())
        })})?;
        Ok(json!({"page":page,"hasMore":more}))
    }
    pub fn discovery_home(
        &self,
        user: &str,
        libraries: &[String],
        kind: DiscoveryKind,
        input: RecommendationInput,
    ) -> Result<DiscoveryHome> {
        let now = TimestampMs::now().0;
        if libraries.is_empty() {
            return Ok(DiscoveryHome {
                shelves: vec![],
                eligible_shelves: 0,
                generated_at_ms: now,
            });
        }
        ensure!(libraries.len() <= 256, "too many library scopes");
        let model = self.store.model(None)?;
        let mut profile = self.store.profile(user)?;
        learning::decay_profile(&mut profile, now, &model);
        let metrics = self.metrics(user, &model.version)?;
        let available = self.available_filter();
        let scope = libraries.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
        let anime = self.anime_filter();
        let type_filter = match kind {
            DiscoveryKind::All => String::new(),
            DiscoveryKind::Movies => format!("AND t.kind='movie' AND NOT ({anime})"),
            DiscoveryKind::Shows => format!("AND t.kind='series' AND NOT ({anime})"),
            DiscoveryKind::Anime => format!("AND ({anime})"),
        };
        let mut pool: BTreeMap<String, Candidate> = self
            .candidates(user, libraries, &profile, None, Surface::ForYou)?
            .into_iter()
            .filter(|c| kind.accepts(&c.title))
            .map(|c| (c.title.item_ref.clone(), c))
            .collect();
        // Bounded independent retrieval prevents a 10,000-title library from becoming one giant response.
        // Sample each genre as well, so a large newest-import batch cannot erase other eligible shelves.
        let mut generators = vec![
            (String::new(), "t.added_at_ms DESC", 512u64),
            (String::new(), "t.quality DESC", 512),
            (
                "AND h.item_ref IS NOT NULL".into(),
                "h.last_at_ms DESC",
                512,
            ),
        ];
        let genre_rows=self.store.read(format!("SELECT DISTINCT f.feature FROM recommendation_features f JOIN recommendation_titles t ON t.item_ref=f.item_ref WHERE t.library_id IN ({scope}) AND f.feature LIKE 'genre:%' AND {available} {type_filter} ORDER BY f.feature LIMIT 24"),libraries.iter().map(text).collect())?;
        // Read feature values as bound parameters below; never interpolate metadata into SQL.
        let mut genre_generators = Vec::new();
        for row in genre_rows {
            genre_generators.push(row.text("feature")?);
        }
        for feature in genre_generators {
            generators.push((format!("genre={feature}"), "t.quality DESC", 48));
        }
        // Dedicated sparse-metadata generators keep eligible specialist shelves discoverable.
        for field in ["awardWinner", "miniseries", "ended", "isAnime"] {
            let value = self.json_value("t.data_json", field);
            let predicate = match self.store.datastore {
                StoreDatastore::Sqlite { .. } => format!("COALESCE({value},0)=1"),
                StoreDatastore::Postgres { .. } => format!("COALESCE({value},'false')='true'"),
            };
            generators.push((format!("AND ({predicate})"), "t.quality DESC", 32));
        }
        for (field, predicate) in [
            ("runtimeMs", "BETWEEN 1 AND 5400000".to_string()),
            ("runtimeMs", ">=9000000".to_string()),
            ("episodeCount", "BETWEEN 1 AND 13".to_string()),
            ("episodeCount", ">=50".to_string()),
            (
                "leavingAtMs",
                format!("BETWEEN {} AND {}", now, now + 30 * DAY),
            ),
            (
                "releaseAtMs",
                format!("BETWEEN {} AND {}", now.saturating_sub(365 * DAY), now),
            ),
        ] {
            let value = self.json_value("t.data_json", field);
            generators.push((
                format!("AND CAST(COALESCE({value},'0') AS BIGINT) {predicate}"),
                "t.quality DESC",
                32,
            ));
        }
        let favorite = self.json_value("h.data_json", "favorite");
        let predicate = match self.store.datastore {
            StoreDatastore::Sqlite { .. } => format!("COALESCE({favorite},0)=1"),
            StoreDatastore::Postgres { .. } => format!("COALESCE({favorite},'false')='true'"),
        };
        generators.push((format!("AND {predicate}"), "h.last_at_ms DESC", 48));
        for (filter, order, limit) in generators {
            let mut args = vec![text(user)];
            args.extend(libraries.iter().map(text));
            let filter = if let Some(feature) = filter.strip_prefix("genre=") {
                args.push(text(feature));
                "AND t.item_ref IN (SELECT item_ref FROM recommendation_features WHERE feature={})"
                    .to_string()
            } else {
                filter
            };
            args.push(number(limit));
            for row in self.store.read(format!("SELECT t.data_json,h.data_json AS history_json FROM recommendation_titles t LEFT JOIN recommendation_history h ON h.item_ref=t.item_ref AND h.user_id={{}} WHERE t.library_id IN ({scope}) AND {available} {type_filter} {filter} ORDER BY {order},t.item_ref LIMIT {{}}"),args)? {
                let mut title:TitleFeatures=decode(&row)?; if !self.content_filter.allows(title.poster_url.as_deref()) {continue;} title.available=true;
                let history=row.opt_text("history_json")?.map(|s|serde_json::from_str(&s)).transpose()?.unwrap_or_default();
                pool.entry(title.item_ref.clone()).or_insert(Candidate {title,history,generators:BTreeSet::from(["library_discovery".into()])});
            }
        }
        let completed = self.json_value("h.data_json", "completions");
        let rows=self.store.read(format!("SELECT h.item_ref, SUM(CAST(COALESCE({completed},'0') AS BIGINT)) AS n FROM recommendation_history h JOIN recommendation_titles t ON t.item_ref=h.item_ref WHERE t.library_id IN ({scope}) AND {available} GROUP BY h.item_ref"), libraries.iter().map(text).collect())?;
        let mut popularity = BTreeMap::<String, Popularity>::new();
        for row in rows {
            popularity
                .entry(row.text("item_ref")?)
                .or_default()
                .completed = row.i64("n")?.max(0) as u64;
        }
        let watched = self.json_value("w.data_json", "watchedMs");
        let item = self.json_value("w.data_json", "itemRef");
        let mut args = vec![
            number(now.saturating_sub(7 * DAY)),
            number(now.saturating_sub(7 * DAY)),
        ];
        args.extend(libraries.iter().map(text));
        args.push(number(now.saturating_sub(14 * DAY)));
        let rows=self.store.read(format!("SELECT t.item_ref, SUM(CASE WHEN w.updated_at_ms >= {{}} THEN 1 ELSE 0 END) AS week, SUM(CASE WHEN w.updated_at_ms < {{}} THEN 1 ELSE 0 END) AS previous FROM recommendation_watch w JOIN recommendation_titles t ON t.item_ref={item} WHERE t.library_id IN ({scope}) AND {available} AND w.updated_at_ms >= {{}} AND CAST(COALESCE({watched},'0') AS BIGINT)>=120000 GROUP BY t.item_ref"),args)?;
        for row in rows {
            let entry = popularity.entry(row.text("item_ref")?).or_default();
            entry.week = row.i64("week")?.max(0) as u64;
            entry.previous_week = row.i64("previous")?.max(0) as u64;
        }
        // Actual library leaders must enter the pool even if they are old or poorly rated.
        let mut leaders = BTreeSet::new();
        for metric in [0, 1] {
            let mut entries: Vec<_> = popularity
                .iter()
                .filter(|(_, p)| {
                    if metric == 0 {
                        p.completed > 0
                    } else {
                        p.week > 0
                    }
                })
                .collect();
            entries.sort_by_key(|(id, p)| {
                (
                    std::cmp::Reverse(if metric == 0 { p.completed } else { p.week }),
                    *id,
                )
            });
            leaders.extend(entries.into_iter().take(48).map(|(id, _)| id.clone()));
        }
        if !leaders.is_empty() {
            let refs = leaders.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
            let mut args = vec![text(user)];
            args.extend(libraries.iter().map(text));
            args.extend(leaders.iter().map(text));
            for row in self.store.read(format!("SELECT t.data_json,h.data_json AS history_json FROM recommendation_titles t LEFT JOIN recommendation_history h ON h.item_ref=t.item_ref AND h.user_id={{}} WHERE t.library_id IN ({scope}) AND {available} {type_filter} AND t.item_ref IN ({refs})"),args)? {
                let mut title:TitleFeatures=decode(&row)?; if !self.content_filter.allows(title.poster_url.as_deref()) {continue;} title.available=true;
                let history=row.opt_text("history_json")?.map(|s|serde_json::from_str(&s)).transpose()?.unwrap_or_default();
                pool.entry(title.item_ref.clone()).or_insert(Candidate {title,history,generators:BTreeSet::from(["library_popularity".into()])});
            }
        }
        let page = crate::recommendations::home::plan(
            &pool.into_values().collect::<Vec<_>>(),
            &profile,
            &input,
            &model,
            &metrics,
            &popularity,
            now,
        );
        let pages = page
            .shelves
            .iter()
            .map(|s| s.page.clone())
            .collect::<Vec<_>>();
        let user = user.to_string();
        self.store.transaction("issue_discovery_home",move|tx|{let pages=pages.clone();let user=user.clone();Box::pin(async move{
            for page in pages { tx.execute("INSERT INTO recommendation_requests(request_id,user_id,created_at_ms,data_json) VALUES ({},{},{},{})",&[text(&page.request_id),text(&user),number(now),sql_json(&page)?]).await?; }
            tx.execute("DELETE FROM recommendation_requests WHERE user_id={} AND request_id IN (SELECT request_id FROM recommendation_requests WHERE user_id={} ORDER BY created_at_ms DESC,request_id DESC LIMIT 1000000 OFFSET 100)",&[text(&user),text(&user)]).await?;
            Ok(())
        })})?;
        Ok(page)
    }
}
