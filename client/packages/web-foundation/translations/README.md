# VOLT in other languages

The player and server admin show their own text in the language each person picks in
**Settings > Language** (player) or **My account** (server admin). It is saved with their
account, so it follows them to every device. Until someone picks, VOLT follows the browser.

The English text in the code is the key. Anything without a translation shows in English,
so a new page works before it is translated.

## Writing text

```tsx
import { msg, plural, t } from "@volt/web-foundation";
import { rich } from "@volt/web-ui";

t("Save changes")
t("Remove {name}?", { name })
plural(films, "{count} film", "{count} films")
rich("Open {address} or <link>read more</link>", { address: <b>{url}</b>, link: text => <a href={help}>{text}</a> })
```

- Write whole sentences. Word order differs between languages, so never join pieces.
- Call these while rendering or handling an event. A list outside a component is read before
  the language is known: mark its text with `msg("…")` there, and show it with `t(item.label)`.
- Show dates and times with `formatDate`, `formatDateTime` or `formatTime` from `../src/dates.ts`, so they look the same everywhere. Pass `locale()` to `toLocaleString` and `Intl` for anything else.
- The server names its shelves and seasons in English. The player translates those it knows in `apps/web/src/server-words.ts`; add new ones there.
- Playback errors stay in English until `plainPlaybackError` has read them, because it looks for English words. Translate its answers, not its input.
- When one English word has two meanings, add a note after `##`, which is never shown: `t("Update##badge")`.
- Don't use shown text as an id, a CSS selector or something to compare with. It changes with the language.
- Leave out names (VOLT, Trakt, Kodi), commands, and messages for developers.

In a test, English is always on, so tests can keep looking for the English text.

## Translating

Run these in `client/apps/web`:

| Command | What it does |
| --- | --- |
| `npm run translations` | Counts what is translated, and lists mistakes such as a lost `{name}` |
| `npm run -s translations -- missing > new.json` | Lists the text that still needs translating, ready to fill in |
| `npm run translations -- add new.json` | Puts the filled-in file into each language |
| `npm run translations -- tidy` | Removes translations that are no longer used |

`npm test` fails on mistakes, but not on missing translations.

The tone is friendly and direct: *du* in German, *tú* in Spanish, *vous* in French and
*você* in Brazilian Portuguese. The translations were made by machine and no native speaker
has checked them yet. Corrections go straight into the language's file.

## Adding a language

1. Create `<code>.json` here with `{}` in it, and fill it as above.
2. Add it to `LANGUAGES` and `catalogues` in `../src/translate.ts`.

Languages written from right to left, such as Arabic, also need the layout mirrored, which
VOLT does not do yet.
