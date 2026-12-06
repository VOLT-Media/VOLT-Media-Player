# Volt Frontend Style Guide

## Purpose

This document is the visual and interaction contract for Volt's client surfaces.

It is written for humans and agents alike. If you are designing or implementing frontend work, this guide is the default source of truth for how Volt should look, feel, and behave across platforms.

For frontend work, always read:

- the ubiquitous manifesto in this document
- the relevant client or technology section for the surface you are touching

`ARCHITECTURE.md` remains the source of truth for system structure and product boundaries. This guide defines how Volt should express that architecture through interface, layout, motion, and interaction.

## How To Use This Guide

Apply the guide in this order:

1. Read the manifesto section for every frontend task.
2. Read the section for the client or technology you are working in.
3. If a platform-specific rule conflicts with the manifesto, treat that as a deliberate exception and call it out explicitly.
4. If no client-specific section exists yet, follow the manifesto and preserve native platform strengths rather than inventing ad hoc design language.

## Universal Manifesto

Volt should feel like one product, even when it runs in many shells.

The interface should feel:

- calm rather than frantic
- cinematic rather than dashboard-heavy
- capable rather than ornamental
- warm rather than sterile
- direct rather than clever

### 1. Media Comes First

Volt is a media product, not a generic admin console.

Artwork, titles, people, collections, episodes, and playback context should lead the experience. Chrome should support the content rather than competing with it.

When in doubt:

- show the thing
- label it clearly
- reduce surrounding noise

### 2. One Product, Many Shells

Volt should not become a different brand or interaction model on each client.

That means:

- information hierarchy should feel related across platforms
- the same concepts should look and read like the same concepts
- shared product behavior should not be reinvented visually every time

Native expression matters, but product identity matters too.

### 3. Native Strengths Matter

Consistency does not mean flattening every client into the same UI.

Volt should respect the strengths of each surface:

- browser clients should feel at home on the web
- touch-first clients should feel touch-first
- TV clients should optimize for distance, focus, and simplicity
- desktop clients should support density, multitasking, and keyboard use

The goal is one Volt language, not one copied layout.

### 4. Interfaces Should Be Intentional

Avoid generic SaaS filler, card soup, and interchangeable "AI-generated app" layouts.

Volt should prefer:

- strong hierarchy
- disciplined spacing
- deliberate typography
- restrained but expressive color
- clear focal points

Every major surface should have an obvious center of gravity.

### 5. Motion Should Orient, Not Decorate

Animation should help users understand:

- what changed
- where something came from
- what is loading
- what is actionable now

Motion should be used sparingly and meaningfully. Avoid constant shimmer, decorative floating, and gratuitous micro-interactions.

### 6. States Must Be Designed, Not Implied

Happy-path screens are not enough.

Every important surface should have an intentional story for:

- loading
- empty
- partial
- error
- offline or reconnecting when relevant
- restricted or unauthorized

If the real state is ambiguous, the UI is incomplete.

### 7. Accessibility Is A Product Requirement

Accessibility is not polish work after the design is "done."

Volt interfaces should assume:

- keyboard access matters
- focus visibility matters
- contrast matters
- reduced-motion users matter
- clear labeling matters
- screen-reader structure matters

Beautiful interfaces that are hard to use are not successful interfaces.

### 8. Performance Is Part Of The Design

Fast-feeling interfaces are a design goal, not just an engineering goal.

That means:

- render only what is necessary
- defer every load that is not needed yet
- keep interaction latency low
- avoid layouts that depend on excessive overdraw or giant DOM trees
- treat progressive loading and skeleton states as part of the design language

Volt should assume that off-screen, collapsed, background, or not-yet-relevant content should stay unloaded until the user is actually close to needing it.

That includes:

- images and artwork that are not on screen yet
- large lists, shelves, and history surfaces beyond the visible window
- expensive detail panels that are still collapsed or unopened
- non-critical code, assets, and data for routes or modules the user has not entered yet

If an interface only looks good when everything is already loaded, it is not ready.

### 9. Dense Does Not Mean Busy

Volt should be comfortable showing rich information, but it should not feel cluttered.

Prefer:

- progressive disclosure over giant walls of chrome
- clear grouping over excessive borders
- useful density over cramped density

