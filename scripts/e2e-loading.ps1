# End-to-end test of the loading features taken from other mod loaders, without any game:
# dependencies and versions, settings, signature files, load-failure diagnosis, crash reports,
# paused start, load_at, and the proxy version.dll. The "game" is dummy-game.exe; the mods
# are copies of tessera_test_mod.dll. Everything happens in a throw-away TESSERA_HOME.
# Run after `cargo build --release`. Exits non-zero when something is not as expected.
$ErrorActionPreference = "Continue"
$root = Split-Path $PSScriptRoot
$rel = Join-Path $root "target\release"
$t = Join-Path $rel "tessera.exe"
$home_ = Join-Path ([IO.Path]::GetTempPath()) ("tessera-loading-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
$mods = Join-Path $home_ "mods"; $gamedir = Join-Path $home_ "game"
New-Item -ItemType Directory -Force $mods, $gamedir, (Join-Path $home_ "profiles") | Out-Null
$utf8 = New-Object Text.UTF8Encoding $false
function W($path, $text) { [IO.File]::WriteAllText($path, $text, $utf8) }
function Mod($folder, $manifest, $behavior) {
    $d = Join-Path $mods $folder
    New-Item -ItemType Directory -Force $d | Out-Null
    Copy-Item (Join-Path $rel "tessera_test_mod.dll") $d
    W (Join-Path $d "manifest.txt") ("entry = tessera_test_mod.dll`ngames = dummy`n" + $manifest)
    W (Join-Path $d "behavior.txt") $behavior
    return $d
}
$env:TESSERA_HOME = $home_
$log = Join-Path $home_ "bin\tessera.log"
$failed = New-Object System.Collections.ArrayList
function Expect($what, $text, [string[]]$patterns) {
    foreach ($p in $patterns) {
        if ($text -notmatch $p) { [void]$failed.Add("$what`: missing $p") }
    }
}
function Take-Log { $l = if (Test-Path $log) { Get-Content $log -Raw } else { "" }; Remove-Item $log -ErrorAction SilentlyContinue; return $l }

Copy-Item (Join-Path $rel "dummy-game.exe") $gamedir
$game = Join-Path $gamedir "dummy-game.exe"
W (Join-Path $home_ "profiles\dummy.txt") "id = dummy`nname = Dummy`nexe = dummy-game.exe`ninstall = $gamedir`nstarter = dummy-game.exe`nready = none`ndelay = 1`n"

# 1. Dependencies, versions, settings, signatures, diagnosis, crash report.
$b = Mod "base" "id = base`nversion = 2.0`nsetting.speed = float 1.0 0.1..10`nsetting.mode = choice normal normal|hard`nsetting.god = bool" "id base`nsettings`nsignature mz"
W (Join-Path $b "settings.txt") "speed = 3.5`nmode = insane`ngod = on`n"
New-Item -ItemType Directory -Force (Join-Path $b "signatures") | Out-Null
W (Join-Path $b "signatures\dummy.txt") "mz = 4D 5A 90 | +2`n"
Mod "old-base" "id = base`nversion = 1.0" "id old-base" | Out-Null
Mod "needy" "id = needy`nrequires = base >=3`nreason.base = the v3 hooks" "id needy" | Out-Null
Mod "breaker" "id = breaker`nbreaks = base ^2" "id breaker" | Out-Null
Mod "aaa" "id = aaa`nafter = base`nrecommends = ghost" "id aaa`nlog AFTER BASE" | Out-Null
$x = Mod "x86" "id = x86" ""
Copy-Item "$env:SystemRoot\SysWOW64\version.dll" (Join-Path $x "tessera_test_mod.dll") -Force
Mod "zz-crasher" "id = crasher`nrequires = base" "id crasher`ncrash 1500" | Out-Null

$plan = & $t plan dummy | Out-String
Expect "plan" $plan @("1\. base", "2\. aaa", "old-base: base 1\.0 is also in base", "needy: needs base >=3, but base 2\.0 is installed \(the v3 hooks\)", "breaker: cannot run beside base 2\.0", "aaa works better with ghost")

$loader = Start-Process -PassThru -NoNewWindow $t "run dummy --timeout 30"
Start-Sleep 2
$g = Start-Process -PassThru -NoNewWindow $game "6"
$loader.WaitForExit(); $g.WaitForExit()
$L = Take-Log
Expect "run" $L @(
    "\[base\] settings speed=3\.5 mode=normal god=true refused 1",
    "\[base\] signature mz at \+0x2",
    "settings\.txt: mode: `"insane`" is not one of normal, hard",
    "x86: tessera_test_mod\.dll did not load: Windows error 193 .*built for 32-bit",
    "the game crashed: report in"
)
if ($L.IndexOf("AFTER BASE") -lt $L.IndexOf("base 2.0 loaded")) { [void]$failed.Add("run: aaa loaded before base") }
$crash = & $t crashes | Out-String
Expect "crash report" $crash @("game          dummy", "SUSPECT       crasher", "writing 0x10", "minidump      .*\.dmp")

Get-ChildItem $mods | Where-Object { $_.Name -ne "base" } | Remove-Item -Recurse -Force
W (Join-Path $b "behavior.txt") "id base`nlog BASE IN"

# 2. Paused start: the mods are in before the game prints anything.
$out = & $t start $game -- 2 | Out-String
Start-Sleep 3
$L = Take-Log
Expect "start" ($out + $L) @("started paused", "\[base\] BASE IN", "1 mod\(s\) loaded")

# 3. load_at: the game's first call to an import waits for the mods.
$out = & $t start $game --load-at version.dll!GetFileVersionInfoSizeW -- 2 | Out-String
Start-Sleep 3
$L = Take-Log
Expect "load_at" ($out + $L) @("the game called version\.dll!GetFileVersionInfoSizeW", "\[base\] BASE IN", "version info 700 bytes")

# 4. The proxy version.dll: the mods load with tessera.exe not running.
$out = & $t proxy install dummy | Out-String
Expect "proxy install" $out @("installed version\.dll")
$g = Start-Process -PassThru -NoNewWindow $game "2"
$g.WaitForExit()
$L = Take-Log
Expect "proxy" $L @("game dummy", "\[base\] BASE IN", "1 mod\(s\) loaded")
$out = & $t proxy remove dummy | Out-String
Expect "proxy remove" $out @("removed")
if (Test-Path (Join-Path $gamedir "version.dll")) { [void]$failed.Add("proxy remove: version.dll still there") }
W (Join-Path $home_ "profiles\dummy.txt") "id = dummy`nname = Dummy`nexe = dummy-game.exe`ninstall = $gamedir`nblock = EasyAntiCheat.exe`n"
$out = & $t proxy install dummy 2>&1 | Out-String
Expect "proxy refused" $out @("has an anti-cheat")
if (Test-Path (Join-Path $gamedir "version.dll")) { [void]$failed.Add("proxy: installed despite the anti-cheat") }

Get-Process dummy-game -ErrorAction SilentlyContinue | Stop-Process -Force
Remove-Item -Recurse -Force $home_ -ErrorAction SilentlyContinue
if ($failed.Count) { $failed | ForEach-Object { Write-Host "FAIL $_" }; Write-Host "e2e-loading FAILED"; exit 1 }
Write-Host "e2e-loading ok"
