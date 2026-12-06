# Volt — Adaptive Personalised Recommendation Engine

Implement a production-quality personalised recommendation system for **Volt**, a third-party media player.

Volt operates primarily from:

1. **Filesystem/library data** — the user's locally available media.
2. **SMG (Scryer Metadata Gateway)** — the metadata gateway responsible for supplying rich metadata about media titles.
3. **Watch and application interaction data** — behavioural information generated as the user uses Volt.

The objective is to create a recommendation system comparable to, and where our available data permits better suited to the user than, modern streaming-service recommendation systems.

The system must become progressively more personalised as Volt learns what the user watches, finishes, abandons, searches for, browses, revisits and otherwise interacts with.

Do not implement this as a simple "similar titles" feature.

The architecture must separate:

**User Behaviour → Preference Learning → Candidate Generation → Ranking → Recommendation Surfaces**

---

# 1. SMG Metadata

SMG provides Volt with a large payload containing metadata for potentially very large numbers of titles.

Treat SMG as the authoritative metadata source.

The recommendation system must parse and normalise relevant SMG metadata into an efficient internal representation suitable for recommendation calculations.

Use as many available signals as are useful, including where supplied:

* Title
* Media type
* Genres
* Subgenres
* Keywords
* Themes
* Mood/tone
* Plot/description
* Cast
* Directors
* Writers
* Studios/networks
* Franchises/collections
* Release year
* Country
* Original language
* Runtime
* Age/content ratings
* Community/popularity information
* External ratings
* Similar/related titles
* Any embeddings, semantic information or relationships supplied by SMG

Do not assume every field will always exist.

Missing metadata must gracefully reduce recommendation confidence rather than breaking processing.

SMG may provide thousands or tens of thousands of titles in a single payload. Do not repeatedly perform expensive transformations over the complete payload during recommendation requests.

Parse, normalise, index and cache the information required by the recommendation engine.

---

# 2. Library Awareness

Recommendations must understand the user's actual Volt library.

The system needs to distinguish between:

* Available locally
* Previously available
* Unavailable
* Watched
* Partially watched
* Unwatched
* In progress

The recommendation engine should normally prioritise content the user can actually play.

However, design the engine so recommendation candidate sources are extensible in the future and are not fundamentally coupled to local-only availability.

---

# 3. Watch Behaviour

Watch behaviour is the strongest source of personalisation.

Record useful raw events rather than permanently converting behaviour into arbitrary scores immediately.

Examples:

* Playback started
* Playback stopped
* Playback paused
* Playback resumed
* Playback seeked
* Playback completed
* Playback position
* Percentage watched
* Episode completed
* Season progression
* Series progression
* Rewatch
* Abandonment
* Time between episodes
* Consecutive episode viewing
* Returning to a series after a period of inactivity

From this derive useful behavioural features such as:

* Completion percentage
* Completion probability
* Rewatch frequency
* Abandonment patterns
* Preferred runtime
* Movie vs series preference
* Genre affinity
* Actor/director affinity
* Franchise affinity
* Era preference
* Language preference
* Binge behaviour
* Recent-interest changes
* Long-term preferences

Do not treat every playback equally.

Watching 98% of a film should normally provide considerably more evidence than stopping after four minutes.

Likewise, repeatedly rewatching something is potentially a very strong preference signal.

---

# 4. Interactions

Where Volt's existing UI/application architecture allows it, capture useful interaction events such as:

* Search
* Search query
* Opening a title
* Browsing a title without playing
* Playing a title
* Recommendation impression
* Recommendation click
* Repeatedly ignoring a recommendation
* Adding/removing something from a list or favourite state
* Navigating through genres, actors, franchises or other metadata
* Returning to a title
* Browsing behaviour
* Recommendation surface
* Recommendation position

Keep interaction collection reasonably lightweight.

Avoid generating enormous quantities of meaningless telemetry from things such as every mouse movement.

---

# 5. Context

Preferences are not completely static.

Represent both:

**Long-term preference**
and
**current/session intent.**

Useful context can include:

* Time of day
* Day of week
* Current session
* Recently watched titles
* Recently watched genres/themes
* Previous title
* Current series
* Device where relevant
* Discovery source
* Recommendation surface
* Recommendation position
* Current library availability

Example:

A user may historically watch mostly anime.

However, during the current session they may have watched:

Alien → Aliens → Prometheus

The recommendation system should recognise the temporary strong interest in science-fiction/horror/Alien-related content without permanently deciding that the user's long-term anime preference has disappeared.

Use appropriate weighting/decay so recent behaviour can influence recommendations strongly while long-term preference remains stable.

---

# 6. User Preference Model

Build a persistent preference profile derived from behaviour.

Do NOT reduce the user to a few fixed genre percentages.

The preference representation should support relationships across many metadata dimensions.

For example:

User
├── Genres
├── Themes
├── Keywords
├── Cast
├── Directors
├── Studios
├── Franchises
├── Media types
├── Runtime
├── Release periods
├── Languages
├── Semantic/title relationships
├── Long-term interests
└── Recent/session interests

