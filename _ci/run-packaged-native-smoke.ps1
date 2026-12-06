[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ClientPath,
    [uri]$Server = 'http://127.0.0.1:7070'
)

$ErrorActionPreference = 'Stop'
$launcher = (Resolve-Path -LiteralPath $ClientPath).Path
$tempRoot = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path
$scratch = Join-Path $tempRoot ('volt-webview-smoke-' + [guid]::NewGuid().ToString('N'))
$previousDirectory = $env:VOLT_WINDOWS_WEB_DATA_DIRECTORY
$previousArguments = $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
$app = $null
try {
    $env:VOLT_WINDOWS_WEB_DATA_DIRECTORY = $scratch
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=0'
    $app = Start-Process -FilePath $launcher -ArgumentList @('--server', $Server.AbsoluteUri) -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(35)
    do {
        if ($app.HasExited) { throw "Volt exited before displaying the player (exit $($app.ExitCode))." }
        $portFile = Get-ChildItem -LiteralPath $scratch -Recurse -File -Filter DevToolsActivePort -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($portFile) {
            $port = Get-Content -LiteralPath $portFile.FullName -TotalCount 1
            if ($port -match '^\d+$') { break }
        }
        Start-Sleep -Milliseconds 300
    } while ([DateTime]::UtcNow -lt $deadline)
    if (!$port) { throw 'The embedded WebView2 runtime did not open its test endpoint.' }

    $playerUrl = (Get-Content -LiteralPath (Join-Path $scratch 'server.txt') -Raw).Trim()
    Push-Location (Join-Path $PSScriptRoot '../client/apps/web')
    try {
        & node -e '
          const { chromium } = require("playwright");
          (async () => {
            const browser = await chromium.connectOverCDP("http://127.0.0.1:" + process.argv[1], {timeout: 15000});
            const context = browser.contexts()[0];
            const page = context.pages()[0] || await context.waitForEvent("page", {timeout: 15000});
            const target = new URL(process.argv[2]);
            await page.waitForURL(url => url.origin === target.origin && url.pathname.startsWith(target.pathname), {timeout: 20000});
            await page.locator("#root").getByRole("button").first().waitFor({timeout: 20000});
            console.log("Rendered", await page.title(), "inside WebView2 at", page.url());
            // Detach the test process. Let the WinForms host shut down its own WebView.
            process.exit(0);
          })().catch(e => { console.error(e.message); process.exit(1); });' $port $playerUrl
        if ($LASTEXITCODE -ne 0) { throw 'The embedded player did not render its interface.' }
    } finally { Pop-Location }
} finally {
    $env:VOLT_WINDOWS_WEB_DATA_DIRECTORY = $previousDirectory
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $previousArguments
    if ($app -and !$app.HasExited) {
        $null = $app.CloseMainWindow()
        if (!$app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit() }
    }
    if (Test-Path -LiteralPath $scratch) {
        $resolved = (Resolve-Path -LiteralPath $scratch).Path
        if ($resolved -eq $scratch -and (Split-Path $resolved -Parent) -eq $tempRoot.TrimEnd('\')) {
            for ($attempt = 0; $attempt -lt 30; $attempt++) {
                try { Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction Stop; break }
                catch { if ($attempt -eq 29) { Write-Warning $_ }; Start-Sleep -Milliseconds 500 }
            }
        }
    }
}
