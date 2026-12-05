# Tessera test suite: everything that can be tested without a game.
# The "game" is target\release\dummy-game.exe (synthetic file version 9.9.9.9); mods are
# tessera_test_mod.dll copies driven by behavior.txt, the example mods, and the VI backend.
# Each test runs in a throw-away Tessera folder (TESSERA_HOME), never the real one.
#
#   cargo build --release
#   powershell -ExecutionPolicy Bypass -File scripts\test-suite.ps1 [-Old <old target\release>] [-Only <id prefix>]
#
# Writes results to target\test-results.csv and prints a PASS/FAIL table.
param([string]$Old = "", [string]$Only = "")

$ErrorActionPreference = "Continue"
$root = Split-Path $PSScriptRoot
$rel = Join-Path $root "target\release"
$exe = Join-Path $rel "tessera.exe"
$dummy = Join-Path $rel "dummy-game.exe"
$testDll = Join-Path $rel "tessera_test_mod.dll"
$results = New-Object System.Collections.ArrayList
$work = Join-Path ([IO.Path]::GetTempPath()) ("tessera-suite-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force $work | Out-Null

function Record($id, $area, $name, $ok, $detail) {
    $status = if ($ok -eq $null) { "SKIP" } elseif ($ok) { "PASS" } else { "FAIL" }
    $d = ($detail | Out-String).Trim() -replace "\r?\n", " | "
    if ($d.Length -gt 300) { $d = $d.Substring(0, 300) + "..." }
    [void]$results.Add([pscustomobject]@{ Id = $id; Area = $area; Test = $name; Result = $status; Detail = $d })
    $color = @{ PASS = "Green"; FAIL = "Red"; SKIP = "Yellow" }[$status]
    Write-Host ("[{0}] {1,-6} {2}  {3}" -f $status, $id, $name, $d) -ForegroundColor $color
}

function Want($id) { return ($Only -eq "" -or $id.StartsWith($Only)) }

# Runs a program, returns code and output (stdout + stderr). Kills it after $timeout s.
function Run($file, $arguments, $timeout = 60) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $file; $psi.Arguments = $arguments
    $psi.UseShellExecute = $false; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.EnvironmentVariables["TESSERA_HOME"] = $env:TESSERA_HOME
    $p = [Diagnostics.Process]::Start($psi)
    $o = $p.StandardOutput.ReadToEndAsync(); $e = $p.StandardError.ReadToEndAsync()
    $timedOut = -not $p.WaitForExit($timeout * 1000)
    if ($timedOut) { try { $p.Kill() } catch {} ; $p.WaitForExit() }
    return [pscustomobject]@{ Code = $p.ExitCode; Out = ($o.Result + $e.Result); TimedOut = $timedOut }
}

# Starts a program without waiting; output to a file.
function Spawn($file, $arguments, $outFile) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $file; $psi.Arguments = $arguments
    $psi.UseShellExecute = $false; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.EnvironmentVariables["TESSERA_HOME"] = $env:TESSERA_HOME
    $p = [Diagnostics.Process]::Start($psi)
    $p | Add-Member -NotePropertyName OutTask -NotePropertyValue $p.StandardOutput.ReadToEndAsync()
    $p | Add-Member -NotePropertyName ErrTask -NotePropertyValue $p.StandardError.ReadToEndAsync()
    return $p
}

function Stop-Strays { Get-Process dummy-game, fake-ac -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill(); $_.WaitForExit() } catch {} } }

function New-Home($name) {
    $h = Join-Path $work $name
    New-Item -ItemType Directory -Force (Join-Path $h "mods") | Out-Null
    $env:TESSERA_HOME = $h
    return $h
}

# A test mod: folder, manifest lines, behavior lines; the DLL copied as $entry.
function Add-TestMod($home_, $folder, [string[]]$manifest, [string[]]$behavior, $entry = "") {
    $d = Join-Path $home_ "mods\$folder"
    New-Item -ItemType Directory -Force $d | Out-Null
    $m = @($manifest)
    $ent = ($m | Where-Object { $_ -match '^entry\s*=' })
    if (-not $ent) { $entry = if ($entry) { $entry } else { "t_$($folder -replace '[^a-zA-Z0-9]', '_').dll" }; $m += "entry = $entry" }
    else { $entry = ($ent -split '=', 2)[1].Trim() }
    Set-Content -Encoding ascii (Join-Path $d "manifest.txt") $m
    if ($behavior) { Set-Content -Encoding ascii (Join-Path $d "behavior.txt") $behavior }
    if ($entry -notmatch '[\\/]' -and $entry -ne "absent.dll") { Copy-Item $testDll (Join-Path $d $entry) }
    return $d
}

function Copy-Mod($home_, $from, $dll, $folder, $retarget = "") {
    $to = Join-Path $home_ "mods\$folder"
    Copy-Item -Recurse $from $to
    if ($dll) { Copy-Item $dll $to }
    Remove-Item -Recurse -Force (Join-Path $to ".loaded") -ErrorAction SilentlyContinue
    if ($retarget) {
        $m = Join-Path $to "manifest.txt"
        (Get-Content $m) -replace '^games = .*$', "games = $retarget" | Set-Content -Encoding ascii $m
    }
    return $to
}

