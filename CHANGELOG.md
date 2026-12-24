# Changelog

This page lists the changes that people who use VOLT will notice. It follows [Keep a Changelog](https://keepachangelog.com/).

VOLT has no public release yet, so everything is under "Unreleased". The list covers the larger changes, not every fix.

## Unreleased

### Added

**Watching and listening**

- Choose which version of a film plays when there is more than one.
- Mark titles, seasons and whole shows as watched, and rate them.
- Cast lists and pages for people.
- Edit collections and playlists in the player, and play a playlist in order.
- Books and audiobooks as a kind of library.
- Watch together with others, also from Jellyfin apps.
- Send a title to a Chromecast, an AirPlay TV or another VOLT screen, and use the phone as its remote.
- Download titles to an Android phone, iPhone or iPad and play them without the server.
- Alerts for new episodes, finished recordings and server problems, in the player and on your devices.
- Trakt: connect an account to keep watch history in step.
- The player and server admin in German, Spanish, French and Brazilian Portuguese. The translations were made by machine.
- YouTube libraries with channel pictures and upload dates.

**Apps**

- Apps for Apple TV, Roku, Samsung, LG and VIDAA TVs. For now you install them yourself.
- Native players in the Android, iPhone, iPad and Mac apps.
- Apps made for Jellyfin can sign in, browse and play.

**For server owners**

- A guided setup after creating the owner account, and a [setup guide](docs/setup-guide.md).
- Remote access with free certificates, a private network, your own certificate or your own proxy.
- Backups on a schedule, with download, upload and restore.
- Invite links and password reset links.
- Choose which libraries each person sees.
- Two-step sign-in and PINs for accounts.
- Optional single sign-on through OpenID Connect.
- Plugins that are installed from a zip, with a list of what each one may do.
- Kodi add-ons from a repository link.
- Webhooks for other programs, Discord and Slack.
- API keys for other programs.
- Stop somebody's stream with a message, and see statistics.
- A **Titles & artwork** page to fix wrong matches, with TMDB as a source.
- A notice when a newer version exists.
- Installers for Windows, a macOS server and player, Android packages and a Docker image, with licence notices in each package.
- FFmpeg is included in the Windows and Mac server downloads.

### Changed

- Every page of the player and server admin has the same look for buttons, fields and headings.
- The player has new controls and new menus for subtitles, quality and settings.
- Server admin has new pages for people, libraries, tasks and settings.
- More people can watch at once.
- Browsers play MP4 and WebM files directly when they can, instead of having the server convert them.
- Titles start in the viewer's languages.
- Large libraries load faster in Jellyfin apps.
- VOLT says when FFmpeg is missing, and keeps new files waiting until it is there.
- The API now declares long numbers, such as times and file sizes, as `Long` instead of `Int`. The numbers sent are the same.
- Live TV, viewing history and play statistics have typed API fields. The older untyped fields still work and are marked as deprecated.
- `volt --help` explains every command and option.

### Fixed

- Log files no longer contain colour codes.
- HDR films are converted on an NVIDIA graphics card when FFmpeg includes libplacebo. Before, the processor did it, often too slowly for 4K films.
- The check for decoding on a graphics card no longer fails on every server, so cards that can decode a film are now used for it.
- Playback continues where you left off, on the TV and in browsers.
- Subtitles that never appeared.
- Several faults on servers that use PostgreSQL.
- The Windows server can be updated while it runs.
- A changed job schedule is kept after a restart.
- Dead ends when signing in with a PIN or two-step sign-in.

### Removed

- The Games library and its emulators, until the legal side has been checked. A Games library that already exists is kept, but VOLT doesn't scan or show it.
- Built-in requests for films and shows. They become a plugin of their own.

### Security

- Permissions on the server are stricter, and first setup works only on the server's own computer.
- Visitors who come through a proxy never count as the server's own computer.
- The server limits which addresses it contacts in the home network.
- Native apps require `https` for servers on the internet.
- Packages with known security problems are updated. One of them let a signed-in person stop the server with a single crafted request.
