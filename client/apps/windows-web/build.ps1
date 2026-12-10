[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateSet('win-x64', 'win-arm64')][string]$Runtime = 'win-x64',
    [switch]$FrameworkDependent,
    [string]$Version
)

$ErrorActionPreference = 'Stop'
$project = Join-Path $PSScriptRoot 'Volt.Windows.csproj'
$selfContained = if ($FrameworkDependent) { 'false' } else { 'true' }
$versionArguments = [System.Collections.Generic.List[string]]::new()
if ($Version) { $versionArguments.Add("-p:Version=$Version") }
& dotnet publish $project -c Release -r $Runtime --self-contained $selfContained -o $OutputDirectory $versionArguments.ToArray()
if ($LASTEXITCODE -ne 0) { throw "VOLT Windows publish failed with exit code $LASTEXITCODE." }
