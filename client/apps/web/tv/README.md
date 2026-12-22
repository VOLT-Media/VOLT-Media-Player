# The player on older TV browsers

A TV keeps the browser it was sold with: a 2020 LG runs Chromium 68 and a 2020 Samsung
Chromium 69. The server gives televisions `tv.html`, which starts one of two builds of
the same player:

- **modern**, the build that every other browser gets
- **older**, for a browser that lacks something the modern build needs

`build.mjs` runs after `vite build` and adds the page and the older build to `dist/`.

| File | What it does |
| --- | --- |
| `start.js` | Picks a build by testing features, and explains when a TV is too old. |
| `lower-wasm.mjs` | Rewrites the shared Rust client for the first version of WebAssembly. |
| `television-css.mjs` | Rewrites the stylesheets: `:is`, `:has`, `clamp()`, `inset` and more. |
| `layout-support.ts` | Does flex `gap`, `aspect-ratio` and `:has` while the page runs. |
| `older-television.css` | The few corrections that need a person to decide. |

Write ordinary modern CSS and TypeScript; there is nothing to do twice. The build stops
with an explanation when a selector cannot be translated.

To see a change on an old TV browser, run `client/apps/tv-launcher/older-browser.check.mjs`,
or open the player with a TV user agent in an old Chromium. Plain Chromium has no H.264;
Electron 4 (Chromium 69) does.
