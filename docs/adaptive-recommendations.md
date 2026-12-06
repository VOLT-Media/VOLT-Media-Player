# Adaptive recommendations

All recommendation state lives in Volt's server database. The browser and native app request ranked shelves and send lightweight observations. They do not persist a preference profile, candidate index, scoring model, recommendation history, or training data. No viewing behaviour is sent to SMG or an analytics vendor.

## Data flow

1. Existing background SMG hydration saves the returned metadata in the local presentation cache. The recommendation job reads that cache and Volt's library tables. Browsing recommendations never calls SMG.
2. `recommendations.learn` runs through the existing job scheduler every 15 seconds. It incrementally indexes changed movies and series, consumes up to 512 canonical events, attributes outcomes, and expires ignored impressions. Missing indexed titles encountered in the event stream are indexed individually so initial catalogue processing does not discard their watch evidence.
3. Normalized metadata has separate genre, theme, keyword, cast, director, writer, studio, franchise, language, country, age, era, runtime, type, and lexical plot features. Supplied embeddings and explicit relationships contribute to similarity. Missing fields reduce confidence. The gateway's current response determines which dimensions exist; Volt does not invent missing cast, themes, or embeddings.
4. The existing durable event spine supplies authoritative playback and personal-list/rating events. Clients can only submit search, navigation, open/browse, impression, and click observations. The server supplies identity, authentication-session identity, and time, and validates issued recommendation positions.
5. Persistent profiles retain long-term, recent, time/device-context, and up to eight separate session vectors. Recent interests decay faster than long-term preferences. Session intent has a two-hour half-life. Search terms influence recent/session intent rather than becoming invented genre labels.
6. Indexed, bounded candidate generators retrieve recent-interest, long-term, anchor-related, rediscovery, new-library, high-quality, and library-discovery candidates. The pool is capped at 512; requests return at most 50. Every path checks the user's enabled library scope and current authoritative media availability.
7. Versioned ranking combines affinities, context, similarity, quality, popularity, freshness, novelty, seen/abandonment/exposure penalties, and observed generator outcomes. Diversity reranking and controlled exploration reduce repetition. Each result contains its generators, exact score contributions, confidence, and evidence-based explanations.

## Playback and feedback

Playback evidence uses the union of watched time intervals. Seeking to the credits, replaying the same interval, paused time, stale progress, and implausible position jumps do not inflate completion. Completion requires 90% observed coverage with a known runtime. A new session can resume incomplete coverage within 30 days without counting as a rewatch. Distinct episode identifiers prevent one episode's coverage being reused for another.

Per-title history retains plays, completions, partial coverage, favorites, rating, repeated abandonment, impressions/ignores, and completed episode references. Profiles also retain episode gaps, consecutive episodes, series returns, and the last completed title. Continue Watching and Next Up remain driven by Volt's existing authoritative playback state.

An impression requires sustained on-screen visibility in the clients. A validated click also establishes exposure, handling network arrival races. Impression and outcome identities are unique per user, issued request, and title. Playback is attributed to a recent exposure, preferring a click. Completion outcomes calibrate candidate-generator scores; failures can lower those scores. Repeated ignores penalize a title's future exposure without turning a single ignored card into negative genre evidence.

## Surfaces

The web and native home screens expose For You, Recent Interests, Rediscover, Hidden Gems, Familiar Favourites, Something Different, Recommended Movies, and Recommended Shows. Expanded title panels use the same server service for More Like This / Because You Watched. “Because You Watched” is only used when there is supporting watch coverage. Each recommendation has a “Why this title?” explanation.

## Persistence and bounds

Migration `0034_adaptive_recommendations` follows the existing SQLite/PostgreSQL migration manifest. It adds derived title/features, profiles, title history, session coverage, observations, issued requests, outcomes, daily metrics, immutable model versions, and processing checkpoints.

- Raw observations, session coverage, and outcomes expire after 90 days. Issued requests expire after two hours; daily aggregate metrics after 730 days.
- Hourly retention also limits each user to 20,000 observations, 5,000 session records, 5,000 title histories, and 25,000 outcomes. These are maintenance caps, not a guarantee that a table never temporarily exceeds its cap between runs.
- Issued requests are capped immediately at 100 per user. Client batches accept at most 50 observations and are rate-limited to 600 observations per minute, including recent authoritative observations.
- Metadata features are capped at 192 per title, vectors at 1,024 features, context buckets at 24, session vectors at eight, and watch-coverage ranges at 128.
- Retry IDs and database transactions protect against duplicate learning. A durable cursor supports process restarts; deleted accounts cannot block event replay. User-owned rows cascade on account deletion.

