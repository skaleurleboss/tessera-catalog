# End-to-end test of making a mod: `tessera new` (Rust and C), `tessera dev --factice` (build,
# install, the stand-in game started with the mod), a change to the source rebuilt and replaced
# in the running game, `tessera send` to the mod's channel, `tessera log`. No real game.
# Everything happens in a throw-away TESSERA_HOME. Cargo runs offline (the crates the SDK needs
# are already in cargo's cache after building Tessera). Run after `cargo build --release`.
$ErrorActionPreference = "Continue"
$root = Split-Path $PSScriptRoot
$t = Join-Path $root "target\release\tessera.exe"
$home_ = Join-Path ([IO.Path]::GetTempPath()) ("tessera-dev-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Force $home_ | Out-Null
$env:TESSERA_HOME = $home_
$env:CARGO_NET_OFFLINE = "true"
$utf8 = New-Object Text.UTF8Encoding $false
$failed = New-Object System.Collections.ArrayList
function Expect($what, $text, [string[]]$patterns) {
    foreach ($p in $patterns) { if ($text -notmatch $p) { [void]$failed.Add("$what`: missing $p") } }
}
function Wait-For($file, $pattern, $seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        if ((Test-Path $file) -and ((Get-Content $file -Raw) -match $pattern)) { return $true }
        Start-Sleep -Milliseconds 300
    }
    return $false
}

# 1. A Rust mod: new, dev --factice, a change replaced live, its channel.
$out = & $t new demo-mod --in $home_ | Out-String
Expect "new" $out @("new mod demo-mod")
$proj = Join-Path $home_ "demo-mod"
foreach ($f in @("Cargo.toml", "src\lib.rs", "mod\manifest.txt", ".tessera-sdk\src\modkit.rs")) {
    if (-not (Test-Path (Join-Path $proj $f))) { [void]$failed.Add("new: no $f") }
}
$devlog = Join-Path $home_ "dev-out.txt"
$dev = Start-Process -PassThru -NoNewWindow -FilePath $t -ArgumentList "dev `"$proj`" --factice --for 240" -RedirectStandardOutput $devlog -RedirectStandardError "$devlog.err"
if (-not (Wait-For $devlog "\[demo-mod\] hello" 180)) { [void]$failed.Add("dev: the mod did not start in the stand-in game") }
$answer = & $t send demo-mod ping | Out-String
Expect "send" $answer @("demo-mod got: ping")
$lib = Join-Path $proj "src\lib.rs"
$src = [IO.File]::ReadAllText($lib).Replace('m.log(&greeting);', 'm.log(format!("{greeting}, second build"));')
[IO.File]::WriteAllText($lib, $src, $utf8)
if (-not (Wait-For $devlog "second build" 180)) { [void]$failed.Add("dev: the second build did not replace the first") }
$answer = & $t send demo-mod ping | Out-String
Expect "send after reload" $answer @("demo-mod got: ping")
Start-Sleep 1
$logout = & $t log -n 200 | Out-String
Expect "log" $logout @("the copy in the game stopped and undid its hooks", "demo-mod 0\.1\.0 loaded")
Stop-Process -Id $dev.Id -Force -ErrorAction SilentlyContinue
$dev.WaitForExit()
Start-Sleep 1
if (Get-Process dummy-game -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$root*" }) { [void]$failed.Add("dev: the stand-in game outlived tessera dev") }
$all = (Get-Content $devlog -Raw) + (Get-Content "$devlog.err" -Raw)
Expect "dev output" $all @("built and installed", "stand-in game started", "a change: building again", "in the game: demo-mod 0\.1\.0 loaded")

# 2. A C mod, if Visual Studio's C compiler is installed.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    & $t new c-demo --c --in $home_ | Out-Null
    $cproj = Join-Path $home_ "c-demo"
    $clog = Join-Path $home_ "dev-c.txt"
    $dev = Start-Process -PassThru -NoNewWindow -FilePath $t -ArgumentList "dev `"$cproj`" --factice --for 120" -RedirectStandardOutput $clog -RedirectStandardError "$clog.err"
    if (-not (Wait-For $clog "\[c-demo\] started in factice" 120)) { [void]$failed.Add("C: the mod did not start") ; Get-Content $clog, "$clog.err" | Write-Host }
    Stop-Process -Id $dev.Id -Force -ErrorAction SilentlyContinue
    $dev.WaitForExit()
} else {
    Write-Host "C mod: skipped, no Visual Studio Build Tools"
}

