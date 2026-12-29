<#
.SYNOPSIS
    Audits the local development environment for building and testing RailPipe.
#>
[CmdletBinding()]
param(
    [switch]$InstallIperf3
)

$ErrorActionPreference = "Continue"

function Add-Check {
    param(
        [string]$Tool,
        [string]$Status,
        [string]$VersionOrDetail,
        [string]$RequiredFor
    )
    [PSCustomObject]@{
        Tool        = $Tool
        Status      = $Status
        Detail      = $VersionOrDetail
        RequiredFor = $RequiredFor
    }
}

$results = @()

# Rust toolchain
$rustc = Get-Command rustc -ErrorAction SilentlyContinue
if ($rustc) {
    $v = (& rustc --version 2>$null) -join ""
    $results += Add-Check "rustc" "OK" $v "Core, Desktop, Android"
} else {
    $results += Add-Check "rustc" "MISSING" "Install via https://rustup.rs" "Core, Desktop, Android"
}

$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if ($cargo) {
    $v = (& cargo --version 2>$null) -join ""
    $results += Add-Check "cargo" "OK" $v "Core, Desktop, Android"
} else {
    $results += Add-Check "cargo" "MISSING" "Included with rustup" "Core, Desktop, Android"
}

# Android Rust targets
$rustup = Get-Command rustup -ErrorAction SilentlyContinue
if ($rustup) {
    $installed = (& rustup target list --installed 2>$null) -join " "
    foreach ($t in @("aarch64-linux-android", "armv7-linux-androideabi")) {
        if ($installed -match [regex]::Escape($t)) {
            $results += Add-Check "target:$t" "OK" "Installed" "Android FFI"
        } else {
            $results += Add-Check "target:$t" "MISSING" "rustup target add $t" "Android FFI"
        }
    }
} else {
    $results += Add-Check "rustup targets" "MISSING" "rustup not found" "Android FFI"
}

# cargo-ndk
$cargoNdk = Get-Command cargo-ndk -ErrorAction SilentlyContinue
if ($cargoNdk) {
    $v = (& cargo ndk --version 2>$null) -join ""
    if (-not $v) { $v = $cargoNdk.Source }
    $results += Add-Check "cargo-ndk" "OK" $v "Android FFI"
} else {
    $results += Add-Check "cargo-ndk" "MISSING" "cargo install cargo-ndk" "Android FFI"
}

# MSVC Build Tools
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    $vs = (& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property displayName 2>$null) -join ""
    if ($vs) {
        $results += Add-Check "MSVC Build Tools" "OK" $vs "Windows Desktop"
    } else {
        $results += Add-Check "MSVC Build Tools" "WARN" "VS found, VC x64 tools missing" "Windows Desktop"
    }
} else {
    $results += Add-Check "MSVC Build Tools" "MISSING" "Install VS 2022 C++ Build Tools" "Windows Desktop"
}

# WebView2 Runtime
$wv2Keys = @(
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
    "HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
)
$wv2Ver = $null
foreach ($k in $wv2Keys) {
    if (Test-Path $k) {
        $pv = (Get-ItemProperty $k -ErrorAction SilentlyContinue).pv
        if ($pv) { $wv2Ver = $pv; break }
    }
}
if ($wv2Ver) {
    $results += Add-Check "WebView2" "OK" $wv2Ver "Windows Desktop (Tauri)"
} else {
    $results += Add-Check "WebView2" "MISSING" "Install Edge WebView2 Runtime" "Windows Desktop (Tauri)"
}

# Node / npm / pnpm
foreach ($pkg in @("node", "npm", "pnpm")) {
    $cmd = Get-Command $pkg -ErrorAction SilentlyContinue
    if ($cmd) {
        $v = (& $pkg --version 2>$null) -join ""
        $req = if ($pkg -eq "pnpm") { "Optional" } else { "Windows Desktop" }
        $results += Add-Check $pkg "OK" $v $req
    } else {
        $st = if ($pkg -eq "pnpm") { "OPT" } else { "MISSING" }
        $req = if ($pkg -eq "pnpm") { "Optional" } else { "Windows Desktop" }
        $results += Add-Check $pkg $st "Not found in PATH" $req
    }
}

