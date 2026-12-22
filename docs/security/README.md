# How VOLT protects a server

This page describes the security model as the code works today. It is for server owners who want to know what they are switching on, and for people who work on VOLT. To report a problem, see the [security policy](../../SECURITY.md).

**Under revision:** the sign-in rules are being changed. That covers device approval, which accounts are listed before sign-in, limits on failed sign-ins, password rules and security headers on the web pages. This page describes them only in general terms.

## Two checks: the device and the person

VOLT's own API asks two questions about each request.

| Question | How the request answers |
| --- | --- |
| Is this an approved device? | The `volt_client` cookie in a browser, or the `X-Volt-Client` header in an app. If both are there, the header counts. |
| Who is signed in? | `Authorization: Bearer` with an access token. |

### Devices

A new device asks for access and shows a code. Somebody who may manage devices approves it under **Devices** in server admin, or with `volt clients approve CODE` on the server. A device is pending, approved, denied or revoked. Revoking a device also ends its sign-ins. The server stores only a hash of each device's token.

- An invite link or password reset link that works also approves the device it is opened on.
- A browser on the server's own computer is approved by itself during first setup, and later for as long as the owner trusts that computer in the settings.
- Without an approved device, the GraphQL API answers only what is needed to ask for approval or to use an invite or reset link. Everything else gets the error `CLIENT_NOT_AUTHORIZED`.
- VOLT's own data addresses, such as `/artwork`, `/media` and `/api/volt/...`, check the device too. The exceptions are the first handshake and the receiver addresses described under [Streams](#streams).
- Open WebSocket connections are checked again with every message, so a revoked device or sign-in stops working there as well.

Anyone who can reach the server can load the files of the web player and server admin. They contain no data about the server's library or people.

### Sign-ins

A sign-in is a session that the server keeps. Signing out or revoking a session ends it on the server. People can add two-step sign-in and a PIN to their account. The owner can also connect an OpenID Connect provider for single sign-on, and passwords keep working next to it.

### Jellyfin apps

Apps made for Jellyfin can't ask for device approval. The [Jellyfin-compatible routes](../api/README.md#jellyfin-compatible-routes) therefore rely on the person's sign-in and don't require an approved device. A device that was denied or revoked is still refused. A server that can be reached from the internet can be reached on these routes as well, so give every account a strong password.

## The owner and first setup

A server has one owner. The owner is always an administrator and can't be demoted, disabled or deleted. Ownership can be handed to somebody else.

The owner account can be created only while the server has no accounts, and only in one of these ways:

- in a browser on the server's own computer
- with `volt users bootstrap-owner` on the server

A request that came through a proxy never counts as the server's own computer.

## Roles and permissions

| Role | May do |
| --- | --- |
| User | Use the libraries they were given and manage their own account. |
| Operator | Also see and manage the server's operation, make backups and restart the server. |
| Admin | Everything except what is kept for the owner. |
| Owner | Everything. |

These are for the owner alone: API keys, webhooks, plugins, single sign-on, remote access, the Trakt connection of the server, the rules for who may connect, and downloading, uploading or restoring a backup.

An account can get single permissions on top of its role, for example to manage people or to look after one library. It also has limits of its own: watching away from home, playing, downloading, converting video, and how many sign-ins may be active.

The rules are written as [Cedar](https://www.cedarpolicy.com/) policies in `server/crates/volt-server-core/src/authz/policies/default.cedar`. The service next to them, `authz/service.rs`, makes the decisions. [ADR 0001](../ADR/0001-authorization-framework.md) says why.

## Libraries and age limits

- Each person sees the libraries they were given. An account created without a choice gets all of them.
- An account can belong to an age group: adult, older teen, younger teen or kid. Every group except adult has a highest rating.
- These groups also hide titles that have no rating, or one that VOLT doesn't recognise. That can be switched off for an account.

The server applies these rules to lists, search and playback, and again while a stream is being read.

## At home and away from home

VOLT treats an address as **at home** if it is the server's own computer, a private address, a link-local address or an IPv6 unique local address. Every other address is **away from home**. Addresses that Tailscale gives out (`100.64.0.0/10`) are not private addresses in this sense, so they count as away.

The difference decides whether an account without permission to watch away from home may connect, and whether the bitrate limit for the internet applies. First setup is stricter: it needs the server's own computer.

### Behind a proxy

A reverse proxy hides where a visitor comes from, so VOLT reads the address that the proxy reports.

- It reads `X-Forwarded-For` or `X-Real-IP` only if the proxy itself is on the server's computer or in the home network. From anywhere else these headers are ignored.
- From `X-Forwarded-For` it takes the last entry, which is the one the nearest proxy added.
- If the proxy reports no usable address, or the server's own, the visitor counts as away from home.
- `X-Forwarded-Proto: https` tells VOLT that the visitor's connection is encrypted.

Set up the proxy to send `X-Forwarded-For` and `X-Forwarded-Proto`.

## Remote access

Watching away from home is off until the owner turns it on. The [README](../../README.md#watch-away-from-home) compares the choices. VOLT's normal port, 7070, isn't encrypted, so it should never be opened to the internet. Certificates and their private keys are in the `remote-access` folder next to the database.

## Streams

Playing a title creates a **lease**: a random address for one title and one person. The address stops working when playback ends or the lease runs out.

| Address | Who can use it |
| --- | --- |
| `/media/leases/{lease}/...` | An approved device. |
| `/media/receivers/{lease}/...` | Screens that can't sign in, such as a Chromecast or an AirPlay TV, and Jellyfin apps. The random address is the key, so it should be treated like a password. It works only for leases that were started for such a screen or app. |

On every read, the server checks that the person is still signed in, may still play, and may still see the title.

## Connections the server makes

Webhooks, Trakt, single sign-on and plugins contact other services through one guard, `server/crates/volt-server-core/src/integrations/outbound.rs`:

- only `http` and `https`, and only `https` on the internet
- addresses in the home network only where the owner allowed it
- never link-local, cloud metadata, multicast or reserved addresses, and never VOLT itself
- the name is looked up once, and the connection goes to exactly that address
- redirects are not followed, and size and time are limited

Other parts of the server have their own rules. Live TV sources, for example, are checked in `live_tv/network.rs`.

Kodi add-ons are different. They are Python programs that run under the server's account, with its access to files and the network. See [Kodi add-ons](../../plugins/kodi/README.md).

## Backups

A backup is one `.voltbackup` file with the database, uploaded pictures, Kodi add-ons, remote access settings and, if you choose, artwork. It doesn't contain films, shows, music, recordings, or certificates and their keys.

- **A backup isn't encrypted.** It holds every account and the server's stored secrets. Keep it somewhere only you can open.
- Downloading or restoring a backup asks for the owner's password again.
- Before restoring, VOLT saves the current data. If the restored data can't be opened, it goes back to what was there.
- By default VOLT makes a backup each day and keeps the last seven, in the `backups` folder next to the database.
- This works for SQLite only. With PostgreSQL, use tools such as `pg_dump` and copy the server's data folder.

## Metrics

`/metrics` is off unless `VOLT_METRICS_EXPORT_ENABLED` is set. When it is on, it answers the server's own computer, or requests that carry the token set in `VOLT_METRICS_EXPORT_BEARER_TOKEN`.