Preferences should continuously evolve as additional evidence becomes available.

Apply time decay where appropriate.

A title watched yesterday may be more useful for determining immediate intent than something watched four years ago, while repeated historical behaviour should remain useful for establishing long-term taste.

Negative evidence must be handled carefully.

A user stopping a movie after five minutes does NOT automatically mean they dislike its genre, actor or director.

Use repeated and sufficiently strong evidence before substantially decreasing an affinity.

---

# 7. Candidate Generation

Do not calculate an expensive ranking against every SMG title for every request.

Implement candidate generation first.

Candidate generators may include:

* Similar to recently watched
* Similar to highly completed titles
* Similar to repeatedly watched titles
* Genre affinity
* Theme/keyword affinity
* Cast affinity
* Director affinity
* Franchise relationships
* Semantic similarity
* Trending/popular titles where SMG provides this
* Continue related series/franchises
* Rediscovery of forgotten library content
* New/unwatched library titles
* Session-specific interests
* Long-term user interests

Candidate generation should produce a manageable candidate pool.

The ranking stage then determines what is actually displayed.

---

# 8. Ranking

Create a ranking pipeline capable of combining multiple signals.

Conceptually:

candidate_score =
preference_match

* semantic_similarity
* recent_interest
* long_term_affinity
* contextual_relevance
* quality/confidence
* novelty
* availability

- already_seen_penalty
- abandonment_penalty
- repetition_penalty

This is conceptual only.

Do NOT blindly implement these as arbitrary hard-coded constants.

Create a scoring architecture where weights can be tuned, measured and eventually learned from behavioural data.

Store enough information to determine **why** a candidate received its score.

Example:

Blade Runner 2049

* * strong science-fiction affinity
* * recently watched Blade Runner
* * high Denis Villeneuve affinity
* * semantic similarity to recent viewing
* * locally available
* * previously watched

This information should be available for debugging even if it is not displayed directly to the user.

---

# 9. Recommendation Diversity

Avoid producing:

> 20 almost-identical films.

High relevance alone is not sufficient.

Apply diversity/re-ranking so recommendation results can represent different aspects of the user's taste.

For example:

Because you watched Alien
Critically acclaimed science fiction
Your favourite directors
Something different for you
Continue your franchises
Hidden in your library
Recently added
Based on your recent watching

Do not fabricate human-readable recommendation explanations when the underlying signals do not support them.

---

# 10. Recommendation Surfaces

Design the recommendation engine independently from individual UI rows.

Expose reusable recommendation queries/services which can power multiple surfaces.

Examples:

### For You

Overall personalised recommendations.

### Because You Watched X

Strongly related candidates using both metadata similarity and learned user preference.

### Continue Watching

Playback-state driven, not recommendation driven.

### Rediscover

Things the user previously enjoyed or related content they have forgotten about.

### Hidden Gems

Strong preference match combined with low/no previous exposure.

### Recently Interested In

Driven more heavily by short-term preference.

### Familiar Favourites

Content associated with historically strong preference signals.

### Something Different

Controlled exploration outside the strongest preference clusters.

### Recommended Movies / Shows

Media-type-specific ranking.

The architecture should make adding additional recommendation strategies straightforward.

---

# 11. Exploration vs Exploitation

Do not create a recommendation feedback loop where Volt only recommends things extremely similar to what the user already watches.

Most recommendations should exploit known preferences.

A smaller portion should deliberately explore adjacent interests.

For example:

User strongly likes:

Sci-Fi + Horror + Psychological

Instead of permanently showing those categories, exploration might discover that they also respond strongly to:

Mystery + Psychological Thriller

Successful exploration should influence future preference modelling.

Failed exploration should gradually disappear.

---

# 12. Cold Start

The system must still produce useful results when there is little or no watch history.

Use appropriate fallback signals such as:

* Library composition
* Popularity
* Ratings
* Recently added
* Metadata relationships
* Diversity
* Initial interactions

As behavioural evidence accumulates, generic recommendations should gradually give way to personalised ranking.

There should be no sudden switch between "generic" and "personalised".

Personalisation confidence should increase progressively.

---

# 13. Feedback Loop

The important property of this system is:

**Recommendations themselves generate training information.**

Track:

Recommendation shown
→ user ignored it

Recommendation shown
→ user opened details

Recommendation shown
→ user played it

Recommendation shown
→ watched 7%

Recommendation shown
→ watched 96%

Recommendation shown
→ completed it
→ later rewatched it

These outcomes should feed back into future ranking.

This allows Volt to learn not merely:

> "What does this user watch?"

but eventually:

> "What recommendations actually work for this user?"

---

# 14. Performance

This system must remain responsive with large libraries and large SMG payloads.

Avoid:

* Re-parsing the complete SMG payload for every request
* Scanning every title for every homepage load
* Recalculating unchanged features
* Blocking UI operations
* Excessive database queries
* Unbounded interaction/event tables
* Loading enormous datasets into memory unnecessarily

