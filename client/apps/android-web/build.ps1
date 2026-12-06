param(
    [Parameter(Mandatory)][ValidateSet('mobile','television')][string]$Flavor,
    [Parameter(Mandatory)][ValidateSet('debug','release')][string]$Mode,
    [Parameter(Mandatory)][string]$OutputApk
)
$ErrorActionPreference = 'Stop'
$destination = [IO.Path]::GetFullPath($OutputApk)
$variant = (Get-Culture).TextInfo.ToTitleCase($Flavor.ToLowerInvariant()) + (Get-Culture).TextInfo.ToTitleCase($Mode.ToLowerInvariant())
Push-Location $PSScriptRoot
try {
    & .\gradlew.bat "assemble$variant"
    if ($LASTEXITCODE -ne 0) { throw "Gradle failed building $variant." }
    $apks = @(Get-ChildItem -LiteralPath "build/outputs/apk/$Flavor/$Mode" -Filter '*.apk')
    if ($apks.Count -ne 1) { throw "Expected one $variant APK, found $($apks.Count)." }
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination)) | Out-Null
    Copy-Item -LiteralPath $apks[0].FullName -Destination $destination -Force
} finally { Pop-Location }
