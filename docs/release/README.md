# Releasing VOLT

This page is for maintainers. It says how VOLT's packages are built, what the builds need, and how to publish a release.

**No release has been published yet**, and the repository has no version tags.

`.github/workflows/release.yml` builds every package. It only publishes when a maintainer tags a version and then publishes the draft release.

| Trigger | What happens |
| --- | --- |
| Pull request that touches packaging | Builds and smoke-tests every package. Download them from the workflow run's **Artifacts**. Android APKs use a throwaway key and carry `-ci-test-key` in their names. |
| **Actions → Release → Run workflow** | Same build, optionally stamped with the version you enter. Nothing is published. |
| Push a tag such as `v0.1.0` | Builds everything and creates a **draft** GitHub release with the packages and `SHA256SUMS.txt`. Nobody can see a draft until you publish it. |
| Publish the draft release | Builds the Docker image for amd64 and arm64 and pushes `ghcr.io/volt-media/volt-media-player:<version>`, plus `:<major.minor>` and `:latest` for non-prerelease versions. |

## Which workflow builds what

| Workflow | What it does |
| --- | --- |
| `tests.yml` | Runs the server, player, server admin, Kodi add-on, TV app and browser tests. It also builds the Samsung, LG and Roku packages and keeps them as artifacts of the run. They aren't part of a release. |
| `native-apps.yml` | Builds the Android, Mac, iPhone, iPad, Windows and Linux apps and tests that they start. |
| `apple-tv.yml` | Builds the Apple TV app and tests it in a simulator. |
| `release.yml` | Builds, installs and checks the packages below, and creates the draft release. |

## Packages

| Platform | Files |
| --- | --- |
| Windows | `Volt-Server-<v>-x64.msi`, `Volt-Server-<v>-x64-setup.exe`, `Volt-Player-<v>-x64.msi`, `Volt-Player-<v>-x64-setup.exe`, and the portable `Volt-Windows-Server.zip` and `Volt-Windows-Client.zip` |
| macOS | `Volt-Player-<v>-macOS-universal.dmg` and `Volt-Server-<v>-macOS-universal.tar.gz` (Apple silicon and Intel) |
| Android | `Volt-Android-Phone-<v>.apk` and `Volt-Android-TV-<v>.apk` to sideload, plus `.aab` bundles for Google Play |
| Docker | `ghcr.io/volt-media/volt-media-player` for `linux/amd64` and `linux/arm64`, with FFmpeg, Python for Kodi add-ons and Meilisearch included |

The Windows and macOS servers and the Docker image bundle the pinned Meilisearch from `tools/meilisearch/pin.json`, checked against its SHA-256. The Windows and macOS servers also bundle the pinned FFmpeg from `tools/media-tools/pin.json`, checked in the same way.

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

## Windows signing

`packaging/windows/sign.ps1` signs VOLT's own programs, both installers and the uninstaller. Meilisearch and the .NET files keep their makers' signatures, if any.

| Build | Signed with |
| --- | --- |
| Pull request or manual run | A throwaway certificate that Windows doesn't trust. It proves that every file gets signed. |
| Tag, with signing set up | Your certificate. The build stops if a file isn't correctly signed. |
| Tag, without signing set up | Nothing. The build warns, and Windows shows "Unknown publisher" when people install VOLT. |

Signing isn't set up yet: the first release is planned to go out unsigned, and the README tells users what Windows will show. Remove that note from the README once signing is on.

To turn signing on, set these under **Settings → Secrets and variables → Actions → Variables**. None of them is a password.

| Variable | Used for |
| --- | --- |
| `AZURE_CLIENT_ID`, `AZURE_TENANT_ID`, `AZURE_SUBSCRIPTION_ID` | Signing in to Azure, for either option below |
| `ARTIFACT_SIGNING_ENDPOINT`, `ARTIFACT_SIGNING_ACCOUNT`, `ARTIFACT_SIGNING_PROFILE` | [Microsoft Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/quickstart). The endpoint looks like `https://eus.codesigning.azure.net`. |
| `AZURE_KEY_VAULT_URL`, `AZURE_KEY_VAULT_CERTIFICATE` | A certificate you bought, kept in Azure Key Vault Premium |

To let the workflow sign in without a stored password:

1. In Microsoft Entra ID, register an app and add a federated credential for GitHub Actions. Choose this repository, entity type **Environment**, and the name `windows-signing`.
2. For Artifact Signing, give the app the **Artifact Signing Certificate Profile Signer** role on the signing account. For Key Vault, give it **Key Vault Reader** and **Key Vault Crypto User**.
3. In GitHub, open **Settings → Environments → windows-signing** and limit it to `v*` tags.

Signing removes the "Unknown publisher" label. SmartScreen can still warn about a new release until enough people have installed VOLT.

## Licences and notices

- `cargo xtask web build` writes `THIRD-PARTY-NOTICES.txt` with every Rust crate, web package and bundled program in the server and web apps. Run `cargo xtask licenses` to write it on its own.
- Crates and web packages are found automatically. Programs that VOLT bundles in other ways, such as Meilisearch, are listed in `packaging/licenses/components.json`. A test fails if the Meilisearch or FFmpeg version there is out of date.
- FFmpeg is a separate program under the GPL, so its licence and a link to its source code travel with it in `resources/media-tools/licenses`. Only pin GPL builds. `tools/fetch-media-tools.py` refuses builds with "nonfree" parts or libfdk-aac, because those may not be passed on.
- The Android apps carry their own list. The build stops when a new library group appears, so its licence gets checked.
- VOLT's own `LICENSE` files are copied from the repository root into every package. Tagged builds stop if there is none.

## Updating FFmpeg

1. In `tools/media-tools/pin.json`, set the version, download address, SHA-256, source and build page for each platform.
2. Set the same versions and sources in `packaging/licenses/components.json`.
3. Open a pull request. The release checks install the packages on Windows and macOS and play and convert a film with them.

## Update notices

Servers ask GitHub for this repository's published releases once a day and tell admins when a newer one exists. Drafts are never offered. Prereleases are offered only to servers that run a prerelease. Tags must look like `v0.2.0`, or servers ignore them. Admins can switch the check off under **About & updates**, and `VOLT_UPDATE_CHECK_ENABLED=false` switches it off for a whole deployment.

## Cutting a release

1. Set `version` in the root `Cargo.toml` to the new version. The workflow warns if the tag and Cargo version differ.
2. Tag the commit and push the tag: `git tag v0.1.0 && git push origin v0.1.0`.
3. Wait for the **Release** workflow to finish and check its warnings (an unsigned-package warning is expected until Windows signing is set up), then open the draft under **Releases**. Install a few packages and check them.
4. Select **Publish release**. Publishing starts the Docker push, and servers start telling their admins about the update.

Tags with a suffix, such as `v0.2.0-beta.1`, become prereleases and don't move the `latest` Docker tag. MSI files use the numeric part of the version. Android version codes are `MMmmpp` followed by two digits that put prereleases before the final build.
