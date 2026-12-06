# Volt-Final: how the two stacks were merged

This repository is the merge of two media-server codebases:

- **volt** — Rust-first media system: authoritative server, canonical event spine,
  GraphQL control plane, Jellyfin-compatible REST surface, Cedar authorization,
  semantic background jobs, SQLite-first persistence, and a shared Rust client
  core with native/UniFFI/WASM bindings.
- **RustFlutterMediaPlayer ("Lumen")** — a smaller Rust + Flutter media client
  and server, whose Flutter UI is considerably more polished than volt's.

The merge rule was: **volt's backend and architecture; Lumen's frontend design
language.** Where the two disagreed on anything else, volt won, because volt's
implementation is materially more complete.

---

## What came from where

### Backend — 100% volt, unchanged

Nothing from Lumen's server was carried over. This was a deliberate call, not an
oversight. Lumen's server is ~290 KB of source against volt's ~5.8 MB, and volt
already implements everything Lumen does, generally more thoroughly:

| Concern | Lumen | volt |
|---|---|---|
| Control plane | REST on `:32400` | GraphQL (queries/mutations/subscriptions) + Jellyfin-compat REST |
| Persistence | SQLite | SQLite-first with Postgres support, 31 versioned migrations, baselines |
| AuthN/AuthZ | UserID bearer + admin flag | Sessions, devices, RBAC + scoped entitlements + Cedar ABAC/ReBAC |
| Events | none | canonical durable event spine with retention and audit projection |
| Jobs | ad-hoc tasks | typed, observable, retry-safe domain jobs |
| Media | ffmpeg HLS | ffprobe capability inspection, hardware-accel selection and validation, playback decision engine, derived-artifact lifecycle (trickplay, chapters, subtitles, seek) |
| Metadata | TVmaze + TMDB direct | SMG gateway behind a `MetadataEnrichmentProvider` seam |
| Plugins | none | capability-based host + sandboxed runtime + lifecycle |

Two Lumen backend ideas were identified as genuinely additive. **Neither was
ported**, and the reasoning is recorded in "Deliberately not done" below.

### Frontend — volt's feature surface, Lumen's design language

volt's Flutter app was the larger of the two (28,896 lines vs 8,671) and covered
strictly more ground — downloads, collections, saved media, device diagnostics,
operations readouts — but it looked like unstyled Material: icon-in-a-box library
cards, flat `Card` widgets, no poster art anywhere.

Lumen's client was smaller but visibly better: poster-led cards with hover-play,
resume progress lines, state badges, a cohesive deep navy-slate theme, a genuinely
good 988-line player control surface, and clean file organisation.

So: **every volt screen was kept and rebuilt in Lumen's visual language.** No
screen, section, filter, sort option, menu item or setting was dropped.

Carried across from Lumen:

- the surface/depth palette, typography scale and tight-radius geometry
- the Inter typeface (`assets/fonts/Inter.ttf`, OFL — see `assets/fonts/OFL.txt`)
- the TMDB attribution asset (`assets/credits/tmdb.svg`)
- the poster-card treatment: locked aspect ratio, hover veil, centred filled play
  button, top-left state badges, top-right overflow menu, bottom-edge resume line
- the player control layout: centred transport cluster, hover-thickening scrubber
  with a buffered range, restrained translucent chrome, clean auto-hide
- the settings-as-grouped-panels and centred-connect-form compositions

---

## Structural changes

### `screens.dart` was 24,623 lines in one file

It is now a library of 15 `part` files under `lib/src/screens/`:

```
auth  shell  home  taxonomy  libraries  library_browse  title_detail  season
search  saved  collections  downloads  account  watch  media
```

`part` rather than separate libraries was deliberate: the original file relies
heavily on library-private (`_`-prefixed) top-level helpers shared across what are
now file boundaries. `part` preserves the privacy scope exactly, so the split is
provably behaviour-neutral. Converting these to real libraries means promoting or
relocating ~150 private helpers and is a separate, riskier refactor.

