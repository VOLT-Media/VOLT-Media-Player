<#
Builds the MSI and EXE installers for VOLT Player and VOLT Server from their
published folders. Needs the WiX .NET tool (v5) with WixToolset.UI.wixext and
Inno Setup 6. The release workflow installs both.

  ./packaging/windows/build-installers.ps1 -Version 0.1.0 `
      -PlayerDirectory out/Volt-Windows-Client -ServerDirectory out/Volt-Windows-Server `
      -OutputDirectory out/installers
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$PlayerDirectory,
    [string]$ServerDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$FileVersion = $Version
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$repo = (Resolve-Path (Join-Path $here '../..')).Path
$icon = Join-Path $repo 'client/packages/web-ui/assets/favicon.ico'
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "MSI versions must be numeric x.y.z, got '$Version'." }
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$OutputDirectory = (Resolve-Path $OutputDirectory).Path

$signScript = Join-Path $here 'sign.ps1'
$signing = $env:VOLT_SIGN_MODE -and $env:VOLT_SIGN_MODE -ne 'none'
# Inno Setup signs the installer and its uninstaller itself; $q and $f are its own placeholders.
$innoSigning = if ($signing) { @("/Svolt=pwsh.exe -NoProfile -File `$q$signScript`$q `$f", '/DSign') } else { @() }

$iscc = (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source
if (!$iscc) { $iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
if (!(Test-Path -LiteralPath $iscc)) { throw 'Inno Setup 6 (ISCC.exe) is not installed.' }

$products = @(
    @{ Directory = $PlayerDirectory; Name = 'VOLT Player'; Exe = 'Volt.exe'; File = 'Volt-Player'
       UpgradeCode = '4F79F2AF-D044-4605-974B-B1678E977499'; AppId = '634045EC-3E1F-485B-803A-9FCC7734E32C' },
    @{ Directory = $ServerDirectory; Name = 'VOLT Server'; Exe = 'Volt_Server.exe'; File = 'Volt-Server'
       UpgradeCode = '0EA6ACD9-6F88-4588-86AB-4067194D6525'; AppId = 'A6672CF1-8E69-443E-9E0D-DDE980FC581F' }
)

foreach ($product in $products) {
    if (!$product.Directory) { continue }
    $source = (Resolve-Path $product.Directory).Path
    if (!(Test-Path -LiteralPath (Join-Path $source $product.Exe))) { throw "$($product.Exe) is missing from $source" }

    $msi = Join-Path $OutputDirectory "$($product.File)-$FileVersion-x64.msi"
    & wix build (Join-Path $here 'volt.wxs') -arch x64 -ext WixToolset.UI.wixext `
        -d "ProductName=$($product.Name)" -d "ExeName=$($product.Exe)" `
        -d "UpgradeCode=$($product.UpgradeCode)" -d "SourceDir=$source" `
        -d "Version=$Version" -d "IconFile=$icon" -o $msi
    if ($LASTEXITCODE -ne 0) { throw "WiX failed for $($product.Name)." }
    Remove-Item -LiteralPath ([IO.Path]::ChangeExtension($msi, '.wixpdb')) -ErrorAction SilentlyContinue

    if ($signing) { & $signScript $msi }

    & $iscc /Qp @innoSigning "/DProductName=$($product.Name)" "/DExeName=$($product.Exe)" "/DAppId={{$($product.AppId)}" `
        "/DSourceDir=$source" "/DAppVersion=$FileVersion" "/DIconFile=$icon" `
        "/DOutputDir=$OutputDirectory" "/DOutputName=$($product.File)-$FileVersion-x64-setup" `
        (Join-Path $here 'volt.iss')
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed for $($product.Name)." }
}
# Inno Setup reports success even if its signing command left the file unsigned.
if ($signing) {
    foreach ($setup in Get-ChildItem -LiteralPath $OutputDirectory -Filter '*-setup.exe') {
        if (!(Get-AuthenticodeSignature -LiteralPath $setup.FullName).SignerCertificate) { throw "$($setup.Name) is not signed." }
    }
}
Get-ChildItem -LiteralPath $OutputDirectory | Format-Table Name, Length
