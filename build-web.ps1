# Builds the website into dist\web. Needs, once:
#   rustup target add wasm32-unknown-unknown
#   cargo install wasm-bindgen-cli --version 0.2.130 --locked
#   a clang that can produce WebAssembly: the one in the Android NDK is found by itself,
#   any other can be named in $env:WASM_CLANG_DIR (the folder holding clang and llvm-ar)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$bin = $env:WASM_CLANG_DIR
if (-not $bin) {
    $bin = Get-ChildItem "$env:LOCALAPPDATA\Android\Sdk\ndk\*\toolchains\llvm\prebuilt\windows-x86_64\bin" -ErrorAction SilentlyContinue | Select-Object -Last 1 -ExpandProperty FullName
}
if (-not $bin) { throw 'No clang found. Install the Android NDK or set WASM_CLANG_DIR.' }
$bin = $bin -replace '\\', '/'
$env:CC_wasm32_unknown_unknown = "$bin/clang.exe"
$env:AR_wasm32_unknown_unknown = "$bin/llvm-ar.exe"
$env:CFLAGS_wasm32_unknown_unknown = "-isystem $($PSScriptRoot -replace '\\', '/')/platform/web/libc -O3 -w"

# Error messages name source files. Keep this computer's folders, and so the user's name, out of them.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$PSScriptRoot=hexamusic" -join [char]0x1f

# Apart, so that the engine is built without the user interface; and side by side.
$common = '--profile', 'web', '--target', 'wasm32-unknown-unknown'
$engine = Start-Process cargo -ArgumentList (@('build', '-p', 'hexamusic-engine', '--target-dir', 'target/engine') + $common) -NoNewWindow -PassThru
$null = $engine.Handle
cargo build -p hexamusic-web @common
$ok = $LASTEXITCODE -eq 0
$engine.WaitForExit()
if (-not $ok -or $engine.ExitCode -ne 0) { throw 'The build failed' }

$out = 'dist\web'
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item platform\web\static\* $out -Force
Copy-Item target\engine\wasm32-unknown-unknown\web\hexamusic_engine.wasm $out\engine.wasm -Force
wasm-bindgen --target web --no-typescript --out-name hexamusic --out-dir $out target\wasm32-unknown-unknown\web\hexamusic_web.wasm
if ($LASTEXITCODE -ne 0) { throw 'wasm-bindgen failed' }
Get-ChildItem $out | Format-Table Name, Length
Write-Host 'Done. Try it with: node platform\web\serve.mjs'