**Caveat for future splitting:** a naive line-based split cuts multi-line function
signatures away from their bodies, because a continuation line like `) {` starts at
column 0 and looks like a new top-level declaration. That happened here and was
caught and repaired; nine functions across three file pairs were affected. Any
future resplit must track paren/brace depth, and a line-count check will *not*
catch the error — check delimiter balance per file instead.

### New design layer

- `lib/src/design/tokens.dart` — `VoltPalette` (18 semantic colour roles, light and
  dark), `VoltRadius`, `VoltSpace`, `VoltAspect`, `VoltMotion`, `VoltScrim`,
  `VoltArtworkFallback`. Delivered to widgets as a `ThemeExtension`.
- `lib/src/design/primitives.dart` — model-free widgets: `VoltPanel`,
  `VoltSectionHeader`, `VoltEyebrow`, `VoltStateBadge`, `VoltMetaPill`,
  `VoltStatusChip`, `VoltProgressLine`, `VoltMetricTile`, `VoltEmptyState`,
  `VoltHoverable`, `VoltRail`, `voltPosterGridDelegate`, `VoltSkeleton`.
- `lib/src/theme.dart` — rebuilt on the tokens. The four persisted preference enums
  (`VoltThemePreference`, `VoltAccentColor`, `VoltInterfaceLanguage`,
  `VoltDefaultHomeSection`) keep their existing `id` strings, so installed clients
  do not lose their settings. Lumen's teal was **added** as an accent option; Volt
  pink remains the default, because the brand mark is pink.

Screen code draws every colour from `VoltPalette`/`ColorScheme` and every dimension
from the token scales. The only remaining hard-coded colours in `lib/src/screens/`
are the 15 in `_posterFallbackPalette` — a pre-existing deterministic
poster-fallback generator that predates the merge and is covered by tests.

### Behaviour

Frozen, deliberately. Every `controller.*` call, `Navigator` push, `setState`, timer,
lifecycle hook and async flow is unchanged. The player state machine in `watch.dart`
— HLS/direct decisions, quality fallback ladder, audio/subtitle preference matching
and carry-over, chapters, trickplay, sibling navigation, bookmarks, progress
reporting, keyboard intents, lifecycle resume — was not touched at all; only the
chrome around it changed.

Verified mechanically: all 43 distinct `controller.*` methods called before the
merge are still called after it, and no top-level symbol was renamed or removed.

---

## Validation performed

All run against the merged tree on a real toolchain (Flutter 3.47.4, Dart 3.13.3,
Rust 1.98.1):

| Check | Result |
|---|---|
| `flutter analyze` (lib + 12,657-line test suite) | **No issues found** |
| `flutter test` (178 widget/unit tests) | **All tests passed** |
| `cargo check --workspace --all-targets` | **No errors** (10 pre-existing warnings: unused imports in volt test files) |
| Delimiter balance, all 15 part files | balanced |
| Top-level symbols vs pre-merge baseline | none lost, none duplicated |
| Handler-target diff vs pre-merge baseline | all 43 controller methods still called, no handler lost |

The widget suite is what actually proves the UI is still wired: it drives real
taps through the shell, home, library browse, search, saved media, collections,
downloads, detail, season and player surfaces and asserts on the resulting state.

### Regressions the suite caught, and what they were

The restyle initially failed 29 of those tests. Every one was a real defect, not a
stale assertion:

1. **Titles rendered twice on poster-less cards** (19 failures). The new generated
   fallback artwork drew the title across the poster, while the card caption drew
   it again underneath. Lumen's fallback does this because Lumen's stands alone;
   every volt card has a caption. The in-artwork label is now opt-in
   (`labelArtwork`), set only by the sign-in preview mosaic, which has no caption.
2. **Labels were being uppercased by the widget** (5 failures). `VoltEyebrow` and
   the cast/crew group header called `toUpperCase()`, so the rendered text no
   longer matched the semantic string — which breaks assistive technology as well
   as any lookup by text. Both now render the caller's string.
3. **The design system ran ~18px taller than the one it replaced** (4 failures),
   which pushed rail actions and the first grid row below the fold on short and
   phone-sized viewports. Fixed by restoring the original density: `VoltPanel`
   padding 20→16, rail rhythm, phone-responsive page-header gap, and compact
   section-header actions.
