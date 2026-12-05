# Signs every official preset of presets\src (one folder each: preset.txt, and optionally
# icon.png, README.txt) into <catalog>\<id>.tesa, then rewrites <catalog>\index.json.
# A game library of libs\ (libs\<name>\mod\manifest.txt, its games = the preset's id) goes into
# its preset as library\: the manifest and data files, the DLL built here, and dev\ (what mods
# need to use it). Then commit site\ and push: the Pages workflow publishes it.
#
#   .\scripts\publish-catalog.ps1 -Key D:\keys\tessera-official.key [-Out <folder>]
#
# -Out: where the .tesa files and index.json go (site\ by default, the site of this repository).
# The key is the private key made by `tessera preset keygen`; it must stay out of the
# repository, and its public key must be in presets\official-keys.txt (and tessera rebuilt).
param([Parameter(Mandatory)] [string]$Key, [string]$Out = "")
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$keyPath = (Resolve-Path $Key).Path
if ($keyPath.StartsWith($root.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {  # "\": tessera-cles is not inside tessera
    throw "la clé privée est dans le dépôt ($keyPath) : déplacez-la ailleurs, elle ne doit jamais être commitée"
}
$tessera = Join-Path $root 'target\release\tessera.exe'
if (-not (Test-Path $tessera)) { throw "$tessera introuvable : cargo build --release -p tessera" }

# The libraries, built.
$libs = @(Get-ChildItem (Join-Path $root 'libs') -Directory -ErrorAction SilentlyContinue | Where-Object { Test-Path (Join-Path $_.FullName 'mod\manifest.txt') })
foreach ($lib in $libs) {
    $crate = (Select-String -Path (Join-Path $lib.FullName 'Cargo.toml') -Pattern '^name\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
    cargo build --release -p $crate
    if ($LASTEXITCODE) { throw "échec de la compilation de $crate" }
}
function Field($manifest, $key) {
    $line = Get-Content $manifest | Where-Object { $_ -match "^\s*$key\s*=" } | Select-Object -First 1
    if ($line) { return ($line -split '=', 2)[1].Trim() } else { return "" }
}

$catalog = if ($Out) { New-Item -ItemType Directory -Force $Out | Out-Null; (Resolve-Path $Out).Path } else { Join-Path $root 'site' }
$sources = Get-ChildItem (Join-Path $root 'presets\src') -Directory
if (-not $sources) { Write-Host "presets\src est vide : rien à signer" }
$stageRoot = Join-Path ([IO.Path]::GetTempPath()) ("tessera-publish-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
try {
    foreach ($src in $sources) {
        $stage = Join-Path $stageRoot $src.Name
        New-Item -ItemType Directory -Force $stageRoot | Out-Null
        Copy-Item $src.FullName $stage -Recurse
        foreach ($lib in $libs) {
            $manifest = Join-Path $lib.FullName 'mod\manifest.txt'
            $games = (Field $manifest 'games') -split ',' | ForEach-Object { $_.Trim() }
            if ($games -notcontains $src.Name) { continue }
            $entry = Field $manifest 'entry'
            $dest = Join-Path $stage 'library'
            New-Item -ItemType Directory -Force $dest | Out-Null
            Get-ChildItem (Join-Path $lib.FullName 'mod') -File | Where-Object { $_.Extension -ne '.dll' } | Copy-Item -Destination $dest
            Copy-Item (Join-Path $root "target\release\$entry") $dest
            if (Test-Path (Join-Path $lib.FullName 'dev')) {
                Copy-Item (Join-Path $lib.FullName 'dev') (Join-Path $dest 'dev') -Recurse
                # The mods' side of the library, also on the site (linked from index.html).
                $site = Join-Path $catalog "dev\$(Field $manifest 'id')"
                New-Item -ItemType Directory -Force $site | Out-Null
                Get-ChildItem (Join-Path $lib.FullName 'dev') -File | Copy-Item -Destination $site
            }
            Write-Host "$($src.Name) : avec la librairie $(Field $manifest 'id') $(Field $manifest 'version')"
        }
        $out = Join-Path $catalog "$($src.Name).tesa"
        & $tessera preset sign $stage --key $keyPath -o $out
        if ($LASTEXITCODE) { throw "échec de la signature de $($src.Name)" }
    }
} finally {
    Remove-Item -Recurse -Force $stageRoot -ErrorAction SilentlyContinue
}
# Refuses any .tesa that this build does not take as official.
& $tessera preset index $catalog
if ($LASTEXITCODE) { throw "index.json non écrit" }
