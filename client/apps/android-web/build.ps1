param(
    [Parameter(Mandatory)][ValidateSet('mobile','television')][string]$Flavor,
    [Parameter(Mandatory)][ValidateSet('debug','release')][string]$Mode,
    [Parameter(Mandatory)][string]$OutputApk,
    [switch]$DevelopmentSigned
)
$ErrorActionPreference = 'Stop'
$destination = [IO.Path]::GetFullPath($OutputApk)
$variant = (Get-Culture).TextInfo.ToTitleCase($Flavor.ToLowerInvariant()) + (Get-Culture).TextInfo.ToTitleCase($Mode.ToLowerInvariant())
Push-Location $PSScriptRoot
try {
    $useDebugKey = ($DevelopmentSigned -and $Mode -eq 'release').ToString().ToLowerInvariant()
    $freshTvRelease = $Flavor -eq 'television' -and $Mode -eq 'release'
    $arguments = @("assemble$variant", "-PvoltDevelopmentSigned=$useDebugKey")
    $gradleOutput = "build/outputs/apk/$Flavor/$Mode"
    $canonicalApk = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot "$gradleOutput/volt-player-$Flavor-$Mode.apk"))
    if ($freshTvRelease) {
        $buildId = [Guid]::NewGuid().ToString('N')
        $arguments += @('--rerun-tasks', '--no-build-cache', '--no-configuration-cache', "-PvoltTvReleaseBuildId=$buildId")
        $previousHash = if (Test-Path -LiteralPath $canonicalApk -PathType Leaf) {
            (Get-FileHash -LiteralPath $canonicalApk -Algorithm SHA256).Hash
        }
        $buildStarted = [DateTime]::UtcNow
    }
    & .\gradlew.bat @arguments
    if ($LASTEXITCODE -ne 0) { throw "Gradle failed building $variant." }
    $apks = @(Get-ChildItem -LiteralPath $gradleOutput -File -Filter '*.apk')
    if ($apks.Count -ne 1) { throw "Expected one $variant APK, found $($apks.Count)." }
    if ($freshTvRelease) {
        $apk = $apks[0]
        $hash = (Get-FileHash -LiteralPath $apk.FullName -Algorithm SHA256).Hash
        if ($apk.FullName -ne $canonicalApk -or $apk.LastWriteTimeUtc -lt $buildStarted -or $hash -eq $previousHash) {
            throw "Gradle did not produce a fresh APK at $canonicalApk."
        }
    }
    if ($destination -ne $apks[0].FullName) {
        [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination)) | Out-Null
        Copy-Item -LiteralPath $apks[0].FullName -Destination $destination -Force
    }
    if ($freshTvRelease) {
        $destinationHash = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash
        if ($destinationHash -ne $hash) { throw "Packaged APK differs from the fresh Gradle artifact: $destination" }
        Write-Output "TV release APK: $destination"
        Write-Output "TV release built (UTC): $($apk.LastWriteTimeUtc.ToString('o'))"
        Write-Output "TV release SHA-256: $($hash.ToLowerInvariant())"
    }
} finally { Pop-Location }