4. **The playback-ended panel had no primary action** (1 failure) when there was no
   next episode — Replay and Done were both outlined. Replay is now filled when
   nothing follows, and cedes primary to "Play next" when something does.

Two assertions were retargeted rather than fixed in source, because the widgets
they named were deliberately replaced and the assertions' intent still holds:
`find.byType(Card)` → `VoltHoverable` for the collection card (still measuring
that it fits a 390pt phone), and `find.widgetWithText(Chip, …)` → `VoltStatusChip`
for the sibling-navigation placeholders (the companion assertions that they are
*not* buttons are untouched and still pass).

### One real bug found and fixed in volt itself

`server/crates/volt-server-core/build.rs` reads
`src/persistence/db/legacy/` unconditionally. The directory is empty, and git does
not track empty directories — so **any fresh clone or archive of volt failed to
build**:

```
failed to compile migration bundle: failed to read .../db/legacy (os error 3)
```

Fixed by adding a `.gitkeep`. This was latent in volt before the merge.

---

## Deliberately not done

**Lumen's HLS segment warm-ahead (`server/src/hls/warm.rs`, ~1,000 lines).** Lumen
encodes individual HLS segments on demand around the playhead with a leased,
pruned, space-budgeted warm pool that survives restarts. volt instead runs one
ffmpeg process per session and restarts it at the new offset on seek. Lumen's model
gives better seek behaviour. Porting it means restructuring volt's playback service
(`service.rs` 74 KB + `decision.rs` 55 KB + `hls.rs` 31 KB + `hls_worker.rs` 22 KB)
around a different execution model, and the result cannot be validated without real
media and a running server. Given the requirement that the merged program work
without functional errors, a speculative rewrite of the playback engine was the
wrong trade. **Recommended as a separate, separately-tested change.**

**Lumen's direct TVmaze/TMDB metadata providers (`server/src/metadata.rs`, 36 KB).**
volt's `ARCHITECTURE.md` explicitly reserves direct-to-provider metadata as a
first-class shape, and volt already has the seam for it — the
`MetadataEnrichmentProvider` trait in `metadata/service.rs`. Today only the SMG
gateway implements it. Lumen's TVmaze (no API key) and TMDB (read token)
implementations, with their caching, rate limiting, retry and pause-on-failure
behaviour, would slot in behind that trait cleanly. This is the **highest-value,
lowest-risk backend port available**, but it is a new feature rather than part of
the merge, and it cannot be tested without live provider access. Left as a
recommendation.

---

## Known follow-ups

1. **The screenshot/golden suite needs regenerating, on a Mac.** 36 tests are
   gated behind `--dart-define=VOLT_SCREENSHOT_TEST=true`. Two things about them:
   they compare against images captured from the old visual design, so all 36
   differ by construction after a restyle; and they load
   `/System/Library/Fonts/Supplemental/Arial.ttf`, so all 36 also throw
   `PathNotFoundException` on Windows. That hard-coded macOS font path predates
   this merge. Either regenerate on macOS with
   `flutter test --dart-define=VOLT_SCREENSHOT_TEST=true --update-goldens`, or
   change the suite to load a bundled font (the repo now ships
   `assets/fonts/Inter.ttf`) so it is portable. The 178 non-screenshot tests all
   pass on Windows and are the ones that verify behaviour.
2. **`flutter build windows` needs Developer Mode.** `flutter pub get` reports
   `Building with plugins requires symlink support`. Enable it via
   `start ms-settings:developers`. Analysis and tests do not need it.
3. **Two artwork-fallback systems now exist** — `VoltArtworkFallback` in the token
   layer and the older `_posterFallbackPalette` in `media.dart`. They should be
   consolidated; the older one is richer (base/deep/accent triads) and is the
   better basis.
4. **Consider promoting to `design/primitives.dart`**: `_PlayerScrubber` (the
   hover-thickening scrubber with buffered range), `_PlayerChromeButton`,
   `_BrowseArtworkTile`, `_ShellAvatar`. Each is currently private to one part file
   but is the canonical implementation of its pattern.