The right feeling is "capable and legible," not "maximally packed."

### 10. Shared Behavior, Shared Language

Frontend code should not re-invent product semantics that already live in the shared client core or server contract.

The UI should present Volt's real concepts:

- viewer and access shape
- sessions and devices
- libraries and collections
- playback state
- metadata and artifacts
- audits, operations, and maintenance actions

The style guide exists partly to keep those concepts visually and interactionally coherent wherever they appear.

### 11. Save Semantics Should Favor Immediate Persistence

Volt should prefer immediate persistence over deferred "Save" buttons.

The default rule is:

- if a single field change is valid on its own, save it immediately
- if a toggle, picker, or discrete selector changes, persist that change immediately
- if a text or numeric field is independently valid, commit it at a field boundary such as blur, enter, or explicit field commit rather than requiring a page-level save

An explicit Save action is the exception, not the default.

Use an explicit Save or Submit only when:

- multiple fields must be valid together before the server can accept the change
- the user is creating a new record that does not meaningfully exist until the form is complete
- the action is destructive, security-sensitive, or expensive enough that explicit confirmation is part of the product behavior

The product should not make users wonder whether their settings "really saved." If a field can save immediately, it should.

### 12. Ship A Strong Point Of View, Then Let People Tune It Deeply

Volt should not make users assemble taste, comfort, or usability from scratch.

The first-run experience should already feel good:

- default theme, density, typography, spacing, and content emphasis should feel deliberate
- the product should present a clear opinion about what matters most
- most users should be able to live happily in the defaults without a long setup phase

At the same time, Volt should support deep personalization for people who want to shape the experience around their habits, rooms, devices, and accessibility needs.

That means:

- customization should be real, not token
- personalization should reach the parts of the experience that affect daily comfort
- user preferences should tune a strong baseline, not replace the product's identity with random per-screen overrides
- preference systems should be explicit product features, not accidental piles of local component state

Good candidates for deep personalization include:

- theme and appearance modes
- information density
- motion reduction and related comfort settings
- artwork prominence and visual emphasis
- browsing, queue, or shelf presentation preferences
- other durable comfort and taste decisions that meaningfully shape repeated use

Bad defaults hidden behind a large preference panel are not a strategy. Volt should be opinionated enough to feel intentional on day one, and flexible enough to feel personal over time.

## Browser-Based Technology

This section applies to Volt interfaces that run in a browser, including:

- the main web app
- browser-hosted operator and admin surfaces
- browser-hosted prototypes that may later become fuller product surfaces

Browser work should read as Volt, but it should also respect the web platform instead of pretending to be a thin imitation of a native app.

Volt's browser baseline should start from the visual and interaction language already proven in Scryer rather than from a blank default-web palette.

### Browser Principles

#### Use The Web Well

Browser interfaces should embrace the strengths of the web:

- fast navigation between information-dense views
- strong document structure
- excellent keyboard interaction
- shareable URLs
- responsive layout across many viewport sizes

Do not build web surfaces as if the browser were merely an inconvenient runtime for a fake native shell.

#### The Browser Is A Strong Control Plane

The web is especially good for:

- discovery
- browsing
- search
- admin and operator tooling
- dense metadata editing
- audit and operations visibility

That means browser surfaces can be more information-rich than TV or phone UIs, but they should still feel product-shaped rather than like a raw back office console.

#### Responsive Means Intentional At Every Size

Browser layouts should work intentionally across:

- narrow mobile browser widths
- laptop and desktop widths
- large operator or library-management screens

Do not assume desktop-only just because the surface is web-based. Do not collapse into a one-column phone layout on every medium screen either.

### Current Browser Baseline

Volt's initial browser direction should inherit the concrete patterns already established in Scryer's web client.

#### Typography

Use:

- `Inter` for body copy, controls, tables, and dense application text
- `Space Grotesk` for display text, major headings, and high-emphasis labels

That pairing should be the browser default unless a future Volt-specific evolution replaces it deliberately.

Practical rules:

- body and utility UI stay on `Inter`
- headings and standout titles may use `Space Grotesk`
- common weights should load eagerly
- non-critical weights should be deferred when possible

#### Theme Direction

Browser work should be dark-first by default, with a light theme that still feels intentional rather than incidental.

