# Builds dist\HexaMusic.apk. No Gradle needed. Needs, once:
#   Android SDK with a platform, build-tools and an NDK (Android Studio's SDK Manager)
#   a JDK in JAVA_HOME
#   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
#   cargo install cargo-ndk
# -Install puts it on the connected phone. -Device names one when there are several.
# -Abi builds fewer processor types, which is quicker while trying things.
param([string[]]$Abi = @('arm64-v8a', 'armeabi-v7a', 'x86_64', 'x86'), [switch]$Install, [string]$Device)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$Abi = $Abi | ForEach-Object { $_ -split ',' }
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }
function Get-Newest($path) { Get-ChildItem $path -Directory | Sort-Object { [version]($_.Name -replace '[^\d.]', '' -replace '^(\d+)$', '$1.0') } | Select-Object -Last 1 -ExpandProperty FullName }
$tools = Get-Newest "$sdk\build-tools"
$android = "$(Get-Newest "$sdk\platforms")\android.jar"
$env:ANDROID_NDK_HOME = Get-Newest "$sdk\ndk"
function Test-Step($what) { if ($LASTEXITCODE -ne 0) { throw "$what failed" } }

$work = 'target\apk'
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Force "$work\lib", "$work\classes", "$work\dex", dist | Out-Null

$targets = $Abi | ForEach-Object { '-t'; $_ }
cargo ndk @targets --platform 26 -o "$work\lib" build --release -p hexamusic-android
Test-Step 'The Rust build'

$java = Get-ChildItem platform\android\java -Recurse -Filter *.java | ForEach-Object FullName
& "$env:JAVA_HOME\bin\javac" -nowarn -Xlint:-options -source 11 -target 11 -classpath $android -d "$work\classes" $java
Test-Step 'javac'
$classes = Get-ChildItem "$work\classes" -Recurse -Filter *.class | ForEach-Object FullName
& "$tools\d8.bat" --release --min-api 26 --lib $android --output "$work\dex" $classes
Test-Step 'd8'
& "$tools\aapt2" compile --dir platform\android\res -o "$work\res.zip"
Test-Step 'aapt2 compile'
& "$tools\aapt2" link -o "$work\base.apk" -I $android --manifest platform\android\AndroidManifest.xml "$work\res.zip"
Test-Step 'aapt2 link'

# Libraries are stored uncompressed and aligned, so Android can use them straight from the package.
# (jar really stores them; the zip library in Windows PowerShell does not.)
New-Item -ItemType Directory -Force "$work\pack\lib" | Out-Null
foreach ($so in Get-ChildItem "$work\lib" -Recurse -Filter libhexamusic_android.so) {
    $to = New-Item -ItemType Directory -Force "$work\pack\lib\$($so.Directory.Name)"
    Copy-Item $so.FullName $to.FullName
}
& "$env:JAVA_HOME\bin\jar" -uf0M "$work\base.apk" -C "$work\dex" classes.dex -C "$work\pack" lib
Test-Step 'jar'
& "$tools\zipalign" -f -P 16 4 "$work\base.apk" "$work\aligned.apk"
Test-Step 'zipalign'

# Signed with this computer's debug key: fine for your own phones, not for Google Play.
$key = "$env:USERPROFILE\.android\debug.keystore"
if (-not (Test-Path $key)) {
    & "$env:JAVA_HOME\bin\keytool" -genkeypair -keystore $key -storepass android -keypass android -alias androiddebugkey -keyalg RSA -validity 10000 -dname 'CN=Android Debug'
    Test-Step 'keytool'
}
& "$tools\apksigner.bat" sign --ks $key --ks-pass pass:android --key-pass pass:android --ks-key-alias androiddebugkey --out dist\HexaMusic.apk "$work\aligned.apk"
Test-Step 'apksigner'
Get-Item dist\HexaMusic.apk | Format-Table Name, Length

if ($Install) {
    $to = if ($Device) { '-s', $Device } else { @() }
    & "$sdk\platform-tools\adb" @to install -r dist\HexaMusic.apk
    Test-Step 'Installing'
}
