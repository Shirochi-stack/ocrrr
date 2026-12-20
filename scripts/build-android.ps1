<#
.SYNOPSIS
  Build the ocrrr Android APK locally (Windows).
.EXAMPLE
  scripts\build-android.ps1                 # arm64-v8a release APK
  scripts\build-android.ps1 -Abi both -Debug
.NOTES
  Needs: rustup, cargo-ndk (cargo install cargo-ndk --locked), JDK 17, Android SDK with the NDK.
  JAVA_HOME / ANDROID_HOME / ANDROID_NDK_HOME are auto-detected when unset.
  The release APK is signed with the debug keystore unless OCRRR_KEYSTORE is set - not a store signature.
#>
param(
    [ValidateSet('arm64-v8a', 'x86_64', 'both')][string]$Abi = 'arm64-v8a',
    [switch]$Debug,
    [string]$NdkVersion = $(if ($env:OCRRR_NDK_VERSION) { $env:OCRRR_NDK_VERSION } else { '28.2.13676358' })
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $env:ANDROID_HOME) {
    $env:ANDROID_HOME = if ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT } else { Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
}
if (-not $env:ANDROID_NDK_HOME) { $env:ANDROID_NDK_HOME = Join-Path $env:ANDROID_HOME "ndk\$NdkVersion" }
if (-not (Test-Path $env:ANDROID_NDK_HOME)) {
    throw "NDK not found at $env:ANDROID_NDK_HOME. Install: sdkmanager --install `"ndk;$NdkVersion`""
}
if (-not $env:JAVA_HOME) {
    foreach ($c in @("$env:LOCALAPPDATA\Android\jdk17", 'C:\Program Files\Android\Android Studio\jbr')) {
        if (Test-Path "$c\bin\java.exe") { $env:JAVA_HOME = $c; break }
    }
}
if (-not $env:JAVA_HOME -and -not (Get-Command java -ErrorAction SilentlyContinue)) { throw 'JDK 17 not found; set JAVA_HOME' }

$abis = if ($Abi -eq 'both') { @('arm64-v8a', 'x86_64') } else { @($Abi) }
$env:OCRRR_ABIS = $abis -join ','
$ndkArgs = @()
foreach ($a in $abis) {
    $triple = if ($a -eq 'arm64-v8a') { 'aarch64-linux-android' } else { 'x86_64-linux-android' }
    rustup target add $triple
    $ndkArgs += @('-t', $a)
}

$jni = 'packaging\android\app\src\main\jniLibs'
if (Test-Path $jni) { Remove-Item -Recurse -Force $jni }
New-Item -ItemType Directory -Force $jni | Out-Null
$cargoProfile = if ($Debug) { @() } else { @('--release') }
$cargoArgs = @('ndk') + $ndkArgs + @('-o', $jni, 'build') + $cargoProfile + @('-p', 'ocrrr-gui', '--lib')
Write-Host "cargo $($cargoArgs -join ' ')"
& cargo @cargoArgs
if ($LASTEXITCODE) { throw 'cargo ndk failed' }

Push-Location packaging\android
try {
    $task = if ($Debug) { 'assembleDebug' } else { 'assembleRelease' }
    .\gradlew.bat --no-daemon $task
    if ($LASTEXITCODE) { throw 'gradle failed' }
    Get-ChildItem app\build\outputs\apk -Recurse -Filter *.apk | ForEach-Object { $_.FullName }
} finally { Pop-Location }
