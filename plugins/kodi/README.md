# Volt native video plug-ins

Volt runs compatible Kodi-format Python video add-ons on the server. The server starts a private Python worker, supplies its own xbmc, xbmcaddon, xbmcgui, xbmcplugin and xbmcvfs interfaces, and sends directory entries and playback sessions to Volt clients. Kodi software, its profile, and its JSON-RPC server are unnecessary.

## Server setup

Use Python 3.10 or newer and configure FFmpeg in Volt's playback settings. Volt uses python on Windows and python3 elsewhere. Set VOLT_PLUGIN_PYTHON to a Python or virtual-environment executable when using a dedicated environment. Some add-ons require native Python wheels. For the Daddy Live release tested here, install pycryptodomex and requests into that environment. The host resolves declared pure-Python add-on dependencies through enabled repository feeds. The built-in Omega feed supplies Python libraries and can be disabled in the Admin Centre.

## Admin Centre

1. Open **TV Guide**, enable Live TV, then select **Enable plug-in hosting → Manage repositories**.
2. Enter the [Team Crew repository page](https://team-crew.github.io/) and select **Add repository**. A direct repository ZIP URL or local ZIP file also works. For a source page with multiple ZIP links, select the specific ZIP. If a site blocks browser downloads, use the file picker.
3. Choose **Refresh repositories**. Search the catalogue for **The Crew** or **Daddy Live**, choose **Install**, then **Show to clients**. Volt downloads dependencies and stages the installation before publishing it. Repository and install status updates appear in the same panel.
4. Use **Hide from clients** to revoke browsing and new playback for an installed add-on. Enable, disable, or remove a repository to control its catalogue. Installed add-ons and their settings are retained when a repository is removed.

Installing a plug-in authorizes its Python code and dependencies to execute under the Volt service account. Use repositories you trust. Subprocess isolation separates Python state between invocations; it does not sandbox filesystem or network access. The server stores packages, settings, and its catalogue alongside its database under a .volt-plugins directory.

## Volt clients

Open **Live TV** and select a channel. Published video add-ons contribute channels from recognizable live television directories and entries explicitly marked as live. Volt indexes these directories in the background and updates the list while the guide is open. Add-ons that require interactive confirmation before listing their channels are skipped. Movies, episodes and replay directories are excluded when identified by the add-on.

Matching channel names share a single entry. On selection, Volt tries the available streams for that name until FFmpeg produces video transport data or the startup window expires. Supported player, source and provider dialogs start with the add-on’s preferred choice and can fall through to other choices. Once the stream starts, Volt keeps that provider for the session. One playback at a time is available per host. Account, profile and conversion permissions apply.

The worker sources are embedded in the Volt server binary. Rebuild the server and client bindings using the repository's release workflow to distribute these changes.