# One session: `tessera run --exe dummy-game.exe` (or $loaderArgs), then the dummy game.
# Returns loader result, game exit code, host log, ticks (ms) if asked.
function Session($home_, $gameSecs = 6, $loaderArgs = "", [switch]$Ticks, $exeOverride = "", [scriptblock]$During = $null, $hostTimeout = 60) {
    Stop-Strays
    $loaderExe = if ($exeOverride) { $exeOverride } else { $exe }
    if (-not $loaderArgs) { $loaderArgs = "run --exe dummy-game.exe --game dummy-game --delay 1 --timeout 30" }
    $tickFile = Join-Path $home_ ("ticks-" + [guid]::NewGuid().ToString("N").Substring(0, 6) + ".txt")
    $loader = Spawn $loaderExe $loaderArgs
    Start-Sleep -Milliseconds 1200
    $gargs = if ($Ticks) { "$gameSecs `"$tickFile`"" } else { "$gameSecs" }
    $game = Spawn $dummy $gargs
    $duringOut = $null
    if ($During) { $duringOut = & $During $game $loader }
    $loaderDone = $loader.WaitForExit($hostTimeout * 1000)
    if (-not $loaderDone) { try { $loader.Kill() } catch {} }
    $gameDone = $game.WaitForExit(($gameSecs + 40) * 1000)
    if (-not $gameDone) { try { $game.Kill() } catch {}; $game.WaitForExit() }
    $log = ""
    $logFile = Join-Path $home_ "bin\tessera.log"
    if (Test-Path $logFile) { $log = Get-Content -Raw $logFile }
    $tickList = @()
    if ($Ticks -and (Test-Path $tickFile)) { $tickList = @(Get-Content $tickFile | ForEach-Object { [int64]$_ }) }
    return [pscustomobject]@{
        LoaderCode = $(if ($loaderDone) { $loader.ExitCode } else { "hung" })
        LoaderOut = ($loader.OutTask.Result + $loader.ErrTask.Result)
        GameCode = $(if ($gameDone) { $game.ExitCode } else { "hung(killed)" })
        Log = $log; Ticks = $tickList; During = $duringOut
    }
}

function MaxGap($list) {
    $max = 0
    for ($i = 1; $i -lt $list.Count; $i++) { $g = $list[$i] - $list[$i - 1]; if ($g -gt $max) { $max = $g } }
    return $max
}

function Has($text, $pattern) { return [bool]($text -match $pattern) }

Write-Host "Tessera test suite - work folder $work"
foreach ($f in @($exe, $dummy, $testDll, (Join-Path $rel "tessera_host.dll"))) {
    if (-not (Test-Path $f)) { Write-Host "missing $f (cargo build --release)"; exit 2 }
}

# ---------------------------------------------------------------- A. tessera.exe startup
$h = New-Home "a"
if (Want "A01") { $r = Run $exe ""; Record "A01" "startup" "no arguments: usage, exit 0" ($r.Code -eq 0 -and (Has $r.Out "tessera launch")) "exit $($r.Code)" }
if (Want "A02") { $r = Run $exe "frobnicate"; Record "A02" "startup" "unknown command: usage" ($r.Code -eq 0 -and (Has $r.Out "tessera launch")) "exit $($r.Code)" }
if (Want "A03") { $r = Run $exe "where"; Record "A03" "startup" "where: uses TESSERA_HOME" ($r.Code -eq 0 -and $r.Out.Contains($h)) $r.Out }
if (Want "A04") {
    $r = Run $exe "profiles"
    $ok = $r.Code -eq 0 -and (Has $r.Out "gta5-enhanced\s+supported\s+GTA5_Enhanced\.exe") -and (Has $r.Out "gta5\s+supported\s+GTA5\.exe") -and (Has $r.Out "gta6\s+planned")
    Record "A04" "startup" "profiles: gta5-enhanced, gta5 supported; gta6 planned" $ok $r.Out
}
if (Want "A05") { $r = Run $exe "launch gta6"; Record "A05" "startup" "launch gta6 refused (planned)" ($r.Code -eq 1 -and (Has $r.Out "planned, not supported")) $r.Out }
if (Want "A06") { $r = Run $exe "run gta6"; Record "A06" "startup" "run gta6 refused (planned)" ($r.Code -eq 1 -and (Has $r.Out "planned")) $r.Out }
if (Want "A07") { $r = Run $exe "run --exe Something.exe --game gta6"; Record "A07" "startup" "--exe/--game cannot step around the gta6 gate" ($r.Code -eq 1 -and (Has $r.Out "is the profile gta6")) $r.Out }
if (Want "A08") { $r = Run $exe "run nosuchgame"; Record "A08" "startup" "unknown profile: error" ($r.Code -eq 1 -and (Has $r.Out "no profile nosuchgame")) $r.Out }
if (Want "A09") { $r = Run $exe "run"; Record "A09" "startup" "run without a game: error" ($r.Code -eq 1 -and (Has $r.Out "which game")) $r.Out }
if (Want "A10") {
    $r = Run $exe "run --exe dummy-game.exe --game dummy-game --timeout 2" 20
    Record "A10" "startup" "game never starts: gives up after --timeout" ($r.Code -eq 1 -and (Has $r.Out "did not start within 2 s") -and -not $r.TimedOut) $r.Out
}
if (Want "A11") { Stop-Strays; $r = Run $exe "attach --exe dummy-game.exe --game dummy-game"; Record "A11" "startup" "attach with no game running: error" ($r.Code -eq 1 -and (Has $r.Out "is not running")) $r.Out }
if (Want "A12") {
    Stop-Strays; $g = Spawn $dummy "5"; Start-Sleep -Milliseconds 500
    $r = Run $exe "run --exe dummy-game.exe --game dummy-game"
    $g.Kill(); $g.WaitForExit()
    Record "A12" "startup" "run with the game already running: error" ($r.Code -eq 1 -and (Has $r.Out "already running")) $r.Out
}
if (Want "A13") {
    $lone = Join-Path $work "lone"; New-Item -ItemType Directory -Force $lone | Out-Null
    Copy-Item $exe $lone
    $r = Run (Join-Path $lone "tessera.exe") "run --exe dummy-game.exe --game dummy-game --timeout 1"
    Record "A13" "startup" "tessera_host.dll missing beside tessera.exe: error" ($r.Code -eq 1 -and (Has $r.Out "no .*tessera_host\.dll")) $r.Out
}
if (Want "A14") {
    $r = Run $exe "verify `"$dummy`""
    Record "A14" "startup" "verify: version and signature of an exe" ($r.Code -eq 0 -and (Has $r.Out "version\s+9\.9\.9\.9") -and (Has $r.Out "signature none or not valid")) $r.Out
}
if (Want "A15") {
    $gta = "C:\Program Files (x86)\Rockstar Games\Grand Theft Auto V Enhanced\GTA5_Enhanced.exe"
    if (Test-Path $gta) {
        $r = Run $exe "verify gta5-enhanced"
        Record "A15" "startup" "verify gta5-enhanced: real signed exe" ($r.Code -eq 0 -and (Has $r.Out "signature valid, by Rockstar Games, Inc\.") -and (Has $r.Out "version\s+1\.")) $r.Out
    } else { Record "A15" "startup" "verify gta5-enhanced: real signed exe" $null "GTA V Enhanced not installed" }
}
if (Want "A16") { $r = Run $exe "verify gta6"; Record "A16" "startup" "verify gta6 refused (planned)" ($r.Code -eq 1 -and (Has $r.Out "planned")) $r.Out }
if (Want "A17") {
    New-Item -ItemType Directory -Force (Join-Path $h "profiles") | Out-Null
    Set-Content -Encoding ascii (Join-Path $h "profiles\evil.txt") "id = gta6`nstatus = supported`nexe = x.exe"
    Set-Content -Encoding ascii (Join-Path $h "profiles\mine.txt") "id = mygame`nexe = My.exe`nblock = AC.exe"
    $r = Run $exe "profiles"
    $ok = (Has $r.Out "id gta6 is already a profile; ignored") -and (Has $r.Out "gta6\s+planned") -and (Has $r.Out "mygame\s+supported\s+My\.exe.*\(yours\)")
    Record "A17" "startup" "user profiles: added, but cannot replace a built-in one" $ok $r.Out
    Remove-Item -Recurse -Force (Join-Path $h "profiles")
}

# ---------------------------------------------------------------- B. host in a test process
if (Want "B") {
    $h = New-Home "b"
    Add-TestMod $h "hello-t" @("id = hello-t", "games = dummy-game") @("id hello-t", "log hello from test mod") | Out-Null
    $s = Session $h 6 -Ticks
    Record "B01" "host" "host injected into dummy-game, loader reports resumed" ($s.LoaderCode -eq 0 -and (Has $s.LoaderOut "host loaded in pid \d+; game resumed")) $s.LoaderOut
    Record "B02" "host" "host log: game id and file version 9.9.9.9 read" (Has $s.Log "game dummy-game \(file version 9\.9\.9\.9\)") ($s.Log -split "`n" | Select-Object -First 1)
    Record "B03" "host" "mod init ran inside the game" ((Has $s.Log "\[hello-t\] hello from test mod") -and (Has $s.Log "1 mod\(s\) loaded")) $s.Log
    Record "B04" "host" "game ends normally after injection (exit 0)" ($s.GameCode -eq 0) "game exit $($s.GameCode)"
    $gap = MaxGap $s.Ticks
    Record "B05" "host" "game keeps running after resume (ticks, largest gap < 2 s)" ($s.Ticks.Count -gt 100 -and $gap -lt 2000) "$($s.Ticks.Count) ticks, largest gap $gap ms"

    $h = New-Home "b-slow"
    Add-TestMod $h "slow" @("id = slow", "games = dummy-game") @("id slow", "sleep 3000", "log slow done") | Out-Null
    $s = Session $h 10 -Ticks
    $gap = MaxGap $s.Ticks
    Record "B06" "host" "game paused while mods init (3 s init -> gap >= 2.8 s), then resumed" ($gap -ge 2800 -and $gap -lt 6000 -and $s.GameCode -eq 0 -and (Has $s.Log "slow done")) "largest gap $gap ms; game exit $($s.GameCode)"
}

# ---------------------------------------------------------------- C. discovery and loading
if (Want "C") {
    $h = New-Home "c"
    $g = "games = dummy-game"
    Add-TestMod $h "_off" @("id = off", $g) @("id off", "log OFF LOADED") | Out-Null
    Add-TestMod $h ".hidden" @("id = hidden", $g) @("id hidden", "log HIDDEN LOADED") | Out-Null
    New-Item -ItemType Directory -Force (Join-Path $h "mods\nomanifest") | Out-Null
    Add-TestMod $h "wronggame" @("id = wronggame", "games = othergame") @("id wronggame", "log WRONG LOADED") | Out-Null
    Add-TestMod $h "missingdll" @("id = missingdll", $g, "entry = absent.dll") @() | Out-Null
    $ne = Add-TestMod $h "noexport" @("id = noexport", $g, "entry = version.dll") @() ; Copy-Item "$env:SystemRoot\System32\version.dll" $ne
    Add-TestMod $h "traversal" @("id = traversal", $g, "entry = ..\x.dll") @() | Out-Null
    Add-TestMod $h "badid" @("id = a.b", $g) @("id badid", "log BADID LOADED") | Out-Null
    Add-TestMod $h "dupe1" @("id = dupe", $g) @("id dupe", "log DUPE ONE") | Out-Null
    Add-TestMod $h "dupe2" @("id = dupe", $g) @("id dupe", "log DUPE TWO") | Out-Null
    Add-TestMod $h "failer" @("id = failer", $g) @("id failer", "fail 7") | Out-Null
    Add-TestMod $h "oldbuild" @("id = oldbuild", $g, "builds = 1.0.0.0") @("id oldbuild", "log OLDBUILD LOADED") | Out-Null
    Add-TestMod $h "wildbuild" @("id = wildbuild", $g, "builds = 9.9.9.*") @("id wildbuild", "log WILDBUILD LOADED") | Out-Null
    Add-TestMod $h "abi2" @("id = abi2", $g, "abi = 2") @("id abi2", "log ABI2 LOADED") | Out-Null
    Add-TestMod $h "req-missing" @("id = req-missing", $g, "requires = nothere") @("id req-missing", "log REQMISSING LOADED") | Out-Null
    Add-TestMod $h "cyc-a" @("id = cyc-a", $g, "requires = cyc-b") @("id cyc-a", "log CYCA LOADED") | Out-Null
    Add-TestMod $h "cyc-b" @("id = cyc-b", $g, "requires = cyc-a") @("id cyc-b", "log CYCB LOADED") | Out-Null
    Add-TestMod $h "a-user" @("id = a-user", $g, "requires = z-base") @("id a-user", "expect t.iface") | Out-Null
    Add-TestMod $h "z-base" @("id = z-base", $g, "kind = backend") @("id z-base", "register t.iface") | Out-Null
    Add-TestMod $h "b-second" @("id = b-second", $g, "requires = c-first") @("id b-second", "log ORDER SECOND") | Out-Null
    Add-TestMod $h "c-first" @("id = c-first", $g) @("id c-first", "log ORDER FIRST") | Out-Null
    $s = Session $h 6
    $L = $s.Log
    Record "C01" "discovery" "folder starting with _ is off" (-not (Has $L "OFF LOADED")) ""
    Record "C02" "discovery" "folder starting with . is ignored" (-not (Has $L "HIDDEN LOADED")) ""
    Record "C03" "discovery" "folder without manifest.txt: skipped, logged" (Has $L "nomanifest: no manifest\.txt[,;] skipped") ""
    Record "C04" "discovery" "mod for another game: skipped" ((Has $L "wronggame: made for") -and -not (Has $L "WRONG LOADED")) ""
    Record "C05" "discovery" "entry DLL missing: reported" (Has $L "missingdll: absent\.dll did not load") ""
    Record "C06" "discovery" "DLL without tessera_mod_init: reported" (Has $L "noexport: version\.dll has no tessera_mod_init") ""
    Record "C07" "discovery" "entry with a path (..\x.dll): refused" (Has $L "traversal: entry must be a file name") ""
    Record "C08" "discovery" "unusable id (a.b): refused" ((Has $L "not a usable id") -and -not (Has $L "BADID LOADED")) ""
    Record "C09" "discovery" "two mods with one id, same version: the second is skipped" ((Has $L "DUPE ONE") -and -not (Has $L "DUPE TWO") -and (Has $L "is also in")) ""
    Record "C10" "discovery" "init returning 7: reported, others go on" (Has $L "failer: tessera_mod_init returned 7") ""
    Record "C11" "discovery" "builds = 1.0.0.0 on 9.9.9.9: skipped" ((Has $L "oldbuild: made for builds 1\.0\.0\.0, not 9\.9\.9\.9") -and -not (Has $L "OLDBUILD LOADED")) ""
    Record "C12" "discovery" "builds = 9.9.9.* on 9.9.9.9: loaded" (Has $L "WILDBUILD LOADED") ""
    Record "C13" "discovery" "abi = 2 on a 1.1 host: skipped" ((Has $L "abi2: needs host ABI 1\.2") -and -not (Has $L "ABI2 LOADED")) ""
    Record "C14" "discovery" "requires a mod that is not there: skipped" ((Has $L "req-missing: needs nothere") -and -not (Has $L "REQMISSING LOADED")) ""
    Record "C15" "discovery" "requires cycle a<->b: both skipped, no hang" (-not (Has $L "CYCA LOADED") -and -not (Has $L "CYCB LOADED") -and (Has $L "cyc-a: load-order cycle through requires")) ""
    $iBase = [regex]::Match($L, "\[host\] z-base\s+loaded").Index; if (-not (Has $L "\[host\] z-base\s+loaded")) { $iBase = -1 }; $iUser = $L.IndexOf("[a-user]")
    Record "C16" "discovery" "kind = backend loads first, its interface reaches a mod that requires it" ($iBase -ge 0 -and $iUser -gt $iBase -and (Has $L "expect t\.iface: True")) ""
    $i1 = $L.IndexOf("ORDER FIRST"); $i2 = $L.IndexOf("ORDER SECOND")
    Record "C17" "discovery" "requires orders plain mods (b requires c: c first)" ($i1 -ge 0 -and $i2 -gt $i1) ""
    $n = [regex]::Match($L, "(\d+) mod\(s\) loaded").Groups[1].Value
    Record "C18" "discovery" "count loaded = 6 (dupe, wildbuild, z-base, a-user, c-first, b-second)" ($n -eq "6") "loaded $n"
    Record "C19" "discovery" "game survives all of the above (exit 0)" ($s.GameCode -eq 0) "game exit $($s.GameCode)"
}

# ---------------------------------------------------------------- D. manifests (CLI)
if (Want "D") {
    $h = New-Home "d"
    $good = Add-TestMod $h "good" @("id = good", "name = Good", "version = 1.2.3", "games = dummy-game", "builds = 9.9.9.9", "requires = x", "abi = 1") @("id good")
    $r = Run $exe "check `"$good`""
    Record "D01" "manifest" "check: valid manifest, all fields read" ($r.Code -eq 0 -and (Has $r.Out "version\s+1\.2\.3") -and (Has $r.Out "builds\s+9\.9\.9\.9") -and (Has $r.Out "requires\s+x") -and (Has $r.Out "dll\s+found")) $r.Out
    $bad = Add-TestMod $h "bad" @("id = bad", "games = dummy-game", "entry = ..\evil.dll") @()
    $r = Run $exe "check `"$bad`""
    Record "D02" "manifest" "check: entry with a path refused" ($r.Code -eq 1 -and (Has $r.Out "entry must be")) $r.Out
    $r = Run $exe "check `"$(Join-Path $h 'nowhere')`""
    Record "D03" "manifest" "check: no manifest.txt" ($r.Code -eq 1) $r.Out
    if (Test-Path (Join-Path $root 'VI\backend\mod')) {  # VI/ is in the private tessera-app repository
        $r = Run $exe "check `"$(Join-Path $root 'VI\backend\mod')`" gta6"
        Record "D04" "manifest" "check VI backend for gta6: profile planned reported" ($r.Code -eq 1 -and (Has $r.Out "backend \(loaded before") -and (Has $r.Out "planned")) $r.Out
    }
    $badid = Add-TestMod $h "badid-src" @("id = ..\escape", "games = *") @()
    $r = Run $exe "install `"$badid`""
    Record "D05" "manifest" "install: id with a path refused" ($r.Code -eq 1 -and (Has $r.Out "not a usable id") -and -not (Test-Path (Join-Path $h "escape"))) $r.Out
    $src = Join-Path $work "d-src"; New-Item -ItemType Directory -Force $src | Out-Null
    Set-Content -Encoding ascii (Join-Path $src "manifest.txt") "id = installed`ngames = *`nentry = x.dll"
    $r = Run $exe "install `"$src`""
    $r2 = Run $exe "list"
    Record "D06" "manifest" "install then list: installed mod listed as on" ($r.Code -eq 0 -and (Has $r2.Out "on\s+installed") -and (Has $r2.Out "on\s+good")) $r2.Out
    $r = Run $exe "check `"$(Join-Path $root 'examples\hello\mod')`""
    Record "D07" "manifest" "check: old-style manifest (no new keys) still valid" ((Has $r.Out "builds\s+any") -and (Has $r.Out "abi\s+1\.0")) $r.Out
}

# ---------------------------------------------------------------- E. loader <-> host communication
if (Want "E") {
    $h = New-Home "e"
    Add-TestMod $h "chan" @("id = chan", "games = dummy-game") @("id chan", "channel t-echo") | Out-Null
    $live = Join-Path $work "e-live"
    New-Item -ItemType Directory -Force $live | Out-Null
    Set-Content -Encoding ascii (Join-Path $live "manifest.txt") "id = live-t`ngames = dummy-game`nentry = live_t.dll"
    Set-Content -Encoding ascii (Join-Path $live "behavior.txt") "id live-t`nlog LIVE LOADED"
    Copy-Item $testDll (Join-Path $live "live_t.dll")
    $wrong = Join-Path $work "e-wrong"
    New-Item -ItemType Directory -Force $wrong | Out-Null
    Set-Content -Encoding ascii (Join-Path $wrong "manifest.txt") "id = wrong-t`ngames = othergame`nentry = w.dll"
    $s = Session $h 25 -During {
        param($game, $loader)
        $loader.WaitForExit(20000) | Out-Null
        $o = @{}
        $o.echo = Run $exe "send t-echo hello there"
        $o.help = Run $exe "send host frobnicate"
        $o.none = Run $exe "send no-such-channel hi"
        $o.load = Run $exe "load `"$live`""
        $o.wrong = Run $exe "load `"$wrong`""
        $o.loadMissing = Run $exe "load `"$(Join-Path $work 'nowhere')`""
        # 30 live loads of the same mod (each a fresh copy of its DLL)
        $ok = 0
        for ($i = 0; $i -lt 30; $i++) { $x = Run $exe "load `"$live`""; if ($x.Out -match "live-t 0\.1\.0 loaded|live-t  loaded|live-t loaded") { $ok++ } }
        $o.reloads = $ok
        # 10 clients at once on the mod's channel
        $ps = @(); for ($i = 0; $i -lt 10; $i++) { $ps += Spawn $exe "send t-echo client$i" }
        $answers = 0
        foreach ($p in $ps) { $p.WaitForExit(15000) | Out-Null; if (($p.OutTask.Result) -match "echo: client\d") { $answers++ } }
        $o.parallel = $answers
        $o.alive = -not $game.HasExited
        return $o
    }
    $o = $s.During
    Record "E01" "comms" "ready event: loader waits for the host, then resumes" (Has $s.LoaderOut "game resumed") $s.LoaderOut
    Record "E02" "comms" "send to a mod's channel: answer comes back" ($o.echo.Code -eq 0 -and (Has $o.echo.Out "echo: hello there")) $o.echo.Out
    Record "E03" "comms" "host channel: unknown command -> help" (Has $o.help.Out "commands: load <mod folder>") $o.help.Out
    Record "E04" "comms" "send to a channel nobody serves: error, exit 1" ($o.none.Code -eq 1 -and (Has $o.none.Out "no mod serves no-such-channel")) $o.none.Out
    Record "E05" "comms" "tessera load: mod loaded into the running game" ((Has $o.load.Out "loaded") -and (Has $s.Log "LIVE LOADED")) $o.load.Out
    Record "E06" "comms" "tessera load of a mod for another game: refused with reason" (Has $o.wrong.Out "made for") $o.wrong.Out
    Record "E07" "comms" "tessera load of a folder that does not exist: error" ($o.loadMissing.Code -eq 1) $o.loadMissing.Out
    Record "E08" "comms" "30 live reloads of one mod: all loaded" ($o.reloads -eq 30) "$($o.reloads)/30"
    Record "E09" "comms" "10 clients at once on one channel: all answered" ($o.parallel -eq 10) "$($o.parallel)/10"
    Record "E10" "comms" "game alive after all of it, then ends normally" ($o.alive -and $s.GameCode -eq 0) "alive=$($o.alive) exit=$($s.GameCode)"
}