## Debugging and evaluation

These GraphQL operations use the signed-in user's scope. No user ID is accepted from the client.

```graphql
query {
  recommendations(input: {surface: "for_you", limit: 12})
  recommendationInsights
}
```

`recommendationInsights` returns decayed preferences, model weights, recent ranked requests, generator outcomes, impression/click/play/completion counts, conversion rates, average watched percentage, novel discovery rate, available-catalogue coverage, and recent-list diversity. Detailed ranking responses contain the score decomposition. Diagnostics are deliberately more expensive than normal shelf queries.

Administrators can register an immutable scoring version, compare it without changing preferences, and activate or roll it back:

```graphql
mutation {
  registerRecommendationModel(model: {version: "quality-trial-v1", quality: 0.2})
}
query {
  compareRecommendationModels(left: "adaptive-v1", right: "quality-trial-v1")
}
mutation {
  activateRecommendationModel(version: "quality-trial-v1")
}
```

Omitted weights inherit the baseline defaults; unknown fields and invalid weights are rejected. `adaptive-v1` is immutable and can be reactivated. Online metrics are stored by model version.

`evaluateRecommendations(cutoffAtMs: ..., versions: ["adaptive-v1", "quality-trial-v1"])` replays retained behaviour chronologically and reports held-out completion precision, recall, NDCG, and candidate coverage. The cutoff must be within the retained 89-day evaluation window. Held-out outcomes never enter the training profile. This is an observational evaluation using current catalogue metadata and availability, not a randomized experiment or proof of causality. Its coverage denominator is the candidate pool; online diagnostics separately report available-catalogue coverage.

## Verification

Run the dedicated backend tests and explicit 50,000-title benchmark:

```powershell
cargo test -p volt-server-core --lib recommendations -- --include-ignored --nocapture
cargo test -p volt-server-api --test adaptive_recommendations
```

The tests cover sparse/malformed metadata, separate users and sessions, confidence/decay, seek and pause abuse, resumed coverage, concurrent retries, recommendation position forgery, unavailable content, retention, bounded storage, click/impression races, outcome learning, model rollback, chronological holdout, and large-catalogue retrieval.

For the persistent 10,000-title acceptance experiment, run:

```powershell
cargo test -p volt-server-core --lib simulated_10000_titles_expected_versus_actual -- --ignored --nocapture
```

Each run creates its own migrated SQLite database beneath `.tmp/recommendation-simulation/<run-id>/`. The fixture contains 5,000 movies, 5,000 series, playable episode/source indexes, ten metadata clusters, and unavailable/private-library/sparse-metadata cases. These are fictional indexes, not actual media files. No production library is modified and no SMG request is made.

`expectations.json` is saved before any ranking. The test derives profiles from raw synthetic playback and interaction events: old anime completions, rewatches, favourites, ratings, a current space-horror session, partial/abandoned playback, search, browse, navigation, impressions, clicks and attributed completion. A second viewer prefers romance and a third has no history. `results.json` retains each surface's full ranked list, scores, explanations, generators, profiles, outcome metrics, model comparison, holdout evaluation, timing, and every expected-versus-actual check. The database is reopened to verify persistence. `.tmp/recommendation-simulation/latest.txt` identifies the latest completed run. Failed expectations are retained and fail the test; they are not silently converted into new expected results.

This experiment tests the specified behaviour against controlled synthetic tastes. It does not establish real-world recommendation accuracy; the chronological evaluator and online metrics are provided for subsequent measurement with real viewing history.

The browser suite tests actual visibility thresholds, stale responses, server ordering, failures/retries, and navigation. Native widget tests cover server-provided title replacement and desktop/phone layouts including double text size. Existing player, library, and server regression suites remain part of validation.

The [simulation tests](../server/crates/volt-server-core/src/recommendations/simulation_tests.rs) reproduce the benchmark using synthetic data.

Advanced neural or learned embedding models are intentionally not introduced without behavioural evidence that they improve evaluation results. The supplied-embedding similarity hook, model registry, outcomes, and evaluator provide the replacement seams required by phase 8 of the specification.