# JDK 17+
$java = Get-Command java -ErrorAction SilentlyContinue
if ($java) {
    $jOut = (& java -version 2>&1) -join " "
    if ($jOut -match 'version "(\d+)') {
        $major = [int]$Matches[1]
        $st = if ($major -ge 17) { "OK" } else { "WARN" }
        $results += Add-Check "JDK" $st "Java $major ($($java.Source))" "Android APK"
    } else {
        $results += Add-Check "JDK" "OK" $java.Source "Android APK"
    }
} else {
    $results += Add-Check "JDK" "MISSING" "Install Eclipse Temurin JDK 17+" "Android APK"
}

# Android SDK & NDK
$sdkRoot = if ($env:ANDROID_HOME) { $env:ANDROID_HOME }
           elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT }
           else { Join-Path $env:LOCALAPPDATA "Android\Sdk" }
if (Test-Path $sdkRoot) {
    $platforms = @(Get-ChildItem (Join-Path $sdkRoot "platforms") -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name)
    $platStr = if ($platforms.Count -gt 0) { $platforms -join ", " } else { "none" }
    $results += Add-Check "Android SDK" "OK" "$sdkRoot ($platStr)" "Android APK"

    $ndkDir = Join-Path $sdkRoot "ndk"
    $ndkVersions = @(Get-ChildItem $ndkDir -Directory -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name)
    if ($ndkVersions.Count -gt 0) {
        $results += Add-Check "Android NDK" "OK" ($ndkVersions -join ", ") "Android FFI"
    } elseif ($env:ANDROID_NDK_HOME -and (Test-Path $env:ANDROID_NDK_HOME)) {
        $results += Add-Check "Android NDK" "OK" $env:ANDROID_NDK_HOME "Android FFI"
    } else {
        $results += Add-Check "Android NDK" "MISSING" "Install NDK via SDK Manager" "Android FFI"
    }
} else {
    $results += Add-Check "Android SDK" "MISSING" "Set ANDROID_HOME or install SDK" "Android APK"
    $results += Add-Check "Android NDK" "MISSING" "Requires Android SDK" "Android FFI"
}

# adb
$adb = Get-Command adb -ErrorAction SilentlyContinue
if ($adb) {
    $v = ((& adb version 2>$null) | Select-Object -First 1) -join ""
    $results += Add-Check "adb" "OK" $v "USB Transport / Testing"
} else {
    $results += Add-Check "adb" "MISSING" "Add platform-tools to PATH" "USB Transport / Testing"
}

# git
$git = Get-Command git -ErrorAction SilentlyContinue
if ($git) {
    $v = (& git --version 2>$null) -join ""
    $results += Add-Check "git" "OK" $v "Source Control"
} else {
    $results += Add-Check "git" "MISSING" "Install Git for Windows" "Source Control"
}

# iperf3 (optional / auto-install with -InstallIperf3)
$iperf = Get-Command iperf3 -ErrorAction SilentlyContinue
if (-not $iperf -and $InstallIperf3) {
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        Write-Host "Installing iperf3 via WinGet (ar51an.iPerf3)..." -ForegroundColor Cyan
        & winget install -e --id ar51an.iPerf3 --accept-package-agreements --accept-source-agreements
        $env:Path = [System.Environment]::GetEnvironmentVariable("Path","Machine") + ";" + [System.Environment]::GetEnvironmentVariable("Path","User")
        $iperf = Get-Command iperf3 -ErrorAction SilentlyContinue
    } else {
        Write-Host "winget not found. Install iperf3 manually from https://github.com/ar51an/iPerf3-win-builds" -ForegroundColor Yellow
    }
}
if ($iperf) {
    $v = ((& iperf3 --version 2>$null) | Select-Object -First 1) -join ""
    $results += Add-Check "iperf3" "OK" $v "Ceiling Bench"
} else {
    $results += Add-Check "iperf3" "OPT" "Run: winget install -e --id ar51an.iPerf3" "Ceiling Bench"
}

Write-Host ""
Write-Host "=== RailPipe Environment Preflight ===" -ForegroundColor Cyan
$results | Format-Table -AutoSize

$missing = @($results | Where-Object { $_.Status -eq "MISSING" })
if ($missing.Count -gt 0) {
    Write-Host "Missing required tools: $($missing.Count)" -ForegroundColor Yellow
    exit 1
}
Write-Host "All required checks passed." -ForegroundColor Green
exit 0