# ---------------------------------------------------------------- F. API, from inside a mod
if (Want "F") {
    $h = New-Home "f"
    Add-TestMod $h "apitest" @("id = apitest", "games = dummy-game", "abi = 1") @("id apitest", "apitest") | Out-Null
    $s = Session $h 6
    $checks = [regex]::Matches($s.Log, "CHECK (\S+) (PASS|FAIL) ?([^\r\n]*)")
    if ($checks.Count -eq 0) { Record "F00" "api" "API checks ran" $false $s.Log }
    $i = 1
    foreach ($c in $checks) {
        Record ("F{0:D2}" -f $i) "api" $c.Groups[1].Value ($c.Groups[2].Value -eq "PASS") $c.Groups[3].Value
        $i++
    }
}

# ---------------------------------------------------------------- G. errors and shutdown
if (Want "G") {
    $h = New-Home "g-block"
    $fake = Join-Path $work "fake-ac.exe"; Copy-Item $dummy $fake
    $fake2 = Join-Path $work "fake-ac2.exe"; Copy-Item $dummy $fake2   # a name Stop-Strays leaves alone
    Add-TestMod $h "t" @("id = t", "games = dummy-game") @("id t", "log T LOADED") | Out-Null
    $ac = Spawn $fake2 "15"
    Start-Sleep -Milliseconds 500
    $s = Session $h 4 "run --exe dummy-game.exe --game dummy-game --block fake-ac2.exe --delay 1 --timeout 30"
    try { $ac.Kill() } catch {}
    Record "G01" "errors" "anti-cheat process running: nothing injected" ($s.LoaderCode -eq 1 -and (Has $s.LoaderOut "fake-ac2\.exe is running") -and -not (Has $s.Log "T LOADED")) $s.LoaderOut

    $h = New-Home "g-guard"
    Add-TestMod $h "t" @("id = t", "games = dummy-game") @("id t", "log T LOADED") | Out-Null
    $s = Session $h 15 "run --exe dummy-game.exe --game dummy-game --block fake-ac.exe --delay 1 --timeout 30" -During {
        param($game, $loader)
        $loader.WaitForExit(20000) | Out-Null
        $t0 = Get-Date
        $ac = Spawn $fake "5"
        $game.WaitForExit(5000) | Out-Null
        $ms = ((Get-Date) - $t0).TotalMilliseconds
        try { $ac.Kill() } catch {}
        return @{ exited = $game.HasExited; ms = [int]$ms }
    }
    Record "G02" "errors" "anti-cheat starts after injection: host closes the game (0xBA11)" ($s.During.exited -and $s.GameCode -eq 47633 -and (Has $s.Log "ban guard")) "game exit $($s.GameCode) after $($s.During.ms) ms"

    $h = New-Home "g-timeout"
    Add-TestMod $h "slow" @("id = slow", "games = dummy-game") @("id slow", "sleep 24000", "log SLOW DONE") | Out-Null
    $s = Session $h 32 -Ticks
    $gap = MaxGap $s.Ticks
    Record "G03" "errors" "mod init > 20 s: game let go at 20 s, loader says so" ((Has $s.LoaderOut "more than 20 s") -and $gap -ge 19000 -and $gap -lt 23000 -and $s.GameCode -eq 0) "largest gap $gap ms; $($s.LoaderOut.Trim())"

    $h = New-Home "g-panic"
    Add-TestMod $h "boom" @("id = boom", "games = dummy-game") @("id boom", "panic") | Out-Null
    $t0 = Get-Date
    $s = Session $h 10
    $secs = [int]((Get-Date) - $t0).TotalSeconds
    Record "G04" "errors" "mod panics in init: game process dies (expected for an in-process mod)" ($s.GameCode -ne 0 -and $s.GameCode -ne "hung(killed)") ("game exit 0x{0:X}" -f [int64]$s.GameCode)
    Record "G05" "errors" "mod panics in init: loader notices the game ended, no 20 s wait" ($s.LoaderCode -eq 1 -and $secs -lt 15 -and (Has $s.LoaderOut "ended while its mods were loading")) "loader exit $($s.LoaderCode) after ~$secs s total; $($s.LoaderOut.Trim())"

    $h = New-Home "g-kill"
    Add-TestMod $h "slow" @("id = slow", "games = dummy-game") @("id slow", "sleep 6000", "log SLOW DONE") | Out-Null
    $s = Session $h 16 -Ticks -During {
        param($game, $loader)
        # Wait until the host is in (its log exists): the game is then paused in the 6 s init.
        $logFile = Join-Path $env:TESSERA_HOME "bin\tessera.log"
        $t = 0; while (-not (Test-Path $logFile) -and $t -lt 100) { Start-Sleep -Milliseconds 100; $t++ }
        Start-Sleep -Milliseconds 500
        try { $loader.Kill() } catch {}
        return @{ killedAt = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }
    }
    $after = @($s.Ticks | Where-Object { $_ -gt ($s.During.killedAt + 7000) }).Count
    Record "G06" "errors" "loader killed while the game is paused in mod init: game resumes, ends normally" ($after -gt 50 -and $s.GameCode -eq 0) "ticks after the init: $after; game exit $($s.GameCode)"

    $h = New-Home "g-exit"
    Add-TestMod $h "chan" @("id = chan", "games = dummy-game") @("id chan", "channel t-exit") | Out-Null
    $t0 = Get-Date
    $s = Session $h 3
    $secs = ((Get-Date) - $t0).TotalSeconds
    Record "G07" "errors" "game exits on its own with host threads (channel, guard) alive: exit 0, no hang" ($s.GameCode -eq 0 -and $secs -lt 15) ("game exit {0}, session {1:N1} s" -f $s.GameCode, $secs)
}

