# G06 series: tessera.exe is killed while dummy-game.exe waits for its mods, at precise points,
# several times each with different timings. Measured on the game itself: its tick file (one
# line every 20 ms) shows when it stopped and when it ran again.
#
# Since the fix, the host pauses the game from inside and resumes it itself; the loader only
# injects and reports. Test hooks hold one side still at an exact point while the other is
# killed:
#   S0  killed before the host is injected (TESSERA_TEST_STALL=before-inject:4000)
#   S1  killed right after the game is paused (host holds 4 s after pausing:
#       TESSERA_TEST_HOST_STALL=after:4000)
#   S2  killed while the host initialises the mods (a mod's init takes 3 s)
#   S3a killed after injection, before the host takes over, i.e. before it pauses the game
#       (TESSERA_TEST_HOST_STALL=before:3000)
#   S3b killed right after the host's thread is created, before the loader waits for it
#       (TESSERA_TEST_STALL=after-thread:4000)
#   S4  every tessera.exe of this build killed (no helper process may be left), as S1
#   C0  control, nothing killed
#
# Every run also checks a canary: dummy-game holds one of its own threads suspended on
# purpose; resuming the process more times than it was paused wakes it (FAIL).
#
#   powershell -ExecutionPolicy Bypass -File scripts\g06-series.ps1 [-Reps 5]
# Logs per run in target\g06\, results in target\g06\results.csv.
param([int]$Reps = 5)

$ErrorActionPreference = "Continue"
$root = Split-Path $PSScriptRoot
$rel = Join-Path $root "target\release"
$exe = Join-Path $rel "tessera.exe"
$dummy = Join-Path $rel "dummy-game.exe"
$testDll = Join-Path $rel "tessera_test_mod.dll"
$out = Join-Path $root "target\g06"
Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $out | Out-Null
$results = New-Object System.Collections.ArrayList

function Now { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }

function Spawn($file, $arguments, [hashtable]$envs = @{}) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $file; $psi.Arguments = $arguments
    $psi.UseShellExecute = $false; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    foreach ($k in @("TESSERA_HOME", "TESSERA_TEST_STALL", "TESSERA_TEST_HOST_STALL")) { [void]$psi.EnvironmentVariables.Remove($k) }
    $psi.EnvironmentVariables["TESSERA_HOME"] = $env:TESSERA_HOME
    foreach ($k in $envs.Keys) { $psi.EnvironmentVariables[$k] = $envs[$k] }
    $p = [Diagnostics.Process]::Start($psi)
    $p | Add-Member -NotePropertyName OutTask -NotePropertyValue $p.StandardOutput.ReadToEndAsync()
    $p | Add-Member -NotePropertyName ErrTask -NotePropertyValue $p.StandardError.ReadToEndAsync()
    return $p
}

function Stop-Strays {
    Get-Process dummy-game -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill(); $_.WaitForExit() } catch {} }
    # tessera.exe instances left from a previous run (loader or guardian), but only ours
    Get-CimInstance Win32_Process -Filter "Name = 'tessera.exe'" | Where-Object { $_.ExecutablePath -eq $exe } |
        ForEach-Object { try { Stop-Process -Id $_.ProcessId -Force } catch {} }
}

function LastTick($file) {
    if (-not (Test-Path $file)) { return 0 }
    $t = Get-Content $file -Tail 2 -ErrorAction SilentlyContinue
    $v = [int64]0
    # the last line may be half written: take the last one that parses
    foreach ($line in @($t)) { $x = [int64]0; if ([int64]::TryParse("$line".Trim(), [ref]$x) -and "$line".Trim().Length -eq 13) { $v = $x } }
    return $v
}

function Ticks($file) {
    if (-not (Test-Path $file)) { return @() }
    @(Get-Content $file | ForEach-Object { $x = [int64]0; if ([int64]::TryParse("$_".Trim(), [ref]$x) -and "$_".Trim().Length -eq 13) { $x } })
}

