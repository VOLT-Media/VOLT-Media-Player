# Making a plugin for VOLT

A plugin adds something to a VOLT server that VOLT doesn't do by itself. The server owner
installs it from a zip under **Plugins** in server admin. A plugin can add pages to the player
and to server admin, remember things, look up titles, see what is in the libraries, send
notifications, and contact other services.

A plugin is WebAssembly. It runs on the server, closed off from it: it has no files, no network
and no clock, only what it asks VOLT for. It never runs code in anybody's browser. It describes
its pages and VOLT draws them, so they look like the rest of VOLT and work on a phone and with a
TV remote.

Kodi add-ons are something else. They bring channels and videos, are written in Python, and have
[their own page](../../plugins/kodi/README.md).

## Installing one

Only the server's owner can do this.

1. In server admin, open **Plugins** and choose the zip.
2. Read what the plugin may do, and confirm.
3. A plugin can be turned off and on again. Removing it also deletes everything it remembers.

To update a plugin, install the newer zip. It keeps its data, and VOLT shows which permissions are
new.

| A plugin can | A plugin can't |
| --- | --- |
| Add pages to the player and server admin | Run code in a browser |
| Remember things on the server | Read or change files, or VOLT's database |
| Do what its permissions allow, such as looking up titles or sending notifications | Do anything the owner wasn't shown before installing |
| Contact other services through VOLT, if it has that permission | Open network connections itself |

A server can have up to 50 plugins. None come with VOLT.

## The zip

```
plugin.json   what the plugin is and needs
plugin.wasm   its code
```

Both sit at the top of the zip or together in one folder. Other files are ignored. The zip can
have up to 8 MB.