Use appropriate:

* Indexes
* Cached features
* Incremental updates
* Background processing
* Candidate indexes
* Batched operations
* Persistent derived data

Recommendations should be cheap to retrieve after preprocessing.

SMG metadata updates should incrementally update affected recommendation data where possible rather than rebuilding everything.

---

# 15. Privacy / Local-First Design

Watch behaviour is sensitive user data.

Keep recommendation behaviour local to Volt unless an existing architecture explicitly requires otherwise.

Do not introduce external analytics or third-party tracking services.

Do not transmit viewing history to SMG merely to perform recommendation calculations unless that is already an explicit SMG capability and requirement.

SMG supplies metadata.

Volt owns the user's behavioural model.

---

# 16. Persistence

Determine the appropriate persistence architecture from the existing Volt codebase.

Persist at minimum the information necessary for:

* Watch events/state
* Interaction events
* Derived preference features
* Recommendation impressions
* Recommendation outcomes
* Candidate/index information where useful
* Model/scoring version
* Last processing/update timestamps

Schema changes must use the project's existing migration/database conventions.

Do not introduce a completely separate database architecture unless technically justified.

---

# 17. Observability

The recommendation engine must be debuggable.

Provide development/debug tooling capable of answering questions such as:

> Why was this recommended?

> Which signals contributed?

> What does Volt currently think this user likes?

> Is this recommendation coming from long-term or recent behaviour?

> Which candidate generator produced this title?

> Was this title previously recommended?

> Did the user interact with that recommendation?

> How much confidence does Volt currently have in this preference?

This is essential for tuning the system later.

---

# 18. Evaluation

Do not judge success purely by whether recommendations "look sensible."

Create measurable offline/online metrics where possible.

Examples:

* Recommendation click/open rate
* Recommendation → playback conversion
* Completion rate after recommendation
* Average recommendation watch percentage
* Rewatch following recommendation
* Recommendation diversity
* Catalogue coverage
* Novel-title discovery
* Repeated ignored recommendations
* Ranking precision against historical watch behaviour

Provide a mechanism for comparing recommendation/scoring versions without destroying the existing preference data.

---

# 19. Existing Volt Architecture

Before implementation:

1. Inspect the entire relevant Volt architecture.
2. Identify existing:

   * filesystem/library models
   * SMG integration
   * metadata models
   * playback/watch-state handling
   * database/schema
   * API/backend architecture
   * frontend state management
   * existing recommendation/discovery functionality
3. Reuse existing abstractions wherever appropriate.
4. Avoid duplicating data already represented reliably elsewhere.
5. Follow existing Rust/backend and frontend conventions.
6. Avoid unnecessary dependencies.
7. Do not rewrite unrelated systems simply to accommodate recommendations.

Where existing infrastructure is insufficient, extend it cleanly.

---

# 20. Implementation Strategy

Do not attempt to begin with an enormous neural recommendation model.

Build the system in layers.

### Phase 1 — Behaviour Foundation

Reliable watch/interactions/event capture and persistence.

### Phase 2 — Metadata Feature Layer

Efficiently transform SMG metadata into recommendation features.

### Phase 3 — Preference Model

Generate persistent long-term and short-term user preference representations.

### Phase 4 — Candidate Generation

Generate candidates through multiple independent strategies.

### Phase 5 — Ranking

Combine behavioural, metadata, contextual and availability signals.

### Phase 6 — Diversity / Exploration

Prevent recommendation stagnation and introduce controlled discovery.

### Phase 7 — Feedback Learning

Use recommendation outcomes to tune future recommendations.

### Phase 8 — Advanced Modelling

Only after sufficient behavioural data and evaluation infrastructure exist, investigate learned ranking, embeddings or more sophisticated recommendation models where they demonstrably improve results.

Design early phases so later phases can replace individual scoring/candidate components without rewriting the entire system.

---

# Expected Result

Volt should progressively develop a representation of the user's taste.

Initially:

SMG Metadata + Library
↓
Generic but relevant recommendations

After some usage:

SMG Metadata
+
Watch Behaviour
+
Interactions
↓
Personalised recommendations

After substantial usage:

```
            USER
              │
    ┌─────────┴─────────┐
    ↓                   ↓
```

Long-Term Taste      Current Intent
│                   │
└─────────┬─────────┘
↓
Candidate Generation
↓
Personalised Ranking
↓
Diversity / Exploration
↓
Recommendation Surface
↓
User Interaction
│
└──────────────→ Learning Loop

The end result should feel increasingly specific to the individual user.

Two users with identical libraries should eventually receive substantially different recommendations because their viewing behaviour, interests, completion patterns and interactions are different.

Most importantly:

**Do not build recommendations as a collection of hard-coded genre filters.**

Build a recommendation platform whose understanding of the user continuously improves from real behaviour while using SMG's rich metadata to understand relationships between titles.