# One run. $delay: ms after the scenario's anchor (the pause seen, the host's stall line in
# its log, or the game's start) before the kill.
function RunOne($mode, $rep, $delay) {
    Stop-Strays
    $name = "$mode-$rep-d$delay"
    $home_ = Join-Path $out $name
    New-Item -ItemType Directory -Force (Join-Path $home_ "mods\slow") | Out-Null
    $env:TESSERA_HOME = $home_
    $init = if ($mode -eq "S2") { 3000 } else { 300 }
    Set-Content -Encoding ascii (Join-Path $home_ "mods\slow\manifest.txt") "id = slow`ngames = dummy-game`nentry = slow.dll"
    Set-Content -Encoding ascii (Join-Path $home_ "mods\slow\behavior.txt") "id slow`nsleep $init`nlog init done"
    Copy-Item $testDll (Join-Path $home_ "mods\slow\slow.dll")
    $envs = @{}
    switch ($mode) {
        "S0" { $envs["TESSERA_TEST_STALL"] = "before-inject:4000" }
        "S1" { $envs["TESSERA_TEST_HOST_STALL"] = "after:4000" }
        "S4" { $envs["TESSERA_TEST_HOST_STALL"] = "after:4000" }
        "S3a" { $envs["TESSERA_TEST_HOST_STALL"] = "before:3000" }
        "S3b" { $envs["TESSERA_TEST_STALL"] = "after-thread:4000" }
    }
    $ticks = Join-Path $home_ "ticks.txt"
    # 2 s before injecting: the game is in its tick loop by then, so the pause is seen.
    $loader = Spawn $exe "run --exe dummy-game.exe --game dummy-game --delay 2 --timeout 30" $envs
    Start-Sleep -Milliseconds 800
    $game = Spawn $dummy "12 `"$ticks`" canary"

    $hostLogFile = Join-Path $home_ "bin\tessera.log"
    # The anchor: when the kill's delay starts counting.
    $pausedAt = 0; $anchor = 0; $deadline = (Now) + 9000
    while ((Now) -lt $deadline) {
        $last = LastTick $ticks
        if ($mode -in @("C0", "S1", "S2", "S4")) {
            # the pause: ticks have started, then none for 200 ms
            if ($last -gt 0 -and ((Now) - $last) -gt 200) { $pausedAt = $last; $anchor = Now; break }
        } elseif ($mode -eq "S3a") {
            # the host is in and holds still before pausing
            if ((Test-Path $hostLogFile) -and ((Get-Content -Raw $hostLogFile) -match "test stall before")) { $anchor = Now; break }
        } elseif ($mode -eq "S3b") {
            # the host's thread exists (its log appears)
            if (Test-Path $hostLogFile) { $anchor = Now; break }
        } elseif ($mode -eq "S0") {
            # the game has run 2.4 s: tessera found it and waited its 2 s delay, now held before injecting
            $first = if (Test-Path $ticks) { (Get-Content $ticks -TotalCount 1) } else { $null }
            if ($first -and ((Now) - [int64]$first) -gt 2400) { $anchor = Now; break }
        }
        Start-Sleep -Milliseconds 20
    }
    $killedAt = 0
    if ($mode -ne "C0" -and $anchor -gt 0) {
        Start-Sleep -Milliseconds $delay
        $killedAt = Now
        if ($mode -eq "S4") {
            # every tessera.exe of this build, whatever it is doing
            Get-CimInstance Win32_Process -Filter "Name = 'tessera.exe'" | Where-Object { $_.ExecutablePath -eq $exe } |
                ForEach-Object { try { Stop-Process -Id $_.ProcessId -Force } catch {} }
            try { $loader.Kill() } catch {}
        } else {
            try { $loader.Kill() } catch {}
        }
    }
    $loaderAlive = -not $loader.HasExited
    # The game lives 12 s of its own time; allow it 25 s, then call it frozen.
    $exited = $game.WaitForExit(25000)
    if (-not $exited) { try { $game.Kill() } catch {}; $game.WaitForExit() }
    $loader.WaitForExit(5000) | Out-Null

    $all = Ticks $ticks
    $after = @($all | Where-Object { $_ -gt $killedAt })
    $firstAfter = if ($after.Count) { $after[0] } else { 0 }
    $latency = if ($killedAt -and $firstAfter) { $firstAfter - $killedAt } else { -1 }
    $pauseLen = 0
    for ($i = 1; $i -lt $all.Count; $i++) { $g = $all[$i] - $all[$i - 1]; if ($g -gt $pauseLen) { $pauseLen = $g } }
    $woke = Test-Path "$ticks.canary"
    $hostLog = Get-Content -Raw (Join-Path $home_ "bin\tessera.log") -ErrorAction SilentlyContinue
    $loaderOut = $loader.OutTask.Result + $loader.ErrTask.Result

    $resumed = $exited -and $game.ExitCode -eq 0 -and ($mode -eq "C0" -or $after.Count -gt 50)
    $hostPaused = [bool]($hostLog -match "game paused \(\d+ threads\)")
    # S0: killed before injecting, so no host and no pause; every other: the host did pause it.
    $pauseOk = if ($mode -eq "S0") { -not $hostLog } else { $hostPaused }
    $ok = $anchor -gt 0 -and $resumed -and -not $woke -and $pauseOk
    $why = @()
    if ($anchor -eq 0) { $why += "anchor never reached" }
    if (-not $pauseOk) { $why += $(if ($mode -eq "S0") { "host injected after the loader was killed?" } else { "the host never paused the game" }) }
    if (-not $exited) { $why += "game FROZEN (killed after 25 s)" }
    elseif ($game.ExitCode -ne 0) { $why += "game exit $($game.ExitCode)" }
    if ($woke) { $why += "canary WOKE (resumed more than paused)" }
    $detail = "pause $pauseLen ms; resumed $latency ms after kill; ticks after kill $($after.Count); game exit $(if ($exited) { $game.ExitCode } else { 'frozen' }); canary $(if ($woke) { 'WOKE' } else { 'asleep' })"
    if ($why) { $detail = ($why -join "; ") + " | " + $detail }

    $log = @(
        "== $name  ($mode, delay $delay ms) ==",
        "anchor at $anchor, pause seen at $pausedAt, killed at $killedAt, loader alive at kill+: $loaderAlive",
        $detail,
        "-- loader stdout --", $loaderOut,
        "-- host log --", $hostLog
    ) -join "`r`n"
    Set-Content -Encoding utf8 (Join-Path $out "$name.log") $log
    $status = if ($ok) { "PASS" } else { "FAIL" }
    if ($anchor -eq 0 -and $mode -ne "C0") { $status = "NOT-RUN" }
    [void]$results.Add([pscustomobject]@{ Run = $name; Mode = $mode; DelayMs = $delay; Result = $status; PauseMs = $pauseLen; ResumeAfterKillMs = $latency; Canary = $(if ($woke) { "WOKE" } else { "asleep" }); Detail = $detail })
    $color = @{ PASS = "Green"; FAIL = "Red"; "NOT-RUN" = "Yellow" }[$status]
    Write-Host ("[{0}] {1,-14} {2}" -f $status, $name, $detail) -ForegroundColor $color
    return $status
}

foreach ($f in @($exe, $dummy, $testDll)) { if (-not (Test-Path $f)) { Write-Host "missing $f"; exit 2 } }
$delays = @{
    "S0"  = @(0, 300, 1000, 2000, 3200)     # within the 4 s stall before injecting
    "S1"  = @(0, 150, 600, 1500, 3000)     # within the 4 s stall after the pause
    "S2"  = @(100, 700, 1500, 2300, 2800)  # within the 3 s mod init
    "S3a" = @(0, 400, 1200, 2000, 2700)    # within the 3 s the host holds still before pausing
    "S3b" = @(0, 150, 600, 1500, 3000)     # within the 4 s stall after the thread
    "S4"  = @(0, 600, 1500, 3000, 3500)
    "C0"  = @(0, 0, 0, 0, 0)
}
foreach ($mode in @("C0", "S0", "S1", "S2", "S3a", "S3b", "S4")) {
    for ($r = 1; $r -le $Reps; $r++) {
        $d = $delays[$mode][($r - 1) % $delays[$mode].Count]
        # A run whose pause was never seen tested nothing: it is logged NOT-RUN and redone (twice at most).
        for ($try = 0; $try -lt 3; $try++) { $st = RunOne $mode $r $d; if ($st -ne "NOT-RUN") { break } }
    }
}
Stop-Strays
$results | Export-Csv -NoTypeInformation -Encoding UTF8 (Join-Path $out "results.csv")
$p = @($results | Where-Object Result -eq "PASS").Count; $f = @($results | Where-Object Result -eq "FAIL").Count
$n = @($results | Where-Object Result -eq "NOT-RUN").Count
Write-Host ""
foreach ($m in @("C0", "S0", "S1", "S2", "S3a", "S3b", "S4")) {
    $rs = @($results | Where-Object Mode -eq $m)
    Write-Host ("{0,-4} {1}/{2} PASS" -f $m, @($rs | Where-Object Result -eq "PASS").Count, $rs.Count)
}
Write-Host "PASS $p   FAIL $f   NOT-RUN (redone) $n   (logs: $out)"
if ($f -gt 0) { exit 1 }
