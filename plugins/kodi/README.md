# Volt native video plug-ins

Volt runs compatible Kodi-format Python video add-ons on the server. The server starts a private Python worker, supplies its own xbmc, xbmcaddon, xbmcgui, xbmcplugin and xbmcvfs interfaces, and sends directory entries and playback sessions to Volt clients. Kodi software, its profile, and its JSON-RPC server are unnecessary.

## Server setup

Use Python 3.10 or newer and configure FFmpeg in Volt's playback settings. Volt uses python on Windows and python3 elsewhere. Set VOLT_PLUGIN_PYTHON to a Python or virtual-environment executable when using a dedicated environment. Some add-ons require native Python wheels, such as pycryptodomex or requests; install them into that environment. The host resolves declared pure-Python add-on dependencies through your repositories and Kodi's library feed, which supplies Python libraries only and can be turned off on the Kodi add-ons page.

Volt ships no add-ons and no third-party repositories. You choose every repository yourself.

## Admin Centre

1. In Server settings, open **Kodi add-ons** and select **Enable plug-in hosting** the first time.
2. Paste a repository link and select **Add repository**. The link can be the repository's ZIP, the web page or folder that links to it, its addon.xml, or a feed's addons.xml. The server downloads it, so sites that block browser downloads still work. You can also choose a repository ZIP from your device.
3. Volt loads the repository's video add-ons straight away. Select **Install** on one. Volt downloads its dependencies, stages the installation and publishes it, so it appears on every Volt home screen as soon as it finishes.
4. Each installed add-on has two switches: **Available to people** controls browsing and new playback, and **Show on Volt home screen** controls its Home row. **Check for updates** reloads your repositories, and an **Update** button appears on add-ons with a newer version. Turning off or removing a repository hides its catalogue; installed add-ons and their settings are kept.

Installing a plug-in authorizes its Python code and dependencies to execute under the Volt service account. Use repositories you trust. Subprocess isolation separates Python state between invocations; it does not sandbox filesystem or network access. The server stores packages, settings, and its catalogue alongside its database under a .volt-plugins directory.

## Volt clients

Each published add-on gets a row on **Home** with the entries from its first page, loaded by the server in the background. Select a folder to open it on its own page, select an item to play it, or select **Open** beside the row to see the whole add-on. Every step is a page in the app's history, so **Back** on a TV remote returns one step. Add-ons that ask a question before they list anything show a single **Open** card instead. Add-on rows appear whether or not Live TV is turned on.

**Live TV** also lists channels from recognizable live television directories and entries explicitly marked as live. Volt indexes these directories in the background and updates the list while the guide is open. Add-ons that require interactive confirmation before listing their channels are skipped. Movies, episodes and replay directories are excluded when identified by the add-on.

Matching channel names share a single entry. On selection, Volt tries the available streams for that name until FFmpeg produces video transport data or the startup window expires. Supported player, source and provider dialogs start with the add-on’s preferred choice and can fall through to other choices. Once the stream starts, Volt keeps that provider for the session. One playback at a time is available per host. Account, profile and conversion permissions apply.

The worker sources are embedded in the Volt server binary. Rebuild the server and client bindings using the repository's release workflow to distribute these changes.

