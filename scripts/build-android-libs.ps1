<#
.SYNOPSIS
    Cross-compiles railpipe-ffi for Android ABIs via cargo-ndk into android/app/src/main/jniLibs/.
#>
[CmdletBinding()]
param(
    [string[]]$Targets = @("arm64-v8a", "armeabi-v7a"),
    [int]$Platform = 26,
    [switch]$DebugBuild
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$jniLibs = Join-Path $repoRoot "android\app\src\main\jniLibs"

# Auto-detect NDK if ANDROID_NDK_HOME is unset
if (-not $env:ANDROID_NDK_HOME) {
    $sdkRoot = if ($env:ANDROID_HOME) { $env:ANDROID_HOME }
               elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT }
               else { Join-Path $env:LOCALAPPDATA "Android\Sdk" }
    $ndkRoot = Join-Path $sdkRoot "ndk"
    if (Test-Path $ndkRoot) {
        $latest = Get-ChildItem $ndkRoot -Directory | Sort-Object Name -Descending | Select-Object -First 1
        if ($latest) {
            $env:ANDROID_NDK_HOME = $latest.FullName
            Write-Host "Using detected ANDROID_NDK_HOME: $($env:ANDROID_NDK_HOME)" -ForegroundColor Cyan
        }
    }
}

if (-not $env:ANDROID_NDK_HOME -or -not (Test-Path $env:ANDROID_NDK_HOME)) {
    throw "ANDROID_NDK_HOME is not set or does not exist. Install Android NDK via SDK Manager."
}

if (-not (Get-Command cargo-ndk -ErrorAction SilentlyContinue)) {
    throw "cargo-ndk not found. Install with: cargo install cargo-ndk"
}

New-Item -ItemType Directory -Force -Path $jniLibs | Out-Null

$argsList = @("ndk")
foreach ($t in $Targets) {
    $argsList += @("-t", $t)
}
$argsList += @("--platform", "$Platform", "-o", $jniLibs, "build", "-p", "railpipe-ffi")
if (-not $DebugBuild) {
    $argsList += "--release"
}

Push-Location $repoRoot
try {
    Write-Host "Running: cargo $($argsList -join ' ')" -ForegroundColor Cyan
    & cargo @argsList
    if ($LASTEXITCODE -ne 0) {
        throw "cargo ndk build failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "Built Android native libraries:" -ForegroundColor Green
Get-ChildItem -Recurse -Path $jniLibs -Filter "librailpipe_ffi.so" |
    Select-Object FullName, @{Name="SizeMB";Expression={[math]::Round($_.Length / 1MB, 2)}} |
    Format-Table -AutoSize
