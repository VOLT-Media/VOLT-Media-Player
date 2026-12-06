use super::*;
use crate::recommendations::{
    categories::{self, DiscoveryCategory},
    home::DiscoveryKind,
    learning,
    ranking::{self, Candidate},
    store::decode,
};
use std::collections::{BTreeMap, BTreeSet};

impl RecommendationService {
    pub fn discovery_categories(
        &self,
        user: &str,
        libraries: &[String],
        kind: DiscoveryKind,
    ) -> Result<Vec<DiscoveryCategory>> {
        if libraries.is_empty() {
            return Ok(vec![]);
        }
        ensure!(libraries.len() <= 256, "too many library scopes");
        let scope = libraries.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
        let available = self.available_filter();
        let kind = self.discovery_kind_filter(kind);
        let poster = self.json_value("t.data_json", "posterUrl");
        let backdrop = self.json_value("t.data_json", "backdropUrl");
        // Read only a representative image for adults. Restricted accounts
        // verify current local certificates, even if an index refresh is pending.
        // Compact rows avoid decoding full title metadata or ranking every title.
        let representative =
            if self.content_filter.rule.unrestricted() {
                "WHERE rank_in_category=1"
            } else {
                ""
            };
        let sql = format!(
            "WITH eligible AS (SELECT f.feature,{poster} AS poster_url,{backdrop} AS backdrop_url,ROW_NUMBER() OVER (PARTITION BY f.feature ORDER BY t.quality DESC,t.item_ref) AS rank_in_category FROM recommendation_features f JOIN recommendation_titles t ON t.item_ref=f.item_ref WHERE f.feature LIKE 'category:%' AND t.library_id IN ({scope}) AND {available} {kind}) SELECT feature,poster_url,backdrop_url FROM eligible {representative} ORDER BY feature,rank_in_category"
        );
        let mut categories = BTreeMap::new();
        for row in self.store.read(sql, libraries.iter().map(text).collect())? {
            let feature = row.text("feature")?;
            let Some(id) = feature.strip_prefix("category:") else {
                continue;
            };
            let Some(label) = categories::label(id) else {
                continue;
            };
            if categories.contains_key(id)
                || !self
                    .content_filter
                    .allows(row.opt_text("poster_url")?.as_deref())
            {
                continue;
            }
            categories.insert(
                id.to_owned(),
                DiscoveryCategory {
                    id: id.into(),
                    label: label.into(),
                    backdrop_url: row.opt_text("backdrop_url")?,
                },
            );
        }
        let mut categories: Vec<_> = categories.into_values().collect();
        let mut profile = self.store.profile(user)?;
        learning::decay_profile(&mut profile, TimestampMs::now().0, &self.store.model(None)?);
        // Category order uses the same stored preference dimensions; no client
        // preference model and no second score added to title recommendations.
        let mut affinities = BTreeMap::<String, f64>::new();
        for (feature, score) in profile.long_term.iter().chain(&profile.recent) {
            let title = TitleFeatures {
                features: BTreeMap::from([(feature.clone(), 1.0)]),
                ..Default::default()
            };
            for id in categories::assigned(&title) {
                *affinities.entry(id.into()).or_default() += score;
            }
        }
        let affinity = |id: &str| affinities.get(id).copied().unwrap_or_default();
        categories.sort_by(|a, b| {
            affinity(&b.id)
                .total_cmp(&affinity(&a.id))
                .then(a.label.cmp(&b.label))
        });
        Ok(categories)
    }

