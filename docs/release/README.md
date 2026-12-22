# Releasing VOLT

`.github/workflows/release.yml` builds every package. It only publishes when a maintainer tags a version and then publishes the draft release.

| Trigger | What happens |
| --- | --- |
| Pull request that touches packaging | Builds and smoke-tests every package. Download them from the workflow run's **Artifacts**. Android APKs use a throwaway key and carry `-ci-test-key` in their names. |
| **Actions → Release → Run workflow** | Same build, optionally stamped with the version you enter. Nothing is published. |
| Push a tag such as `v0.1.0` | Builds everything and creates a **draft** GitHub release with the packages and `SHA256SUMS.txt`. Nobody can see a draft until you publish it. |
| Publish the draft release | Builds the Docker image for amd64 and arm64 and pushes `ghcr.io/volt-media/volt-media-player:<version>`, plus `:<major.minor>` and `:latest` for non-prerelease versions. |

## Packages

| Platform | Files |
| --- | --- |
| Windows | `Volt-Server-<v>-x64.msi`, `Volt-Server-<v>-x64-setup.exe`, `Volt-Player-<v>-x64.msi`, `Volt-Player-<v>-x64-setup.exe`, and the portable `Volt-Windows-Server.zip` and `Volt-Windows-Client.zip` |
| macOS | `Volt-Player-<v>-macOS-universal.dmg` and `Volt-Server-<v>-macOS-universal.tar.gz` (Apple silicon and Intel) |
| Android | `Volt-Android-Phone-<v>.apk` and `Volt-Android-TV-<v>.apk` to sideload, plus `.aab` bundles for Google Play |
| Docker | `ghcr.io/volt-media/volt-media-player` for `linux/amd64` and `linux/arm64`, with FFmpeg, Python for Kodi add-ons and Meilisearch included |

The Windows and macOS servers and the Docker image bundle the pinned Meilisearch from `tools/meilisearch/pin.json`, checked against its SHA-256.

## Secrets

Add these under **Settings → Secrets and variables → Actions**.

| Secret | Needed for | Without it |
| --- | --- | --- |
| `ANDROID_KEYSTORE_BASE64` | Release-signed Android packages (`base64 -w0 volt.jks`) | Tagged releases fail. Pull requests use a throwaway key. |
| `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD` | The keystore above | |
| `VOLT_SMG_REGISTRATION_SECRET` | Lets fresh servers enroll with SMG metadata | Servers build without it, and fresh databases can't enroll. |
| `VOLT_TMDB_API_KEY` | Posters, details and cast from TMDB when SMG has no match | Each server owner has to enter their own free TMDB key under **Titles & artwork**. |
| `MACOS_CERTIFICATE_P12_BASE64`, `MACOS_CERTIFICATE_PASSWORD`, `MACOS_SIGN_IDENTITY` | Developer ID signing of the macOS app and server | The app is ad-hoc signed. Users right-click it and select **Open** the first time. |
| `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` | Notarizing the DMG (also needs the certificate) | The DMG is not notarized. |

Keep the Android keystore safe. Every future update must be signed with the same key, or Android refuses to install it over the old version.

The Windows packages are not Authenticode-signed yet, so SmartScreen warns on first run.

## Cutting a release

1. Set `version` in the root `Cargo.toml` to the new version. The workflow warns if the tag and Cargo version differ.
2. Tag the commit and push the tag: `git tag v0.1.0 && git push origin v0.1.0`.
3. Wait for the **Release** workflow to finish, then open the draft under **Releases**. Install a few packages and check them.
4. Select **Publish release**. Publishing starts the Docker push.

Tags with a suffix, such as `v0.2.0-beta.1`, become prereleases and don't move the `latest` Docker tag. MSI files use the numeric part of the version. Android version codes are `MMmmpp` followed by two digits that put prereleases before the final build.