# 3. Game libraries (as an official preset installs them into <data>\libraries; the signature
#    side is covered by the unit tests): `tessera new --game` takes the mods' side of the
#    library, the project builds with it, and the plan loads the library only for its build.
$rel = Join-Path $root "target\release"
foreach ($l in @(@("gta5", "gta5-lib", "gta5_lib.dll"), @("cs2", "cs2-lib", "cs2_lib.dll"))) {
    $d = Join-Path $home_ "libraries\$($l[1])"
    New-Item -ItemType Directory -Force $d | Out-Null
    Copy-Item (Join-Path $root "libs\$($l[0])\mod\*") $d
    Copy-Item (Join-Path $root "libs\$($l[0])\dev") (Join-Path $d "dev") -Recurse
    Copy-Item (Join-Path $rel $l[2]) $d
}
$out = & $t new gta-demo --game gta5-enhanced --in $home_ | Out-String
Expect "new --game" $out @("with gta5-lib")
$gproj = Join-Path $home_ "gta-demo"
if (-not (Test-Path (Join-Path $gproj "src\gta5.rs"))) { [void]$failed.Add("new --game: no src\gta5.rs") }
Expect "new --game manifest" (Get-Content (Join-Path $gproj "mod\manifest.txt") -Raw) @("requires = gta5-lib")
# A use of the library's Rust side, so the build checks it compiles in a mod.
$glib = Join-Path $gproj "src\lib.rs"
$src = [IO.File]::ReadAllText($glib).Replace('    Ok(())
}', '    let gta = gta5::Gta5::get(m)?;
    gta.on_frame(m, |f| {
        let me = f.call("PLAYER_PED_ID", &[])?[0];
        let _ = gta5::vector(&f.call("GET_ENTITY_COORDS", &[me, gta5::bool(true)])?);
        Ok(())
    })
}')
[IO.File]::WriteAllText($glib, $src, $utf8)
$out = & $t dev $gproj --for 1 2>&1 | Out-String
Expect "dev with gta5-lib" $out @("built and installed", "no game is running")
$plan = & $t plan gta5-enhanced --version 1.0.1158.16 | Out-String
Expect "plan 1158.16" $plan @("1\. gta5-lib .*libraries/gta5-lib", "\d+\. gta-demo")
$plan = & $t plan gta5-enhanced --version 1.0.999.0 | Out-String
Expect "plan other build" $plan @("gta5-lib: made for builds 1\.0\.1158\.16", "gta-demo: needs gta5-lib")
$plan = & $t plan gta5 | Out-String
if ($plan -match "gta5-lib") { [void]$failed.Add("plan: gta5-lib offered to another game") }

