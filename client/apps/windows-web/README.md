# VOLT for Windows

Open `Volt.exe` from the Windows web client package. Keep its published files together. On first launch, enter the VOLT server address and choose **Connect**. The local server address defaults to `http://127.0.0.1:7070`.

The Windows app embeds the server's existing `/player/` website using the Microsoft Edge WebView2 Runtime. It uses the site's sign-in and playback flows and keeps WebView2 data under `%LOCALAPPDATA%\VOLT\WindowsWeb`.

Use **Server → Change server** to switch servers or **Server → Open player** to reload the configured player. You can enter a server base URL or its full `/player/` URL. From the command line, use `Volt.exe --configure` to open the server dialog or `Volt.exe --server https://volt.example.com` to set and open a server directly.

Set `VOLT_WINDOWS_WEB_DATA_DIRECTORY` to use a separate settings directory and WebView2 profile. The package smoke test uses this option to isolate its settings from your regular VOLT session.

## Build

With the .NET 10 SDK installed, run `./build.ps1 -OutputDirectory <path>` from this directory to publish a self-contained x64 launcher. Pass `-Runtime win-arm64` to publish for Arm64. Pass `-FrameworkDependent` to produce a smaller package for machines with the .NET 10 Desktop Runtime installed.

## Smoke test

With the VOLT server running and WebView2 available in an interactive Windows session, run `./_ci/run-packaged-native-smoke.ps1 -ClientPath <path-to-Volt.exe>` from the repository root. Pass `-Server <URL>` to use a server other than `http://127.0.0.1:7070`.
