# Talking to a VOLT server

This page is for people who write a program that talks to a VOLT server. It covers the GraphQL API, sign-in, API keys, playback addresses and the Jellyfin-compatible routes. [Webhooks](webhooks.md) have their own page.

There is no public release yet, and the API can still change. There is no promise of stability between versions. The sign-in and device rules are under revision.

In the examples, `http://SERVER:7070` stands for your server's address.

## Which one to use

| You want to | Use |
| --- | --- |
| Write an app or script for VOLT | GraphQL |
| Use an app or script that was made for Jellyfin | The [Jellyfin-compatible routes](#jellyfin-compatible-routes) |
| Be told when something happens | [Webhooks](webhooks.md) |
| Add pages or functions to the server itself | A [plugin](../plugins/README.md) |

## GraphQL

| Address | What it does |
| --- | --- |
| `POST /graphql` | Queries and mutations. |
| `GET /graphql` as a WebSocket | Subscriptions. |
| `GET /api/volt/handshake` | Says that this is a VOLT server, and whether your device is approved. Needs no headers. |

An operation can have up to 64 fields at its top level.

### Headers

| Header | Value |
| --- | --- |
| `Content-Type` | `application/json` |
| `X-Volt-Client` | Your device's token. Browsers use the `volt_client` cookie. |
| `Authorization` | `Bearer` and an access token or API key. |

A WebSocket can send the same two tokens as headers, or as `clientToken` and `accessToken` in the connection's first message.

### Sign in from a new app

1. Ask for access. Use the same `clientDeviceId` every time.

   ```graphql
   mutation {
     requestClientAuthorization(input: {
       clientDeviceId: "my-script-1", name: "My script", platform: "script"
     }) { state pairingCode clientToken pollAfterSeconds }
   }
   ```

   Keep `clientToken` and send it as `X-Volt-Client` from now on.

2. If `state` is `PENDING`, show `pairingCode`. Somebody approves it under **Devices** in server admin, or with `volt clients approve CODE` on the server. Ask `clientAuthorizationStatus` until the device is approved, and wait `pollAfterSeconds` between requests.

3. Sign in:

   ```graphql
   mutation SignIn($username: String!, $password: String!) {
     signIn(input: {
       username: $username, password: $password,
       device: { clientDeviceId: "my-script-1", name: "My script", platform: "script" }
     }) { accessToken refreshToken viewer { username role } }
   }
   ```

4. Send `accessToken` in the `Authorization` header. When it runs out, `refreshSession` gives you a new one.

If the account uses two-step verification or a PIN, add `twoFactorCode` or `pin` to the `input` of `signIn`.

### Errors

GraphQL errors carry a code in `extensions.code`.

| Code | Meaning |
| --- | --- |
| `CLIENT_NOT_AUTHORIZED` | The device isn't approved, or its token is missing. The HTTP status is 401. |
| `UNAUTHENTICATED` | Nobody is signed in, or the sign-in has ended. |
| `FORBIDDEN` | This person may not do that. |

### Look through the schema

The server describes its own schema. Send an introspection query with an approved device's token, from any GraphQL tool that can add headers. At the moment `/playground` on the server also serves a GraphQL explorer. That page is under revision.

The repository holds no copy of the schema. It is built from the Rust code in `server/crates/volt-server-api/src`, with a file or folder for each area. The three starting points are `QueryRoot`, `MutationRoot` and `SubscriptionRoot`.

## API keys

An API key is a password for a program. Only the owner can make one, under **General** in server admin, in **Keys for other apps**.

- A key can do everything the owner can. Treat it like the owner's password, and make one for each app.
- The full key is shown once. Removing it stops it at once.
- The matching GraphQL fields are `apiKeys`, `createApiKey` and `revokeApiKey`.
- Send it as `Authorization: Bearer KEY`.
- A key replaces the sign-in, not the device approval. `/graphql` still needs an approved `X-Volt-Client`. The Jellyfin-compatible routes don't.

## Playback addresses

You never build a media address yourself. Ask for one:

1. `startPlaybackForPlayable` takes a title, such as `movie:<id>`, and a description of what your player can play. The server decides whether to send the file as it is or to convert it.
2. The answer has a `session`, a `lease` with the time it runs out, and `delivery` with the addresses.
3. While playing, call `reportPlaybackProgress`. `pingPlaybackSession` keeps a paused session alive. Finish with `endPlaybackSession`.

| Address | What it is |
| --- | --- |
| `/media/leases/{lease}/file` | The original file. |
| `/media/leases/{lease}/master.m3u8` and `variant.m3u8` | HLS playlists, for streams the server prepares. |
| `/media/leases/{lease}/segments/...` and `subtitles/...` | What the playlists and players load. |

These need an approved device. For screens that can't send a token, such as a Chromecast, the server gives out `/media/receivers/{lease}/...` instead. A lease address stops working when playback ends. [How VOLT protects a server](../security/README.md#streams) says more about leases.

## Jellyfin-compatible routes

VOLT answers many of the addresses that Jellyfin's server has, so that apps made for Jellyfin can sign in, browse and play. Enter the VOLT server's address in the app and sign in with a VOLT account.

This is a way in for existing apps, not a full copy of Jellyfin's API. Some routes are missing or answer with less. For a new app, use GraphQL.

- The routes are listed in `server/crates/volt-server-api/src/jellyfin_compat_routes.rs`. Most of the code behind them is in the files next to it that end in `_compat.rs`.
- They cover, among others, system information, people and sign-in, items, shows, films, music, video and audio streams, live TV, sessions, SyncPlay, playlists and Quick Connect, plus the WebSocket at `/socket`.
- `GET /System/Info/Public` needs no sign-in. Most other routes do.
- They accept an access token or API key as `Authorization: Bearer`, as `Authorization: MediaBrowser Token="..."`, as `X-Emby-Token` or `X-MediaBrowser-Token`, or as `api_key` in the address. Prefer a header, because addresses end up in logs.
- They don't need device approval. The [security page](../security/README.md#jellyfin-apps) explains what that means for your server.

For example, with an API key:

```sh
curl -H "Authorization: Bearer $VOLT_API_KEY" http://SERVER:7070/System/Info
```
