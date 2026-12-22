# Builds the Windows player and server tray, runs the tray's self-test and opens the player twice.
param([Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../..").Path
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$out = (Resolve-Path $OutputDirectory).Path
$log = Join-Path $out 'windows.log'

function Expect([string]$Pattern, [int]$Seconds) {
    for ($i = 0; $i -lt $Seconds * 2; $i++) {
        if ((Test-Path $log) -and (Select-String -Path $log -Pattern $Pattern -Quiet)) { "ok: $Pattern"; return }
        Start-Sleep -Milliseconds 500
    }
    if (Test-Path $log) { Get-Content $log }
    throw "Expected '$Pattern' within $Seconds seconds."
}
function Screenshot([string]$Name) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $image = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
    $canvas = [System.Drawing.Graphics]::FromImage($image)
    try { $canvas.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size); $image.Save((Join-Path $out $Name)) }
    catch { Write-Warning "No screenshot: $_" } finally { $canvas.Dispose(); $image.Dispose() }
}

dotnet build "$repo/client/apps/windows-web/Volt.Windows.csproj" -c Release -o "$out/../volt-player"
if ($LASTEXITCODE) { throw 'The Windows player did not build.' }
dotnet publish "$repo/client/apps/server-tray/Volt.ServerTray.csproj" -c Release -o "$out/../volt-tray"
if ($LASTEXITCODE) { throw 'The server tray did not build.' }

'== Server tray self-test'
$test = Join-Path $out 'tray'
$tray = Start-Process "$out/../volt-tray/Volt_Server.exe" -ArgumentList '--self-test', $test -PassThru -Wait
Get-Content (Join-Path $test 'result.txt')
if ($tray.ExitCode) { throw 'The server tray self-test failed.' }

'== Player'
$server = Start-Process python -ArgumentList "$PSScriptRoot/smoke_server.py", '--log', $log -PassThru -WindowStyle Hidden
$env:VOLT_WINDOWS_WEB_DATA_DIRECTORY = Join-Path $env:TEMP "volt-smoke-$([guid]::NewGuid())"
try {
    $app = Start-Process "$out/../volt-player/Volt.exe" -PassThru
    Start-Sleep -Seconds 8
    Screenshot 'windows-setup.png'
    if ($app.HasExited) { throw 'The player exited before asking for a server.' }
    Stop-Process -Id $app.Id -Force
    foreach ($cookie in 'no', 'yes') {
        $app = Start-Process "$out/../volt-player/Volt.exe" -ArgumentList $(if ($cookie -eq 'no') { '--server', 'http://127.0.0.1:7199' } else { '--server', 'http://127.0.0.1:7199/player/' }) -PassThru
        try {
            Expect "page cookie=$cookie" 90
            Expect 'web-playing' 40
            Start-Sleep -Seconds 3
            Screenshot "windows-$cookie.png"
            if ($app.HasExited) { throw 'The player exited by itself.' }
        } finally {
            if (!$app.HasExited) { $app.CloseMainWindow() | Out-Null; if (!$app.WaitForExit(15000)) { Stop-Process -Id $app.Id -Force; throw 'The player did not close.' } }
        }
    }
} finally { Stop-Process -Id $server.Id -Force }
