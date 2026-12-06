use super::*;
use crate::recommendations::{
    learning,
    ranking::{self, Candidate},
    store::decode,
};
use std::collections::{BTreeMap, BTreeSet};

impl RecommendationService {
    pub fn recommend(
        &self,
        user: &str,
        libraries: &[String],
        input: RecommendationInput,
    ) -> Result<RecommendationPage> {
        self.recommend_internal(user, libraries, input, true)
    }
    fn recommend_internal(
        &self,
        user: &str,
        libraries: &[String],
        input: RecommendationInput,
        persist: bool,
    ) -> Result<RecommendationPage> {
        ensure!(
            input.limit.is_none_or(|n| n > 0 && n <= 50),
            "recommendation limit must be between 1 and 50"
        );
        ensure!(
            input.device.as_ref().is_none_or(|s| s.len() <= 40),
            "invalid device context"
        );
        let now = TimestampMs::now().0;
        let model = self.store.model(input.model_version.as_deref())?;
        let mut profile = self.store.profile(user)?;
        learning::decay_profile(&mut profile, now, &model);
        let anchor = input
            .anchor_ref
            .as_deref()
            .map(|id| self.store.title(id))
            .transpose()?
            .flatten()
            .filter(|t| libraries.contains(&t.library_id) && self.content_filter.allows(t.poster_url.as_deref()));
        ensure!(
            input.anchor_ref.is_none() || anchor.is_some(),
            "recommendation anchor is not accessible"
        );
        ensure!(
            input.surface != Surface::BecauseYouWatched || anchor.is_some(),
            "an anchor title is required"
        );
        let metrics = self.metrics(user, &model.version)?;
        let candidates =
            self.candidates(user, libraries, &profile, anchor.as_ref(), input.surface)?;
        let items = ranking::rank(
            &candidates,
            &profile,
            &input,
            anchor.as_ref(),
            &model,
            &metrics,
            now,
        );
        let mut page = RecommendationPage {
            request_id: uuid::Uuid::now_v7().to_string(),
            model_version: model.version,
            surface: input.surface,
            label: input.surface.label().into(),
            anchor_title: anchor.as_ref().map(|t| t.title.clone()),
            confidence: profile.confidence(),
            candidate_count: candidates.len(),
            generated_at_ms: now,
            items,
        };
        if input.surface == Surface::BecauseYouWatched {
            let h = anchor
                .as_ref()
                .map(|t| self.history(user, &t.item_ref))
                .transpose()?
                .unwrap_or_default();
            if h.best_completion < 0.5 {
                page.label = "More Like This".into();
            } else if let Some(title) = &page.anchor_title {
                page.label = format!("Because You Watched {title}");
            }
        }
        if persist {
            let user = user.to_string();
            let saved = page.clone();
            self.store.transaction("issue_recommendations",move|tx| {let user=user.clone();let saved=saved.clone();Box::pin(async move {
                tx.execute("INSERT INTO recommendation_requests(request_id,user_id,created_at_ms,data_json) VALUES ({},{},{},{})",&[text(&saved.request_id),text(&user),number(now),sql_json(&saved)?]).await?;
                // Bound immediately, including when a client reloads faster than maintenance runs.
                tx.execute("DELETE FROM recommendation_requests WHERE user_id={} AND request_id IN (SELECT request_id FROM recommendation_requests WHERE user_id={} ORDER BY created_at_ms DESC,request_id DESC LIMIT 1000000 OFFSET 100)",&[text(&user),text(&user)]).await?;
                Ok(())
            })})?;
        }
        Ok(page)
    }
    pub(super) fn candidates(
        &self,
        user: &str,
        libraries: &[String],
        profile: &PreferenceProfile,
        anchor: Option<&TitleFeatures>,
        surface: Surface,
    ) -> Result<Vec<Candidate>> {
        if libraries.is_empty() {
            return Ok(Vec::new());
        }
        ensure!(
            libraries.len() <= 256,
            "too many recommendation library scopes"
        );
        let available = self.available_filter();
        let scope = libraries.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
        let mut candidates = BTreeMap::<String, Candidate>::new();
        let kind = match surface {
            Surface::Movies => " AND t.kind='movie'",
            Surface::Shows => " AND t.kind='series'",
            _ => "",
        };
        let mut collect = |generator: &str,
                           filter: &str,
                           extra: Vec<SqlArg>,
                           order: &str,
                           limit: usize|
         -> Result<()> {
            if candidates.len() >= MAX_CANDIDATES {
                return Ok(());
            }
            let sql = format!(
                "SELECT t.data_json,h.data_json AS history_json FROM recommendation_titles t LEFT JOIN recommendation_history h ON h.item_ref=t.item_ref AND h.user_id={{}} WHERE t.library_id IN ({scope}) AND {available}{kind} {filter} ORDER BY {order},t.item_ref LIMIT {{}}"
            );
            let mut args = vec![text(user)];
            args.extend(libraries.iter().map(text));
            args.extend(extra);
            args.push(number(limit as u64));
            for row in self.store.read(sql, args)? {
                let mut title: TitleFeatures = decode(&row)?;
                if !self.content_filter.allows(title.poster_url.as_deref()) { continue; }
                title.available = true;
                let history: TitleHistory = row
                    .opt_text("history_json")?
                    .map(|s| serde_json::from_str(&s))
                    .transpose()?
                    .unwrap_or_default();
                if !candidates.contains_key(&title.item_ref) && candidates.len() >= MAX_CANDIDATES {
                    break;
                }
                candidates
                    .entry(title.item_ref.clone())
                    .or_insert_with(|| Candidate {
                        title,
                        generators: BTreeSet::new(),
                        history,
                    })
                    .generators
                    .insert(generator.into());
            }
            Ok(())
        };
        // Independent bounded generators share an inverted index, never the complete SMG payload.
        for (source, vector) in [
            ("recent_interest", &profile.recent),
            ("long_term", &profile.long_term),
        ] {
            let mut features: Vec<_> = vector.iter().filter(|(_, v)| **v > 0.0).collect();
            features.sort_by(|a, b| b.1.total_cmp(a.1));
            for (feature, _) in features.into_iter().take(8) {
                collect(
                    source,
                    "AND t.item_ref IN (SELECT item_ref FROM recommendation_features WHERE feature={})",
                    vec![text(feature)],
                    "t.quality DESC",
                    20,
                )?;
            }
        }
        if let Some(anchor) = anchor {
            if !anchor.related.is_empty() {
                let references = anchor.related.iter().take(32).map(text).collect::<Vec<_>>();
                let placeholders = references
                    .iter()
                    .map(|_| "{}")
                    .collect::<Vec<_>>()
                    .join(",");
                collect(
                    "metadata_relationship",
                    &format!("AND t.item_ref IN ({placeholders})"),
                    references,
                    "t.quality DESC",
                    32,
                )?;
            }
            let mut features: Vec<_> = anchor
                .features
                .iter()
                .filter(|(key, _)| {
                    !key.starts_with("type:")
                        && !key.starts_with("runtime:")
                        && !key.starts_with("era:")
                })
                .collect();
            features.sort_by(|a, b| b.1.total_cmp(a.1).then(a.0.cmp(b.0)));
            for (feature, _) in features.into_iter().take(8) {
                collect(
                    "anchor_similarity",
                    "AND t.item_ref IN (SELECT item_ref FROM recommendation_features WHERE feature={})",
                    vec![text(feature)],
                    "t.quality DESC",
                    16,
                )?;
            }
        }
        collect(
            "rediscovery",
            "AND h.item_ref IS NOT NULL",
            vec![],
            "h.last_at_ms ASC",
            32,
        )?;
        collect("new_in_library", "", vec![], "t.added_at_ms DESC", 48)?;
        collect("quality", "", vec![], "t.quality DESC", 48)?;
        collect("library_discovery", "", vec![], "t.added_at_ms ASC", 32)?;
        Ok(candidates.into_values().collect())
    }
    fn history(&self, user: &str, item: &str) -> Result<TitleHistory> {
        self.store
            .read(
                "SELECT data_json FROM recommendation_history WHERE user_id={} AND item_ref={}",
                vec![text(user), text(item)],
            )?
            .first()
            .map(decode)
            .transpose()
            .map(Option::unwrap_or_default)
    }
    pub fn metrics(&self, user: &str, version: &str) -> Result<Metrics> {
        let mut metrics = Metrics::default();
        for row in self.store.read("SELECT data_json FROM recommendation_metrics WHERE user_id={} AND model_version={} AND day_number >= {} ORDER BY day_number DESC LIMIT 90",vec![text(user),text(version),number(TimestampMs::now().0/DAY-90)])? {
            let day:Metrics=decode(&row)?;
            metrics.impressions+=day.impressions;metrics.clicks+=day.clicks;metrics.plays+=day.plays;metrics.completions+=day.completions;metrics.rewatches+=day.rewatches;metrics.ignored+=day.ignored;metrics.novel_plays+=day.novel_plays;metrics.watch_fraction_sum+=day.watch_fraction_sum;
            for (key,(success,trials)) in day.generator_success {let value=metrics.generator_success.entry(key).or_default();value.0+=success;value.1+=trials;}
        }
        Ok(metrics)
    }
    pub fn diagnostics(&self, user: &str, libraries: &[String]) -> Result<Value> {
        let model = self.store.model(None)?;
        let mut profile = self.store.profile(user)?;
        learning::decay_profile(&mut profile, TimestampMs::now().0, &model);
        let metrics = self.metrics(user, &model.version)?;
        let shown=self.store.read("SELECT data_json FROM recommendation_requests WHERE user_id={} ORDER BY created_at_ms DESC LIMIT 10",vec![text(user)])?.iter().map(decode::<RecommendationPage>).collect::<Result<Vec<_>>>()?;
        let shown: Vec<_> = shown
            .into_iter()
            .map(|mut page| {
                page.items.retain(|i| libraries.contains(&i.library_id) && self.content_filter.allows(i.poster_url.as_deref()));
                // A historical explanation must not retain the name of a now-restricted anchor.
                if page.anchor_title.is_some() {
                    page.anchor_title = None;
                    page.label = page.surface.label().into();
                }
                page
            })
            .collect();
        let available = self.available_filter();
        let scope = libraries.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
        let (catalogue, exposed) = if libraries.is_empty() {
            (0, 0)
        } else {
            let args: Vec<_> = libraries.iter().map(text).collect();
            let total=self.store.read(format!("SELECT COUNT(*) AS n FROM recommendation_titles t WHERE t.library_id IN ({scope}) AND {available}"),args.clone())?.remove(0).i64("n")?;
            let mut exposed_args = vec![text(user)];
            exposed_args.extend(args);
            let exposed=self.store.read(format!("SELECT COUNT(DISTINCT t.item_ref) AS n FROM recommendation_titles t JOIN recommendation_outcomes o ON o.item_ref=t.item_ref AND o.user_id={{}} WHERE t.library_id IN ({scope}) AND {available}"),exposed_args)?.remove(0).i64("n")?;
            (total, exposed)
        };
        let mut distances = Vec::new();
        for page in &shown {
            let titles = page
                .items
                .iter()
                .filter_map(|i| self.store.title(&i.item_ref).transpose())
                .collect::<Result<Vec<_>>>()?;
            for (index, a) in titles.iter().enumerate() {
                for b in titles.iter().skip(index + 1) {
                    distances.push(1.0 - crate::recommendations::features::similarity(a, b));
                }
            }
        }
        let diversity = distances.iter().sum::<f64>() / distances.len().max(1) as f64;
        Ok(
            json!({"profile":profile,"model":model,"metrics":metrics,"clickRate":metrics.clicks as f64/metrics.impressions.max(1) as f64,"playbackConversion":metrics.plays as f64/metrics.impressions.max(1) as f64,"completionRate":metrics.completions as f64/metrics.plays.max(1) as f64,"averageWatchPercentage":100.0*metrics.watch_fraction_sum/metrics.plays.max(1) as f64,"recentRequests":shown,"catalogueCoverage":exposed as f64/catalogue.max(1) as f64,"availableCatalogueSize":catalogue,"recentListDiversity":diversity,"novelTitleDiscoveryRate":metrics.novel_plays as f64/metrics.plays.max(1) as f64,"rawRetentionDays":90,"rawEventCapPerUser":20000}),
        )
    }
    pub fn compare(
        &self,
        user: &str,
        libraries: &[String],
        left: &str,
        right: &str,
    ) -> Result<Value> {
        let a = self.recommend_internal(
            user,
            libraries,
            RecommendationInput {
                model_version: Some(left.into()),
                ..Default::default()
            },
            false,
        )?;
        let b = self.recommend_internal(
            user,
            libraries,
            RecommendationInput {
                model_version: Some(right.into()),
                ..Default::default()
            },
            false,
        )?;
        let overlap = a
            .items
            .iter()
            .filter(|a| b.items.iter().any(|b| a.item_ref == b.item_ref))
            .count();
        Ok(
            json!({"left":a,"right":b,"overlap":overlap,"preferenceDataUnchanged":true,"leftMetrics":self.metrics(user,left)?,"rightMetrics":self.metrics(user,right)?}),
        )
    }
}