The current starting point is:

- default theme: `dark`
- supported alternate theme: `light`
- special-event or novelty themes may exist, but they should be explicit extras rather than the core identity

This is the model Volt should follow more broadly in the browser:

- start with a strong, curated default
- offer meaningful alternates and comfort settings
- keep personalization product-shaped instead of turning every page into its own styling sandbox

#### Token System

Browser styling should be token-driven.

Start with:

- CSS custom properties for semantic colors such as `background`, `foreground`, `card`, `primary`, `muted`, `accent`, `border`, `field`, and `ring`
- a single base radius token with derived steps rather than many unrelated hard-coded radii

The Scryer-derived starting radius scale is:

- base radius: `0.625rem`
- derived steps for smaller and larger surfaces from that base

#### Color And Surface Language

Volt's current browser direction should begin with the same family of dark atmospheric surfaces already used in Scryer:

- deep navy-black backgrounds rather than flat neutral black
- indigo, cyan, and emerald atmospheric glow accents
- layered gradients instead of flat monochrome panels
- translucent or frosted dark cards, dialogs, sheets, and sidebars
- subtle highlight lines, soft borders, and restrained inner glow

This is not a license for neon chaos. The effect should be cinematic and controlled, not loud.

#### Component Styling Pattern

Prefer shared tokens and shared primitive hooks over one-off page styling.

In practice:

- use CSS variables for palette and radius decisions
- style shared primitives consistently
- prefer system-level hooks such as slot or primitive-level styling rather than ad hoc page-only exceptions

Personalization should follow that same rule:

- preference-driven visual changes should flow through shared tokens, layout primitives, and shared component variants
- avoid one-off component-level preference flags that fracture the product language
- if users can tune density, theme, or emphasis, that change should propagate coherently across the surface

#### Performance Pattern

The browser baseline should also inherit Scryer's performance-minded UI habits:

- use `content-visibility` or equivalent techniques for large tables and card grids where appropriate
- keep safe-area handling in mind for installed browser experiences
- do not assume every browser session is running on a top-tier desktop machine

#### Defer Hidden Browser Work Aggressively

Browsers give Volt strong built-in tools for deferring work, and browser clients should use them deliberately.

Default expectations:

- images, posters, backdrops, and other media artwork should not load until they are near the viewport
- off-screen sections should avoid full rendering work until they are actually visible
- routes, panels, and modules that are not yet entered should defer code and data where practical
- hidden tabs, drawers, accordions, and detail panes should not eagerly fetch or render their heaviest content without a clear reason

Practical browser mechanisms to call out explicitly:

- use native lazy loading such as `loading="lazy"` for appropriate images and embeds
- use `IntersectionObserver` for viewport-aware image, artwork, and data loading
- use `content-visibility` and related containment techniques where they materially reduce off-screen layout and paint work
- use incremental rendering, pagination, or virtualization for long collections instead of rendering the entire history or gallery at once
- defer non-critical bundles, modules, and queries until the user is on the path to needing them

The rule is simple: if the user cannot currently see it, interact with it, or benefit from it being ready right now, Volt should strongly prefer deferring it.

### Browser Visual Direction

#### Avoid Default-Web Blandness

Do not default to:

- a single unconsidered default sans-serif choice
- `Roboto`
- `Arial`
- generic system stacks as the whole visual identity
- flat white backgrounds with purple accent buttons
- interchangeable dashboard cards everywhere

For Volt specifically, this means:

- `Inter` is acceptable and preferred for body UI because it is part of the established Scryer-derived baseline
- `Space Grotesk` should carry the display role
- CSS variables should define palette, spacing, surface treatments, and motion timing

#### Prefer Atmosphere Over Flatness

Browser surfaces should usually have some environmental depth:

- tonal layering
- restrained gradients
- textured or soft backgrounds where appropriate
- surface differentiation without excessive borders

Volt should not look like a blank form builder unless the page is explicitly utilitarian.

The current proven direction is closer to "dark atmospheric glass and glow" than "plain neutral dashboard."

#### Let The Content Lead The Composition

Use imagery, title blocks, metadata columns, queues, and timelines as compositional anchors.

Avoid pages where every section is just another indistinguishable rounded rectangle.

### Browser Interaction Rules

#### Keyboard Is First-Class

