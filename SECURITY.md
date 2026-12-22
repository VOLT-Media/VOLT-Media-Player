# Security policy

This page is for anyone who finds a security problem in VOLT. It says how to report it, what to include and what is in scope.

## Report a problem privately

Please don't describe a vulnerability in a public issue, pull request or discussion.

1. Open the repository's **Security** tab on GitHub.
2. Select **Report a vulnerability** and fill in the form. Only you and the maintainers can see the report.

If the button isn't there, open a normal issue that only asks for a private way to report a security problem. Leave out all details.

## What to include

- What someone could do with the problem, and what they need first: no account, an account, or access to the server's own computer or home network.
- The commit you tested. The version is on **About & updates** in server admin.
- How the server runs (Windows, macOS, Docker or built from source), which database it uses and which **Remote access** choice is on.
- The steps to see the problem, on a server you own.
- Logs or screenshots if they help. Remove passwords, tokens, API keys and private addresses first.

Only test servers that are yours, or that you have permission to test.

## Supported versions

VOLT has no public release yet. Only the latest code on the `main` branch gets security fixes.

## Scope

In scope:

- the server, its GraphQL API and its Jellyfin-compatible routes
- the web player and server admin
- the apps, installers and Docker image that are built from this repository
- the plugin system, when a plugin gets more than its permissions allow

Out of scope:

- Kodi add-ons and plugins made by others. Kodi add-ons run as normal programs under the server's account, as [their page](plugins/kodi/README.md) explains. Install only what you trust.
- Someone who already controls the server's computer or the account VOLT runs under.
- Bundled programs such as FFmpeg and Meilisearch, unless the way VOLT uses them causes the problem. Please report other problems to their makers.

[How VOLT protects a server](docs/security/README.md) describes the security model as it works today.