    pub fn discovery_category(
        &self,
        user: &str,
        libraries: &[String],
        kind: DiscoveryKind,
        category_id: &str,
        mut input: RecommendationInput,
    ) -> Result<RecommendationPage> {
        let label =
            categories::label(category_id).ok_or_else(|| anyhow::anyhow!("unknown category"))?;
        ensure!(libraries.len() <= 256, "too many library scopes");
        let now = TimestampMs::now().0;
        let model = self.store.model(None)?;
        let mut profile = self.store.profile(user)?;
        learning::decay_profile(&mut profile, now, &model);
        let metrics = self.metrics(user, &model.version)?;
        let mut pool = BTreeMap::<String, Candidate>::new();
        if !libraries.is_empty() {
            let scope = libraries.iter().map(|_| "{}").collect::<Vec<_>>().join(",");
            let available = self.available_filter();
            let kind_filter = self.discovery_kind_filter(kind);
            let mut generators = vec![
                ("category_quality", "t.quality DESC", 192, None),
                ("category_recent", "t.added_at_ms DESC", 96, None),
                ("category_discovery", "t.added_at_ms ASC", 64, None),
            ];
            let mut affinities: Vec<_> = profile
                .recent
                .iter()
                .chain(&profile.long_term)
                .filter(|(_, score)| **score > 0.0)
                .collect();
            affinities.sort_by(|a, b| b.1.total_cmp(a.1).then(a.0.cmp(b.0)));
            for (feature, _) in affinities.into_iter().take(8) {
                generators.push(("category_affinity", "t.quality DESC", 32, Some(feature)));
            }
            for (generator, order, limit, feature) in generators {
                let mut args = vec![text(user)];
                args.extend(libraries.iter().map(text));
                args.push(text(format!("category:{category_id}")));
                let feature_filter = if let Some(feature) = feature {
                    args.push(text(feature));
                    "AND EXISTS (SELECT 1 FROM recommendation_features pf WHERE pf.item_ref=t.item_ref AND pf.feature={})"
                } else {
                    ""
                };
                let sql = format!(
                    "SELECT t.data_json,h.data_json AS history_json FROM recommendation_titles t LEFT JOIN recommendation_history h ON h.item_ref=t.item_ref AND h.user_id={{}} WHERE t.library_id IN ({scope}) AND {available} {kind_filter} AND EXISTS (SELECT 1 FROM recommendation_features cf WHERE cf.item_ref=t.item_ref AND cf.feature={{}}) {feature_filter} ORDER BY {order},t.item_ref LIMIT {limit}"
                );
                for row in self.store.read(sql, args)? {
                    let mut title: TitleFeatures = decode(&row)?;
                    if !self.content_filter.allows(title.poster_url.as_deref())
                        || !kind.accepts(&title)
                        || !categories::assigned(&title).contains(category_id)
                    {
                        continue;
                    }
                    title.available = true;
                    let history = row
                        .opt_text("history_json")?
                        .map(|s| serde_json::from_str(&s))
                        .transpose()?
                        .unwrap_or_default();
                    if pool.len() >= MAX_CANDIDATES && !pool.contains_key(&title.item_ref) {
                        continue;
                    }
                    pool.entry(title.item_ref.clone())
                        .or_insert(Candidate {
                            title,
                            history,
                            generators: BTreeSet::new(),
                        })
                        .generators
                        .insert(generator.into());
                }
            }
        }
        input.surface = Surface::ForYou;
        input.anchor_ref = None;
        input.limit = Some(24);
        let candidates: Vec<_> = pool.into_values().collect();
        let items = ranking::rank(&candidates, &profile, &input, None, &model, &metrics, now);
        let page = RecommendationPage {
            request_id: uuid::Uuid::now_v7().to_string(),
            model_version: model.version,
            surface: Surface::ForYou,
            label: format!("{label}, picked for you"),
            anchor_title: None,
            confidence: profile.confidence(),
            candidate_count: candidates.len(),
            generated_at_ms: now,
            items,
        };
        let saved = page.clone();
        let user = user.to_string();
        self.store.transaction("issue_discovery_category", move |tx| { let page=saved.clone(); let user=user.clone(); Box::pin(async move {
            tx.execute("INSERT INTO recommendation_requests(request_id,user_id,created_at_ms,data_json) VALUES ({},{},{},{})", &[text(&page.request_id),text(&user),number(now),sql_json(&page)?]).await?;
            tx.execute("DELETE FROM recommendation_requests WHERE user_id={} AND request_id IN (SELECT request_id FROM recommendation_requests WHERE user_id={} ORDER BY created_at_ms DESC,request_id DESC LIMIT 1000000 OFFSET 100)", &[text(&user),text(&user)]).await?;
            Ok(())
        }) })?;
        Ok(page)
    }
}