# The CS2 library in the stand-in game, started without -insecure: it stays off, and the mod
# that requires it is not loaded.
& $t new cs-demo --game cs2 --in $home_ | Out-Null
$cslog = Join-Path $home_ "dev-cs.txt"
$dev = Start-Process -PassThru -NoNewWindow -FilePath $t -ArgumentList "dev `"$(Join-Path $home_ 'cs-demo')`" --factice --for 200" -RedirectStandardOutput $cslog -RedirectStandardError "$cslog.err"
if (-not (Wait-For $cslog "cs-demo: needs cs2-lib" 180)) { [void]$failed.Add("cs2: the mod was not held back") }
Expect "cs2-lib off" (Get-Content $cslog -Raw) @("\[cs2-lib\] did not start: the game was not started with -insecure")
Stop-Process -Id $dev.Id -Force -ErrorAction SilentlyContinue
$dev.WaitForExit()

# 4. Mods that are not DLLs: Lua and WebAssembly, run by the runtimes that come with Tessera,
#    calling a library by name (the test mod serving `call.test-lib`): values both ways, a
#    function the library calls back from its own thread, errors, the channel, a live change.
$tl = Join-Path $home_ "mods\test-lib"
New-Item -ItemType Directory -Force $tl | Out-Null
[IO.File]::WriteAllText("$tl\manifest.txt", "id = test-lib`nversion = 1.0.0`ngames = *`nentry = tessera_test_mod.dll`nkind = backend`n", $utf8)
[IO.File]::WriteAllText("$tl\behavior.txt", "id test-lib`ncalls test-lib`n", $utf8)
Copy-Item (Join-Path $rel "tessera_test_mod.dll") $tl
& $t new lua-demo --lua --in $home_ | Out-Null
$lua = Join-Path $home_ "lua-demo"
[IO.File]::AppendAllText("$lua\manifest.txt", "requires = test-lib`n", $utf8)
[IO.File]::AppendAllText("$lua\main.lua", @'

local t = tessera.lib("test-lib")
tessera.log("add " .. t.add(2, 3))
local s, f = t:greet("lua")
tessera.log(s .. " " .. f)
t.tick(function(i) if i == 3 then tessera.log("tick 3 from lua") end end)
local ok, err = pcall(function() return t.nope() end)
tessera.log("caught: " .. tostring(err):match("[^\n]*"))
'@, $utf8)
Expect "check lua" (& $t check $lua | Out-String) @("script\s+found \(run by lua-lib", "requires\s+test-lib, lua-lib")
$ll = Join-Path $home_ "dev-lua.txt"
$dev = Start-Process -PassThru -NoNewWindow -FilePath $t -ArgumentList "dev `"$lua`" --factice --for 200" -RedirectStandardOutput $ll -RedirectStandardError "$ll.err"
if (-not (Wait-For $ll "tick 3 from lua" 120)) { [void]$failed.Add("lua: the library did not call the script back") }
Expect "lua" (Get-Content $ll -Raw) @("\[lua-demo\] add 5", "\[lua-demo\] hello lua 0\.5", "caught: .*test-lib\.nope: no function nope", "lua-demo 0\.1\.0 loaded \(run by lua-lib\)")
Expect "lua send" (& $t send lua-demo ping | Out-String) @("lua-demo got: ping")
[IO.File]::AppendAllText("$lua\main.lua", "`ntessera.log('second version')`n", $utf8)
if (-not (Wait-For $ll "second version" 60)) { [void]$failed.Add("lua: the change was not run") }
Expect "lua reload" (Get-Content $ll -Raw) @("\[lua-demo\] stopped", "\(live\) lua-demo 0\.1\.0 loaded \(run by lua-lib\)")
Stop-Process -Id $dev.Id -Force -ErrorAction SilentlyContinue
$dev.WaitForExit()

& $t new wasm-demo --wasm --in $home_ | Out-Null
$wp = Join-Path $home_ "wasm-demo"
[IO.File]::AppendAllText("$wp\mod\manifest.txt", "requires = test-lib`n", $utf8)
$src = [IO.File]::ReadAllText("$wp\src\lib.rs").Replace("    0`n}", @'
    let t = Lib("test-lib");
    log(&format!("add {:?}", t.call("add", &[Value::Int(2), Value::Int(3)])));
    log(&format!("greet {:?}", t.call("greet", &[Value::str("wasm")])));
    log(&format!("nope {:?}", t.call("nope", &[])));
    let _ = t.call("tick", &[Value::function("on_tick")]);
    0
}

#[no_mangle]
pub extern "C" fn on_tick(args: *mut u8, len: usize) {
    if tessera::args(args, len).first().and_then(|v| v.as_int()) == Some(3) {
        log("tick 3 from wasm");
    }
}
'@.Replace("`r`n", "`n"))
[IO.File]::WriteAllText("$wp\src\lib.rs", $src, $utf8)
$wl = Join-Path $home_ "dev-wasm.txt"
$dev = Start-Process -PassThru -NoNewWindow -FilePath $t -ArgumentList "dev `"$wp`" --factice --for 200" -RedirectStandardOutput $wl -RedirectStandardError "$wl.err"
if (-not (Wait-For $wl "tick 3 from wasm" 180)) { [void]$failed.Add("wasm: the library did not call the module back"); Get-Content $wl, "$wl.err" | Select-Object -Last 20 | Write-Host }
Expect "wasm" (Get-Content $wl -Raw) @("add Ok\(\[Int\(5\)\]\)", 'greet Ok\(\[Str\("hello wasm"\), Float\(0\.5\)\]\)', 'nope Err\("test-lib\.nope: no function nope"\)', "wasm-demo 0\.1\.0 loaded \(run by wasm-lib\)")
Expect "wasm send" (& $t send wasm-demo ping | Out-String) @("wasm-demo got: ping")
Stop-Process -Id $dev.Id -Force -ErrorAction SilentlyContinue
$dev.WaitForExit()

# 5. A library of one's own: tessera new --library, tried in the stand-in game, then a Lua mod
#    made with --uses loaded into that running game; tessera libs and doc show it all.
& $t new my-lib --library --in $home_ | Out-Null
$ml = Join-Path $home_ "my-lib"
foreach ($f in @("mod\manifest.txt", "mod\describe.txt", "src\lib.rs", "Cargo.toml")) {
    if (-not (Test-Path (Join-Path $ml $f))) { [void]$failed.Add("new --library: no $f") }
}
$mll = Join-Path $home_ "dev-lib.txt"
$dev = Start-Process -PassThru -NoNewWindow -FilePath $t -ArgumentList "dev `"$ml`" --factice --for 240" -RedirectStandardOutput $mll -RedirectStandardError "$mll.err"
if (-not (Wait-For $mll "its functions are served" 180)) { [void]$failed.Add("library: not served in the stand-in game"); Get-Content $mll, "$mll.err" | Select-Object -Last 20 | Write-Host }
Expect "libs" (& $t libs | Out-String) @("my-lib\s+0\.1\.0\s+yours", "lua-lib\s+0\.1\.0\s+runtime for \.lua", "3 function\(s\)")
Expect "libs my-lib" (& $t libs my-lib | Out-String) @("hello\(name\) -> string", 'tessera\.lib\("my-lib"\)')
& $t new try-lib --lua --uses my-lib --in $home_ | Out-Null
$tryl = Join-Path $home_ "dev-try.txt"
$try = Start-Process -PassThru -NoNewWindow -FilePath $t -ArgumentList "dev `"$(Join-Path $home_ 'try-lib')`" --for 60" -RedirectStandardOutput $tryl -RedirectStandardError "$tryl.err"
if (-not (Wait-For $mll "every: 2" 60)) { [void]$failed.Add("library: the Lua mod using it did not run"); Get-Content $tryl, "$tryl.err" | Select-Object -Last 10 | Write-Host }
Expect "library used from lua" (Get-Content $mll -Raw) @("\[try-lib\] hello\(name\) -> string : a greeting", "\[try-lib\] hello try-lib", "\[try-lib\] 2 \+ 3 = 5")
Stop-Process -Id $try.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Id $dev.Id -Force -ErrorAction SilentlyContinue
$dev.WaitForExit()
Expect "doc" (& $t doc | Out-String) @("premier-mod", "langages", "librairie")
Expect "doc lua" (& $t doc lua | Out-String) @("tessera\.lib\(")
Expect "help" (& $t new --help | Out-String) @("--library", "tessera doc premier-mod")

Start-Sleep 1
Remove-Item -Recurse -Force $home_ -ErrorAction SilentlyContinue
if ($failed.Count) { $failed | ForEach-Object { Write-Host "FAIL $_" }; Write-Host "e2e-dev FAILED"; exit 1 }
Write-Host "e2e-dev ok"
