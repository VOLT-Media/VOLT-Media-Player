<#
Authenticode-signs VOLT's own Windows files and checks the result. The release
workflow chooses the method through environment variables:

  VOLT_SIGN_MODE=artifact-signing  Microsoft Artifact Signing
      ARTIFACT_SIGNING_ENDPOINT, ARTIFACT_SIGNING_ACCOUNT, ARTIFACT_SIGNING_PROFILE
  VOLT_SIGN_MODE=key-vault         a certificate you bought, kept in Azure Key Vault
      AZURE_KEY_VAULT_URL, AZURE_KEY_VAULT_CERTIFICATE
  VOLT_SIGN_MODE=test              a throwaway self-signed certificate, so pull
                                   requests can prove that every file gets signed
  VOLT_SIGN_MODE unset or none     does nothing

The first two need the Sign CLI (dotnet tool "sign") and an Azure login.

  ./packaging/windows/sign.ps1 out/Volt.exe out/Volt-Player.msi
#>
[CmdletBinding()]
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Path)
$ErrorActionPreference = 'Stop'
$mode = $env:VOLT_SIGN_MODE
if (!$mode -or $mode -eq 'none') { return }

function Setting([string]$Name) {
    $value = [Environment]::GetEnvironmentVariable($Name)
    if (!$value) { throw "Set $Name to sign with VOLT_SIGN_MODE=$mode." }
    $value
}
function TestCertificate {
    $subject = 'CN=VOLT CI test certificate'
    $existing = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Where-Object Subject -eq $subject | Select-Object -First 1
    if ($existing) { return $existing }
    New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(1)
}

$files = @($Path | ForEach-Object { (Resolve-Path -LiteralPath $_).Path })
$common = @('--timestamp-url', 'http://timestamp.acs.microsoft.com', '--description', 'VOLT',
    '--description-url', 'https://github.com/VOLT-Media/VOLT-Media-Player')
foreach ($file in $files) {
    switch ($mode) {
        'artifact-signing' {
            & sign code artifact-signing $file @common `
                --artifact-signing-endpoint (Setting 'ARTIFACT_SIGNING_ENDPOINT') `
                --artifact-signing-account (Setting 'ARTIFACT_SIGNING_ACCOUNT') `
                --artifact-signing-certificate-profile (Setting 'ARTIFACT_SIGNING_PROFILE')
            if ($LASTEXITCODE -ne 0) { throw "Could not sign $file" }
        }
        'key-vault' {
            & sign code azure-key-vault $file @common `
                --azure-key-vault-url (Setting 'AZURE_KEY_VAULT_URL') `
                --azure-key-vault-certificate (Setting 'AZURE_KEY_VAULT_CERTIFICATE')
            if ($LASTEXITCODE -ne 0) { throw "Could not sign $file" }
        }
        'test' { Set-AuthenticodeSignature -LiteralPath $file -Certificate (TestCertificate) -HashAlgorithm SHA256 | Out-Null }
        default { throw "Unknown VOLT_SIGN_MODE '$mode'." }
    }

    $signature = Get-AuthenticodeSignature -LiteralPath $file
    # Windows doesn't trust the throwaway certificate, so its status is never Valid.
    $accepted = if ($mode -eq 'test') { @('Valid', 'UnknownError', 'NotTrusted') } else { @('Valid') }
    if (!$signature.SignerCertificate -or $signature.Status -notin $accepted) {
        throw "$file is not correctly signed: $($signature.Status) $($signature.StatusMessage)"
    }
    Write-Output "Signed $(Split-Path $file -Leaf) as $($signature.SignerCertificate.Subject)"
}
