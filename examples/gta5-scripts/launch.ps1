# Starts GTA V Enhanced (story mode, no BattlEye) with the Tessera mods, then loads the
# trainer into the running game (F5 god, F6 speed, F8 fly, F9 noclip).
$root = Split-Path (Split-Path $PSScriptRoot)
$t = Join-Path $root "target\release\tessera.exe"

if (Get-Process GTA5_Enhanced -ErrorAction SilentlyContinue) {
    Write-Host "GTA V is already running: close it first (the mods load as it starts)."
    exit 1
}
Write-Host "Starting GTA V with the mods... (click Play in the Rockstar launcher if it asks)"
& $t launch gta5-enhanced --delay 8
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $t load (Join-Path $root "examples\trainer\mod")
Write-Host "Done. Trainer: F5 god, F6 speed, F8 fly, F9 noclip. Console: tessera send live <commands>"
