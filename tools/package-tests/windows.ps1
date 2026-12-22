<#
Installs, starts, upgrades and removes VOLT Player and VOLT Server from their MSI and EXE installers.

  ./tools/package-tests/windows.ps1 -Packages dist -Version 0.1.0-ci.7 -Numeric 0.1.0 -OutputDirectory out

Needs administrator rights and a computer without VOLT, such as a GitHub runner. There may be no
released version to upgrade from, so the older one is made here from the same files.
#>
param(
    [Parameter(Mandatory)][string]$Packages,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Numeric,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../..").Path
$Packages = (Resolve-Path $Packages).Path
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$out = (Resolve-Path $OutputDirectory).Path
$url = 'http://127.0.0.1:7075'
$data = Join-Path $env:LOCALAPPDATA 'Volt\Server'
$state = Join-Path $out 'state.json'
$failures = [System.Collections.Generic.List[string]]::new()

function Check([bool]$Passed, [string]$What) {
    if ($Passed) { Write-Host "ok: $What" } else { Write-Host "::error::FAILED: $What"; $failures.Add($What) }
}
function Entries([string]$Product) {
    @(Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*' |
        Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -like "$Product*" })
}
function Shortcuts([string]$Product) {
    @(Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu\Programs", "$env:PUBLIC\Desktop", "$env:APPDATA\Microsoft\Windows\Start Menu\Programs", "$HOME\Desktop" `
        -Filter "$Product*.lnk" -Recurse -ErrorAction SilentlyContinue)
}
function Running([string]$Folder) { @(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$Folder\") }) }
function Run([string]$File, [string[]]$Arguments) {
    # Not Start-Process -Wait: that also waits for everything the installer started, such as the
    # server it opened again.
    $process = Start-Process $File -ArgumentList $Arguments -PassThru
    $null = $process.Handle # Without it, PowerShell forgets the exit code.
    if (!$process.WaitForExit(300000)) {
        Get-CimInstance Win32_Process | Where-Object Name -match 'msiexec|setup|unins|volt|meili' | Format-Table ProcessId, ParentProcessId, CommandLine -Wrap | Out-Host
        $process.Kill($true)
        return 'none after 5 minutes'
    }
    $process.ExitCode
}
function Setup([string]$File, [string[]]$Extra = @()) {
    $log = Join-Path $out ((Split-Path $File -Leaf) + '.log')
    $code = if ($File.EndsWith('.msi')) {
        Run msiexec.exe (@('/i', "`"$File`"", '/qn', '/norestart', '/l*v', "`"$log`"") + $Extra)
    } else {
        Run $File (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$log`"") + $Extra)
    }
    # 3010 asks for a restart of Windows, which an app like this should never need.
    Check ($code -eq 0) "$(Split-Path $File -Leaf) installs (exit code $code)"
    if ($code -ne 0) {
        Select-String -Path $log -Pattern 'restart ?manager|RmShutdown|shut ?down|clos|in use|error|cancel' | Select-Object -Last 40 | ForEach-Object { $_.Line } | Out-Host
        Get-Content $log -Tail 25 | Out-Host
        Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = (Get-Date).AddMinutes(-3) } -ErrorAction SilentlyContinue |
            Where-Object ProviderName -match 'RestartManager|MsiInstaller|Application Error|\.NET' | Format-List TimeCreated, ProviderName, Message | Out-Host
    }
}
function Remove([string]$Product, [string]$Folder, [string]$Kind) {
    if ($Kind -eq 'msi') {
        $code = Run msiexec.exe @('/x', (Entries $Product)[0].PSChildName, '/qn', '/norestart', '/l*v', "`"$(Join-Path $out "$Product remove.log")`"")
    } else {
        $code = Run "$Folder\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    }
    Check ($code -eq 0) "$Product ($Kind) can be removed (exit code $code)"
    # Inno Setup finishes in a second process, a moment after the first one ends.
    for ($i = 0; $i -lt 30 -and (Entries $Product).Count; $i++) { Start-Sleep -Seconds 1 }
    Start-Sleep -Seconds 2
    Check ((Entries $Product).Count -eq 0) "$Product ($Kind) is gone from Installed apps"
    Check ((Shortcuts $Product).Count -eq 0) "$Product ($Kind) leaves no shortcuts"
    Check ((Running $Folder).Count -eq 0) "$Product ($Kind) leaves nothing running"
    $left = @(Get-ChildItem $Folder -Recurse -File -ErrorAction SilentlyContinue)
    Check ($left.Count -eq 0) "$Product ($Kind) leaves no program files$(if ($left.Count) { ": $($left[0..4].FullName -join ', ')" })"
    Running $Folder | Stop-Process -Force
    Remove-Item $Folder -Recurse -Force -ErrorAction SilentlyContinue
}
function Server([string]$Command) {
    [string[]]$extra = if ($Command -eq 'setup') { Join-Path $out 'films' } else { @() }
    python -I "$repo/tools/package-tests/check_server.py" $Command $url $state @extra | Out-Host
    $passed = $LASTEXITCODE -eq 0
    Check $passed "the installed server passes '$Command'"
    if (!$passed) { Get-Content "$data\server.log" -Tail 40 -ErrorAction SilentlyContinue | Out-Host }
}
function Open-Server([string]$Folder) { Start-Process "$Folder\Volt_Server.exe" -ArgumentList '--port', '7075' }
function Wait-Page([string]$Log, [int]$Count, [string]$What) {
    for ($i = 0; $i -lt 180; $i++) {
        if ((Test-Path $Log) -and @(Select-String -Path $Log -Pattern '^page').Count -ge $Count) { Check $true $What; return }
        Start-Sleep -Milliseconds 500
    }
    Check $false $What
}

'== An older version, and another build of this version'
$sources = @{}
foreach ($name in 'Client', 'Server') {
    Expand-Archive "$Packages/Volt-Windows-$name.zip" -DestinationPath "$out/unpacked/$name"
    $exe = Get-ChildItem "$out/unpacked/$name" -Recurse -Filter $(if ($name -eq 'Client') { 'Volt.exe' } else { 'Volt_Server.exe' }) | Select-Object -First 1
    $sources[$name] = $exe.DirectoryName
}
foreach ($build in @{ Number = '0.0.1'; Name = '0.0.1' }, @{ Number = $Numeric; Name = 'rebuilt' }) {
    & "$repo/packaging/windows/build-installers.ps1" -Version $build.Number -FileVersion $build.Name `
        -PlayerDirectory $sources.Client -ServerDirectory $sources.Server -OutputDirectory "$out/installers"
}
$suffix = @{ msi = 'x64.msi'; exe = 'x64-setup.exe' }

foreach ($kind in 'msi', 'exe') {
    "== VOLT Server ($kind)"
    $folder = Join-Path $env:ProgramFiles 'VOLT Server'
    Setup "$out\installers\Volt-Server-0.0.1-$($suffix[$kind])"
    Check (Test-Path "$folder\Volt_Server.exe") 'the server is in Program Files'
    Check ((Shortcuts 'VOLT Server').Count -ge 1) "the server has shortcuts: $((Shortcuts 'VOLT Server').FullName -join ', ')"
    $tools = "$folder\resources\media-tools"
    Check (!(@("$tools\ffmpeg.exe", "$tools\ffprobe.exe", "$tools\licenses\ffmpeg\LICENSE.txt", "$tools\licenses\ffmpeg\SOURCE.txt") | Where-Object { !(Test-Path $_) })) 'FFmpeg and its licence come with the server'
    Open-Server $folder
    # The second round finds what the first one left: removing VOLT must keep the owner's data.
    Server $(if ($kind -eq 'msi') { 'setup' } else { 'verify' })

    foreach ($next in "$Packages\Volt-Server-$Version-$($suffix[$kind])", "$out\installers\Volt-Server-rebuilt-$($suffix[$kind])") {
        '-- upgrade while the server runs'
        Setup $next
        $entries = Entries 'VOLT Server'
        Check ($entries.Count -eq 1) "one VOLT Server is installed after the upgrade ($($entries.DisplayVersion -join ', '))"
        Check ($entries[0].DisplayVersion -notlike '0.0.1*') 'the new version is the installed one'
        # Windows checks new programs before their first start, which can take a while here.
        for ($i = 0; $i -lt 60 -and !($back = (Running $folder).ProcessName -contains 'volt'); $i++) { Start-Sleep -Seconds 1 }
        Check $back "the server is running again by itself after the upgrade ($i s)"
        if (!$back) {
            Running $folder | Format-Table Id, ProcessName, StartTime, Path | Out-Host
            Get-Content "$data\server.log" -Tail 20 -ErrorAction SilentlyContinue | Out-Host
            Running $folder | Stop-Process -Force
            Open-Server $folder
        }
        Server 'verify'
    }
    Remove 'VOLT Server' $folder $kind
    Check (Test-Path "$data\volt.sqlite3") 'the library and accounts are kept after removing the server'
}

$page = Join-Path $out 'player.log'
$smoke = Start-Process python -ArgumentList "$repo/tools/native-smoke/smoke_server.py", '--log', $page -PassThru -WindowStyle Hidden
$env:VOLT_WINDOWS_WEB_DATA_DIRECTORY = Join-Path $out 'player-data'
$pages = 0
try {
    foreach ($kind in 'msi', 'exe') {
        "== VOLT Player ($kind)"
        $folder = Join-Path $env:ProgramFiles 'VOLT Player'
        Setup "$out\installers\Volt-Player-0.0.1-$($suffix[$kind])" $(if ($kind -eq 'msi') { @('INSTALLDESKTOPSHORTCUT=0') } else { @() })
        Check ((Shortcuts 'VOLT Player').Count -ge 1) "the player has shortcuts: $((Shortcuts 'VOLT Player').FullName -join ', ')"
        if ($kind -eq 'msi') {
            Check (@(Shortcuts 'VOLT Player' | Where-Object FullName -like '*\Desktop\*').Count -eq 0) 'the desktop shortcut can be left out'
        }
        Start-Process "$folder\Volt.exe" -ArgumentList '--server', 'http://127.0.0.1:7199'
        Wait-Page $page (++$pages) 'the installed player opens its page'
        foreach ($next in "$Packages\Volt-Player-$Version-$($suffix[$kind])", "$out\installers\Volt-Player-rebuilt-$($suffix[$kind])") {
            '-- upgrade while the player is open'
            Setup $next
            $entries = Entries 'VOLT Player'
            Check ($entries.Count -eq 1) "one VOLT Player is installed after the upgrade ($($entries.DisplayVersion -join ', '))"
            Running $folder | Stop-Process -Force
            $pages = @(Select-String -Path $page -Pattern '^page').Count
            Start-Process "$folder\Volt.exe" -ArgumentList '--server', 'http://127.0.0.1:7199'
            Wait-Page $page (++$pages) 'the upgraded player opens its page'
        }
        Remove 'VOLT Player' $folder $kind
        $pages = @(Select-String -Path $page -Pattern '^page').Count
    }
} finally { Stop-Process -Id $smoke.Id -Force }

if ($failures.Count) { throw "$($failures.Count) checks failed:`n$($failures -join "`n")" }
'Every installer check passed.'
