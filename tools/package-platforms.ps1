[CmdletBinding()]
param(
    [ValidateSet('WindowsClient', 'WindowsServer', 'AndroidMobile', 'AndroidTV', 'Samsung', 'LG', 'VIDAA')]
    [string[]]$Target = @('WindowsClient', 'WindowsServer', 'AndroidMobile', 'AndroidTV', 'Samsung', 'LG', 'VIDAA'),
    [ValidateSet('debug', 'release')][string]$AndroidMode = 'debug',
    # A folder with ffmpeg.exe and ffprobe.exe to use instead of the pinned FFmpeg.
    [string]$MediaToolsDirectory,
    [string]$TrailerToolsDirectory,
    [switch]$DevelopmentSigned,
    [switch]$UseExistingServerBuild,
    # Stamped on the Windows executables, for example 0.1.0.
    [string]$Version,
    # Defaults to a new timestamped folder under .tmp/packages.
    [string]$OutputDirectory,
    # Skip downloading the pinned Meilisearch binary into the server package.
    [switch]$SkipSearchEngine,
    # Skip downloading the pinned FFmpeg into the server package.
    [switch]$SkipMediaTools
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$output = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory) } else { Join-Path $repo ".tmp\packages\$stamp" }
$versionArguments = [System.Collections.Generic.List[string]]::new()
if ($Version) { $versionArguments.Add("-p:Version=$Version") }
New-Item -ItemType Directory -Path $output -Force | Out-Null
function Run([string]$Executable, [string[]]$Arguments) {
    & $Executable @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Executable failed with exit code $LASTEXITCODE" }
}
function CopyFolder([string]$Source, [string]$Destination) {
    if (!(Test-Path -LiteralPath $Source -PathType Container)) { throw "Missing folder: $Source" }
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    Get-ChildItem -LiteralPath $Source -Force | Copy-Item -Destination $Destination -Recurse -Force
}
# Each package carries VOLT's licence, its third-party notices and the .NET notices.
function AddLicenses([string]$Destination, [string]$Project) {
    $notices = 'resources/web/THIRD-PARTY-NOTICES.txt'
    if ($Project -eq 'server') {
        if (!(Test-Path $notices)) { throw "Missing $notices. Run cargo xtask web build first." }
        Copy-Item -LiteralPath $notices -Destination $Destination
    }
    Get-ChildItem -Path $repo -File -Filter 'LICENSE*' | Copy-Item -Destination $Destination
    $folder = Join-Path $Destination 'licenses'
    New-Item -ItemType Directory -Path $folder -Force | Out-Null
    $dotnet = Split-Path (Get-Command dotnet).Source
    Copy-Item -LiteralPath (Join-Path $dotnet 'LICENSE.txt') -Destination (Join-Path $folder 'dotnet-license.txt')
    Copy-Item -LiteralPath (Join-Path $dotnet 'ThirdPartyNotices.txt') -Destination (Join-Path $folder 'dotnet-third-party-notices.txt')
    if ($Project -eq 'player') {
        [xml]$csproj = Get-Content -LiteralPath 'client/apps/windows-web/Volt.Windows.csproj' -Raw
        $version = ($csproj.Project.ItemGroup.PackageReference | Where-Object Include -eq 'Microsoft.Web.WebView2').Version
        $packages = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { Join-Path $HOME '.nuget/packages' }
        $webview = Join-Path $packages "microsoft.web.webview2/$version"
        Copy-Item -LiteralPath (Join-Path $webview 'LICENSE.txt') -Destination (Join-Path $folder 'webview2-license.txt')
        Copy-Item -LiteralPath (Join-Path $webview 'NOTICE.txt') -Destination (Join-Path $folder 'webview2-notice.txt')
    }
}
function SignFiles([string]$Folder, [string[]]$Names) {
    & (Join-Path $repo 'packaging/windows/sign.ps1') @($Names | ForEach-Object { Join-Path $Folder $_ })
}
function ZipFolder([string]$Folder) {
    Compress-Archive -LiteralPath $Folder -DestinationPath "$Folder.zip" -CompressionLevel Fastest
}
Push-Location $repo
try {
    if ($Target -contains 'WindowsClient') {
        $destination = Join-Path $output 'Volt-Windows-Client'
        & ./client/apps/windows-web/build.ps1 -OutputDirectory $destination -Version $Version
        if (!(Test-Path -LiteralPath (Join-Path $destination 'Volt.exe'))) { throw 'Missing Windows player' }
        AddLicenses $destination 'player'
        SignFiles $destination @('Volt.exe', 'Volt.dll')
        ZipFolder $destination
    }
    if ($Target -contains 'WindowsServer') {
        if (!$UseExistingServerBuild) { Run 'cargo' @('xtask','release','--skip-checks') }
        if (!(Test-Path 'target/release/volt.exe')) { throw 'Build the server with cargo xtask release first.' }
        $destination = Join-Path $output 'Volt-Windows-Server'
        Run 'dotnet' (@('publish','client/apps/server-tray/Volt.ServerTray.csproj','-c','Release','-o',$destination) + $versionArguments.ToArray())
        Copy-Item -LiteralPath 'target/release/volt.exe' -Destination $destination
        $searchPin = Get-Content -LiteralPath 'tools/meilisearch/pin.json' -Raw | ConvertFrom-Json
        $searchAsset = $searchPin.assets.'windows-x86_64'
        $searchBinary = Join-Path ".tools/meilisearch/$($searchPin.version)" $searchAsset.asset_name
        if (!(Test-Path -LiteralPath $searchBinary -PathType Leaf) -or
            (Get-FileHash -LiteralPath $searchBinary -Algorithm SHA256).Hash -ne $searchAsset.sha256) {
            Run 'cargo' @('xtask', 'tools', 'install-meili')
        }
        $searchDestination = Join-Path $destination 'tools/meilisearch'
        New-Item -ItemType Directory -Path $searchDestination -Force | Out-Null
        $stagedSearch = Join-Path $searchDestination $searchAsset.asset_name
        Copy-Item -LiteralPath $searchBinary -Destination $stagedSearch
        if ((Get-FileHash -LiteralPath $stagedSearch -Algorithm SHA256).Hash -ne $searchAsset.sha256) {
            throw 'Bundled search executable does not match its release pin.'
        }
        CopyFolder 'resources/web' (Join-Path $destination 'resources/web')
        CopyFolder 'resources/media-fixtures' (Join-Path $destination 'resources/media-fixtures')
        $python = if (Get-Command python -ErrorAction SilentlyContinue) { 'python' } else { 'py' }
        if (!$SkipSearchEngine) {
            # volt.exe looks for tools/meilisearch/<pinned asset> next to itself.
            Run $python @('-I', 'tools/fetch-meilisearch.py', 'windows-x86_64', (Join-Path $destination 'tools/meilisearch'))
        }
        if ($MediaToolsDirectory) {
            foreach ($tool in @('ffmpeg.exe','ffprobe.exe')) {
                if (!(Test-Path (Join-Path $MediaToolsDirectory $tool))) { throw "Missing $tool in the requested media tools folder" }
            }
            $bundledTools = Join-Path $destination 'resources/media-tools'
            New-Item -ItemType Directory -Path $bundledTools -Force | Out-Null
            # Do not copy an unrelated host application's entire install folder.
            Get-ChildItem -LiteralPath $MediaToolsDirectory -File | Where-Object {
                $_.Name -match '^(ffmpeg|ffprobe)\.exe$|^(avcodec|avformat|avutil|avfilter|avdevice|swscale|swresample|postproc).*\.dll$|^(LICENSE|COPYING|NOTICE)'
            } | Copy-Item -Destination $bundledTools
            Run (Join-Path $bundledTools 'ffmpeg.exe') @('-version')
            Run (Join-Path $bundledTools 'ffprobe.exe') @('-version')
            $ffmpegNotices = Join-Path $bundledTools 'licenses/ffmpeg'
            New-Item -ItemType Directory -Path $ffmpegNotices -Force | Out-Null
            & (Join-Path $bundledTools 'ffmpeg.exe') -L 2>&1 | Set-Content (Join-Path $ffmpegNotices 'binary-license.txt')
            if ($LASTEXITCODE -ne 0) { throw 'Could not record bundled FFmpeg license information.' }
            & (Join-Path $bundledTools 'ffmpeg.exe') -version 2>&1 | Set-Content (Join-Path $ffmpegNotices 'binary-version.txt')
        } elseif (Test-Path 'resources/media-tools') {
            CopyFolder 'resources/media-tools' (Join-Path $destination 'resources/media-tools')
        } elseif (!$SkipMediaTools) {
            $bundledTools = Join-Path $destination 'resources/media-tools'
            Run $python @('-I', 'tools/fetch-media-tools.py', 'windows-x86_64', $bundledTools)
            Run (Join-Path $bundledTools 'ffmpeg.exe') @('-hide_banner', '-version')
            Run (Join-Path $bundledTools 'ffprobe.exe') @('-hide_banner', '-version')
        }
        if ($TrailerToolsDirectory) {
            $manifest = Get-Content -LiteralPath (Join-Path $TrailerToolsDirectory 'source.json') -Raw | ConvertFrom-Json
            $downloader = Join-Path $TrailerToolsDirectory 'yt-dlp.exe'
            $digest = (Get-FileHash -LiteralPath $downloader -Algorithm SHA256).Hash
            if ($digest -ne $manifest.sha256) { throw 'Trailer downloader does not match its verified release manifest.' }
            $bundledTools = Join-Path $destination 'resources/media-tools'
            $notices = Join-Path $bundledTools 'licenses/yt-dlp'
            New-Item -ItemType Directory -Path $notices -Force | Out-Null
            Copy-Item -LiteralPath $downloader -Destination $bundledTools
            foreach ($notice in @('LICENSE', 'THIRD_PARTY_LICENSES.txt', 'source.json', 'SHA2-256SUMS')) {
                Copy-Item -LiteralPath (Join-Path $TrailerToolsDirectory $notice) -Destination $notices
            }
            Run (Join-Path $bundledTools 'yt-dlp.exe') @('--version')
        }
        $readme = @'
Open Volt_Server.exe to run Volt in the notification area (system tray).
The default port is 7070. Right-click its icon to open settings, browse, see logs,
stop the server, or quit. Another process on that port is never stopped.
Data is stored in %LOCALAPPDATA%\Volt\Server, separate from this portable package.
Metadata uses https://smg.scryer.media/ unless VOLT_SMG_BASE_URL is explicitly set.
Set that environment variable to a custom endpoint, or an empty value to disable.
Optional: Volt_Server.exe --port 7071 --data-dir "D:\Volt data"
volt.exe is also included for normal CLI/server operation.
FFmpeg, which reads and converts media, is included in resources\media-tools. It is a
separate program under the GNU GPL: see resources\media-tools\licenses.
Windows firewall access for LAN clients needs the owner's usual network approval. This is a portable app, not an installed Windows service.
Licences are in THIRD-PARTY-NOTICES.txt and the licenses folder.
'@
        $readme | Set-Content (Join-Path $destination 'Read me.txt')
        AddLicenses $destination 'server'
        SignFiles $destination @('Volt_Server.exe', 'volt.exe')
        ZipFolder $destination
    }
    if (($Target -contains 'AndroidMobile') -or ($Target -contains 'AndroidTV')) {
        foreach ($flavor in @('mobile','television')) {
            if (($flavor -eq 'mobile' -and !($Target -contains 'AndroidMobile')) -or ($flavor -eq 'television' -and !($Target -contains 'AndroidTV'))) { continue }
            $label = if ($flavor -eq 'mobile') { 'Phone' } else { 'TV' }
            $modeLabel = if ($DevelopmentSigned -and $AndroidMode -eq 'release') { 'release-local-test' } else { $AndroidMode }
            $apk = Join-Path $output "Volt-Android-$label-$modeLabel.apk"
            & ./client/apps/android-web/build.ps1 -Flavor $flavor -Mode $AndroidMode -OutputApk $apk -DevelopmentSigned:$DevelopmentSigned
            if (!(Test-Path -LiteralPath $apk -PathType Leaf)) { throw "Missing Android package: $apk" }
        }
        if ($DevelopmentSigned -and $AndroidMode -eq 'release') {
            'These optimized APKs are signed for local development testing only. They are not Play Store/public release packages. No private signing key is included. Install with adb install -r <apk> or the device package installer.' | Set-Content (Join-Path $output 'Android-local-test-readme.txt')
        }
    }
    $televisions = [ordered]@{ Samsung = 'tizen'; LG = 'webos'; VIDAA = 'vidaa' }
    foreach ($television in @($televisions.Keys | Where-Object { $Target -contains $_ })) {
        $launcher = 'client/apps/tv-launcher'
        if (!(Test-Path -LiteralPath (Join-Path $launcher 'node_modules'))) { Run 'npm' @('ci', '--prefix', $launcher) }
        $destination = Join-Path $output "Volt-$television"
        Run 'node' @("$launcher/build.mjs", $televisions[$television], '--output', $destination)
        # The Samsung package still has to be signed for each TV: see client/apps/tizen/README.md.
        if ($television -eq 'VIDAA') { ZipFolder $destination }
        else { Get-ChildItem -LiteralPath $destination -File | Copy-Item -Destination $output }
    }
    $hashes = Get-ChildItem -LiteralPath $output -File | ForEach-Object {
        $hash = Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256
        "$($hash.Hash.ToLowerInvariant())  $($_.Name)"
    }
    $hashes | Set-Content (Join-Path $output 'SHA256SUMS.txt')
    Write-Output "Packages: $output"
} finally { Pop-Location }