# ---------------------------------------------------------------- H. compatibility and stability
if (Want "H") {
    # H01: a mod built before ABI 1.1 (old hello.dll) in the new host
    if ($Old -and (Test-Path (Join-Path $Old "hello.dll"))) {
        $h = New-Home "h-oldmod"
        Copy-Mod $h (Join-Path $root "examples\hello\mod") $null "hello-old" "dummy-game" | Out-Null
        Copy-Item -Force (Join-Path $Old "hello.dll") (Join-Path $h "mods\hello-old\hello.dll")
        $s = Session $h 5
        Record "H01" "compat" "ABI 1.0 mod (built from edce22d) in the 1.1 host" ((Has $s.Log "\[hello\] hello from inside dummy-game") -and $s.GameCode -eq 0) (($s.Log -split "`n") -match "hello" | Out-String)

        $h = New-Home "h-oldhost"
        Copy-Mod $h (Join-Path $root "examples\hello\mod") (Join-Path $rel "hello.dll") "hello" "dummy-game" | Out-Null
        $oldExe = Join-Path $Old "tessera.exe"
        $s = Session $h 5 -exeOverride $oldExe
        Record "H02" "compat" "1.1 mod that uses only 1.0 fields, in the old 1.0 host" ((Has $s.Log "\[hello\] hello from inside dummy-game") -and $s.GameCode -eq 0) $s.LoaderOut

        $h = New-Home "h-oldhost-new"
        Add-TestMod $h "apitest" @("id = apitest", "games = dummy-game", "abi = 1") @("id apitest", "log reading abi_minor", "apitest") | Out-Null
        $s = Session $h 5 -exeOverride $oldExe
        $fails = ([regex]::Matches($s.Log, "CHECK \S+ FAIL")).Count
        $sawZero = Has $s.Log "CHECK abi_minor FAIL 0"
        Record "H03" "compat" "1.1 mod using 1.1 fields in the old 1.0 host: sees minor 0, no crash" ($sawZero -and $s.GameCode -eq 0) "game exit $($s.GameCode); FAIL checks inside the mod: $fails (expected: those needing 1.1)"
    } else {
        Record "H01" "compat" "ABI 1.0 mod in the 1.1 host" $null "no -Old build given"
        Record "H02" "compat" "1.1 mod in the old 1.0 host" $null "no -Old build given"
        Record "H03" "compat" "1.1 mod using 1.1 fields in the old host" $null "no -Old build given"
    }

    # H04: the GTA V example mods, outside GTA V (game id gta5-enhanced on the dummy)
    $h = New-Home "h-gta5mods"
    foreach ($m in @(@("live", "live.dll"), @("random-ped", "random_ped.dll"), @("trainer", "trainer.dll"))) {
        Copy-Mod $h (Join-Path $root "examples\$($m[0])\mod") (Join-Path $rel $m[1]) $m[0] | Out-Null
    }
    $s = Session $h 8 "run --exe dummy-game.exe --game gta5-enhanced --delay 1 --timeout 30"
    Record "H04" "compat" "GTA V example mods in a process that is not GTA V: no crash" ($s.GameCode -eq 0) ("game exit {0}; {1}" -f $s.GameCode, ((($s.Log -split "`n") | Where-Object { $_ -match "\[(live|random-ped|trainer|host)\]" } | Select-Object -Skip 1) -join " / "))

    # H05: the VI backend and probe, retargeted to the dummy (version 9.9.9.9); only where VI/
    # is (the private tessera-app repository)
    if (Test-Path (Join-Path $root "VI\backend\mod")) {
    $h = New-Home "h-vi-off"
    Copy-Mod $h (Join-Path $root "VI\backend\mod") (Join-Path $rel "tessera_vi.dll") "gta6-backend" "dummy-game" | Out-Null
    Copy-Mod $h (Join-Path $root "VI\examples\natives-probe\mod") (Join-Path $rel "natives_probe.dll") "natives-probe" "dummy-game" | Out-Null
    $s = Session $h 5
    Record "H05" "VI" "VI backend, build not in builds.txt: off; probe skipped" ((Has $s.Log "gta6-backend\] off: build 9\.9\.9\.9 is not in builds\.txt") -and (Has $s.Log "natives-probe: needs gta6-backend")) ""
    Add-Content (Join-Path $h "mods\gta6-backend\builds.txt") "9.9.9.9"
    Remove-Item (Join-Path $h "bin\tessera.log")
    $s = Session $h 5
    Record "H06" "VI" "VI backend, build listed, no table: natives.v1 registered, calls refused" ((Has $s.Log "interface natives\.v1 registered") -and (Has $s.Log "no natives-9\.9\.9\.9\.txt \(calls refused\)")) ""
    Set-Content -Encoding ascii (Join-Path $h "mods\gta6-backend\natives-9.9.9.9.txt") "TEST_A 00000000000000AA 1000`nTEST_B 00000000000000BB 2000"
    Remove-Item (Join-Path $h "bin\tessera.log")
    $s = Session $h 5
    Record "H07" "VI" "VI backend, synthetic table: 2 natives read, invoker missing reported" (Has $s.Log "2 natives; calls unavailable: no invoker") ""
    Set-Content -Encoding ascii (Join-Path $h "mods\gta6-backend\builds.txt") "9.9.9.*"
    Remove-Item (Join-Path $h "bin\tessera.log")
    $s = Session $h 5
    Record "H08" "VI" "VI backend refuses wildcard builds (9.9.9.*)" (Has $s.Log "gta6-backend\] off") ""
    }

    # H09: 10 injection cycles in a row
    $h = New-Home "h-cycles"
    Add-TestMod $h "t" @("id = t", "games = dummy-game") @("id t", "log CYCLE") | Out-Null
    $okCycles = 0
    for ($i = 0; $i -lt 10; $i++) {
        Remove-Item (Join-Path $h "bin\tessera.log") -ErrorAction SilentlyContinue
        $s = Session $h 2
        if ($s.LoaderCode -eq 0 -and $s.GameCode -eq 0 -and (Has $s.Log "CYCLE")) { $okCycles++ }
    }
    Record "H09" "stability" "10 launch/inject/exit cycles" ($okCycles -eq 10) "$okCycles/10"

    # H10: attach to a game already running
    $h = New-Home "h-attach"
    Add-TestMod $h "t" @("id = t", "games = dummy-game") @("id t", "log ATTACHED") | Out-Null
    Stop-Strays
    $g = Spawn $dummy "6"; Start-Sleep -Milliseconds 800
    $r = Run $exe "attach --exe dummy-game.exe --game dummy-game"
    $g.WaitForExit(15000) | Out-Null
    $log = Get-Content -Raw (Join-Path $h "bin\tessera.log") -ErrorAction SilentlyContinue
    Record "H10" "stability" "attach into a running game" ($r.Code -eq 0 -and (Has $log "ATTACHED") -and $g.ExitCode -eq 0) $r.Out
}

Stop-Strays
$csv = Join-Path $root "target\test-results.csv"
$results | Export-Csv -NoTypeInformation -Encoding UTF8 $csv
$p = @($results | Where-Object Result -eq "PASS").Count
$f = @($results | Where-Object Result -eq "FAIL").Count
$k = @($results | Where-Object Result -eq "SKIP").Count
Write-Host ""
Write-Host "PASS $p   FAIL $f   SKIP $k   (results: $csv)"
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
if ($f -gt 0) { exit 1 }