Browser interfaces must assume:

- tab order is real
- focus styling is visible
- dialogs and drawers trap focus correctly
- shortcuts, search fields, and list navigation matter on larger screens

#### Save Semantics In Browser UIs

Browser settings and admin surfaces should default to immediate persistence.

That means:

- toggles save immediately
- selects save immediately
- sortable or selectable list state saves immediately when the action is independently valid
- text and numeric inputs should usually hold local editing state and commit on blur or field commit, not wait for a page-level Save button

Use explicit Save or Submit only for:

- multi-field creation forms
- compound credential or connection forms
- flows that need validation across several fields before persistence can happen
- actions where review and confirmation are part of the intended experience

This is the same basic pattern already visible in Scryer:

- subtitle settings auto-save as individual fields change or commit
- toggles persist immediately
- compound forms such as TLS paths, notification channel creation, and similar record-creation flows keep explicit submit actions

#### Personalization Should Be Deep, Not Fiddly

Browser clients are a good place for Volt to expose richer personalization because they handle dense settings and account management well.

That does not mean exposing an endless wall of tiny cosmetic knobs.

Prefer:

- a strong first-run default experience
- a small number of meaningful appearance and comfort choices
- personalization that affects broad product patterns rather than isolated widgets
- settings that are understandable without needing design knowledge

Avoid:

- preference sprawl
- per-page styling toggles
- customization that weakens Volt's shared visual identity
- making users do setup work just to get to a decent baseline

#### Loading Should Feel Progressive

Use:

- staged loading
- skeletons where they help orientation
- optimistic local transitions only where the authoritative server model supports them

Avoid giant blank waits followed by the whole page snapping into place.

#### Error States Should Stay Calm

Browser error UI should:

- explain what failed in clear language
- preserve as much surrounding context as possible
- make retry or recovery obvious

Avoid full-page fatalism for local or recoverable failures.

### Browser Architecture Expectations

Browser clients should stay aligned with Volt's system architecture:

- shared product behavior belongs in shared client logic, not duplicated web-only code
- GraphQL is the control plane for semantic state and actions
- raw bytes stay on dedicated HTTP paths
- browser persistence is cache or convenience state, not durable authority
- access shape should come from Volt-owned API fields, not from decoding tokens in the UI

### Browser Performance And Boundedness

Browser work must also respect Volt's bounded-resource rules.

That means:

- paginate, virtualize, or incrementally reveal large lists
- avoid rendering unbounded audit, event, or operations history at once
- bound in-memory caches in long-lived browser sessions
- do not eagerly load off-screen artwork, images, or hidden heavy panels
- keep animation and blur effects disciplined enough for mid-range hardware

If a browser surface assumes unlimited DOM size, unlimited memory, or always-idle desktop hardware, it is not ready.

## Desktop

This section is reserved for the desktop client shell.

Future work should define:

- windowing and multi-pane expectations
- keyboard-heavy interaction conventions
- download and local-path workflows
- desktop-specific density and multitasking rules

## Android

This section is reserved for the Android client shell.

Future work should define:

- touch-first hierarchy
- Material-adjacent but Volt-specific expression
- handset versus tablet differences
- Android media-session and background-playback UX rules

## iOS

This section is reserved for the iOS client shell.

Future work should define:

- iPhone versus iPad expectations
- navigation and presentation conventions
- native playback and system-integration expectations
- typography and motion rules that feel at home on Apple platforms without losing Volt identity

## Android TV

This section is reserved for the Android TV client shell.

Future work should define:

- focus-driven layouts
- safe information density for distance viewing
- media-first home and detail patterns
- remote-control-first action design

## Apple TV

This section is reserved for the Apple TV client shell.

Future work should define:

- focus and motion behavior
- immersive presentation rules
- queue and playback interaction patterns
- shared TV principles versus Apple-platform-specific expression

## webOS

This section is reserved for the webOS client shell.

Future work should define:

- TV-distance readability
- focus and transport control behavior
- browser-runtime constraints specific to webOS
- performance rules for lower-powered television hardware

## Final Rule

Volt frontend work should make the product feel more coherent, more legible, and more intentional.

If a surface technically works but feels generic, noisy, or disconnected from the rest of Volt, it still needs another pass.