```json
{
  "plugin": 1,
  "id": "requests",
  "name": { "en": "Requests", "de": "Wünsche" },
  "version": "1.0.0",
  "description": "People ask for movies and shows in the player.",
  "author": "VOLT Media",
  "website": "https://example.com",
  "permissions": ["titles", "notifications"],
  "every_seconds": 60,
  "pages": [
    {
      "id": "ask", "where": "player", "title": "Requests",
      "search": { "text": "Not what you were looking for?", "button": "Ask for something new" }
    },
    { "id": "manage", "where": "admin", "title": "Requests" }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `plugin` | The format of this file: `1`. |
| `id` | 2 to 64 lowercase letters, digits, dots or dashes. A zip with the same id is an update, and keeps the data. |
| `name`, `description`, `title` | One text, or the same text by language. VOLT falls back to `en`. |
| `permissions` | What the plugin may ask for, see below. The owner sees this list before installing, and what is new in an update. |
| `every_seconds` | Background work, every 10 to 86,400 seconds. Leave it out if there is none. |
| `pages` | Up to 10. A `player` page is for everybody and sits in the menu under their name. An `admin` page is for the owner alone and is not shown on a TV. |
| `search` | Optional. An offer below the results on the player's Search page. It opens this page with what was searched for in `query.q`. |

## The code

The module exports `memory` and two functions, and may import one. Texts are UTF-8 JSON.

| | |
| --- | --- |
| `volt_alloc(length: i32) -> i32` | Makes room for a text from VOLT and returns where. |
| `volt_call(start: i32, length: i32) -> i64` | VOLT calls the plugin. The result is `start << 32 \| length` of the answer. |
| import `volt.host_call(start: i32, length: i32) -> i64` | The plugin asks VOLT for something. Same shape. |

VOLT starts the plugin afresh for each call and throws its memory away afterwards, so nothing
needs to be freed, and nothing is remembered outside `storage`.

`volt_call` receives:

```json
{
  "call": "action",
  "page": "ask",
  "action": "ask",
  "values": { "id": 7 },
  "query": { "q": "dune" },
  "language": "de",
  "person": { "id": "0192…", "name": "Robin", "is_owner": false },
  "now_ms": 1766000000000
}
```

- `page`: somebody opens a page. Answer with a view.
- `action`: somebody pressed a button, sent a form or used a switch. Answer with
  `{ "notice": "…" }`, `{ "form": … }` for a next step in the same dialog, or `{}`. VOLT then
  asks for the page again by itself.
- `background`: `every_seconds` have passed. There is no `person`. The answer is ignored.

The answer is `{ "ok": … }`, or `{ "error": "A sentence for people." }`. **An error undoes
everything since the last lookup or request**: changes to storage and messages count only once the
plugin answers `ok`.

VOLT checks that only the owner reaches an `admin` page and its actions. Everything else is up to
the plugin: an action can arrive with any `values`, so check that the person may do what they ask.

## What a plugin can ask VOLT for

`host_call` takes `{ "method": "…", "input": … }` and answers `{ "ok": … }` or `{ "error": "…" }`.

| Method | Permission | Input and answer |
| --- | --- | --- |
| `storage.get` | | `{key}`, the value or `null` |
| `storage.set` | | `{key, value}`, any JSON |
| `storage.delete` | | `{key}` |
| `storage.list` | | `{prefix}`, an object of keys and values |
| `new_id` | | a new unique id |
| `run_soon` | | background work as soon as this call is over |
| `log` | | a text for the server's log |
| `titles.ready` | `titles` | whether the server has a source for titles |
| `titles.search` | `titles` | `{query, kind?}`, up to 10 of each kind: `{kind, reference, title, year, overview, poster_url}`. `kind` is `movie` or `series`. |
| `titles.get` | `titles` | `{kind, reference}`, the same with all `references`, or `null` |
| `library.find` | `library` | `{titles: [{kind, references}], people: [id]}`. For each title a list of `{item, people}`: what is in the libraries, and who of `people` can watch it. |
| `people.list` | `people` | `[{id, name, is_owner}]` |
| `messages.send` | `notifications` | `{to?, key, title, body, page?, open_title?}`. Without `to` it goes to the owner. The same `key` again replaces the message. |
| `messages.settle` | `notifications` | `{key}`, marks a message as dealt with for everybody |
| `http.request` | `internet`, `home_network` | `{method, url, headers, body, home_network}`, answers `{status, body}` with JSON, or `null` for anything else |

Titles above a person's age limit are never returned, and titles can only be looked up while
somebody uses the plugin.

`http.request` follows the rules VOLT has for every typed address: `https` for the internet, no
redirects, never VOLT itself. For a device at home, or a program on the server, the plugin needs
`home_network` and sets `home_network: true` in the request. Let the owner say so with a tick.

While VOLT waits for a title or another service, somebody else can use the plugin. What was
read from storage before may have changed, so read it again before writing.

## Views

```json
{
  "title": "Requests",
  "intro": "Ask for a movie or show that isn’t here yet.",
  "search": { "label": "Find a movie or show", "placeholder": "Movies and shows from anywhere" },
  "refresh_seconds": 10,
  "sections": [{
    "title": "Your requests",
    "text": "…",
    "notice": { "text": "…", "tone": "warning" },
    "switch": { "label": "People can ask", "on": true, "action": "switch" },
    "empty": "You haven’t asked for anything yet.",
    "items": [{
      "title": "Dune", "subtitle": "Movie, 2021",
      "badge": { "text": "Ready to watch", "tone": "good" },
      "text": ["Asked: <time:1766000000000>"],
      "poster": true, "poster_url": "https://…",
      "actions": [
        { "label": "Watch", "description": "Watch Dune", "style": "primary", "open_title": "movie:0192…" },
        { "label": "Withdraw", "action": "withdraw", "values": { "id": 7 } }
      ]
    }]
  }]
}
```

- Everything but `title` is optional.
- `tone` is `neutral`, `good`, `warning` or `bad`. `style` is `secondary`, `primary` or `danger`.
- `<time:milliseconds>` becomes a date and time in the reader's own language and time zone.
- What people type in the search box arrives as `query.q`. On a TV, VOLT leads to its Search page
  instead, which has an on-screen keyboard.
- A switch sends `values.on`.
- `description` is what a screen reader says for the button. Name the item in it.
- `open_title` takes an `item` from `library.find`.
- Posters load from `https` addresses, and from what VOLT gave as `poster_url`.

A button with a `form` opens a dialog. Without fields it asks for a confirmation.

```json
{
  "title": "Link Radarr", "text": "…", "submit": "Connect", "danger": false,
  "action": "connect", "values": { "kind": "movie" },
  "fields": [
    { "name": "address", "kind": "address", "label": "Address", "required": true, "placeholder": "http://192.168.1.10:7878" },
    { "name": "quality", "kind": "choice", "label": "Quality", "value": "4", "choices": [{ "value": "4", "label": "HD-1080p" }] }
  ]
}
```

`kind` is `text`, `long_text`, `secret`, `address`, `choice` or `tick`. The action receives
`values` with the fields added. If it answers with an error, the dialog stays open with what was
typed. Never send a saved secret back as a field's `value`.

## Limits

| | |
| --- | --- |
| Memory | 64 MB |
| Work | a few seconds for each call |
| Waiting | 120 seconds, 30 requests and 30 title lookups for each call |
| Title lookups | 80 a minute for each person |
| Storage | 50,000 keys of up to 200 characters, 256 KB for a value, 32 MB together |

A plugin that goes over a limit or crashes is stopped, and the owner sees why under **Plugins**.
It cannot take the server down with it.

## In Rust

Build for `wasm32-unknown-unknown` with `crate-type = ["cdylib"]`. There is no
example plugin in this repository yet. `shared/crates/volt-test-support/src/plugin.rs` holds the
small plugin that VOLT's own tests use.

The types live in `server/crates/volt-plugin-api`, and VOLT's side in
`server/crates/volt-server-core/src/plugins`.
