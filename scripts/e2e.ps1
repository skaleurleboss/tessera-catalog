# End-to-end test of the loader without any game: loads the host into dummy-game.exe (a
# stand-in with the synthetic version 9.9.9.9) from a throw-away Tessera folder, with the
# hello mod, the GTA VI backend and the natives probe retargeted to "dummy-game".
# Run after `cargo build --release`. Exits non-zero when the host log is not as expected.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
$rel = Join-Path $root "target\release"
$home_ = Join-Path ([IO.Path]::GetTempPath()) ("tessera-e2e-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
$mods = Join-Path $home_ "mods"
New-Item -ItemType Directory -Force $mods | Out-Null

function Add-Mod($from, $dll, $name) {
    $to = Join-Path $mods $name
    Copy-Item -Recurse (Join-Path $root $from) $to
    Copy-Item (Join-Path $rel $dll) $to
    $m = Join-Path $to "manifest.txt"
    (Get-Content $m) -replace '^games = gta6$', 'games = dummy-game' | Set-Content -Encoding utf8 $m
}
Add-Mod "examples\hello\mod" "hello.dll" "hello"
# The GTA VI backend lives in the private tessera-app repository: tested only when it is here.
$vi = Test-Path (Join-Path $root "VI\backend\mod")
if ($vi) {
    Add-Mod "VI\backend\mod" "tessera_vi.dll" "gta6-backend"
    Add-Mod "VI\examples\natives-probe\mod" "natives_probe.dll" "natives-probe"
    Add-Content (Join-Path $mods "gta6-backend\builds.txt") "9.9.9.9"
}

$env:TESSERA_HOME = $home_
$loader = Start-Process -PassThru -NoNewWindow (Join-Path $rel "tessera.exe") "run --exe dummy-game.exe --game dummy-game --delay 1 --timeout 30"
Start-Sleep 2
$game = Start-Process -PassThru -NoNewWindow (Join-Path $rel "dummy-game.exe") "6"
$loader.WaitForExit(); $game.WaitForExit()
$log = Get-Content (Join-Path $home_ "bin\tessera.log") -Raw
Write-Host $log

$expect = if ($vi) { @(
    "\[gta6-backend\] build 9\.9\.9\.9: 0 natives",
    "interface natives\.v1 registered",
    "\[natives-probe\] natives\.v1: build 9\.9\.9\.9",
    "\[host\] 3 mod\(s\) loaded"
) } else { @("\[host\] 1 mod\(s\) loaded") }
$failed = $expect | Where-Object { $log -notmatch $_ }
Remove-Item -Recurse -Force $home_
if ($failed) { Write-Host "e2e FAILED, missing: $($failed -join '; ')"; exit 1 }
Write-Host "e2e ok"
