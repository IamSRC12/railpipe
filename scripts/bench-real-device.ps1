<#
.SYNOPSIS
    Benchmarks RailPipe against raw adb push/pull and optional iperf3 physical ceilings.
#>
[CmdletBinding()]
param(
    [int]$SizeMb = 64,
    [string]$DeviceSerial = "",
    [string]$WifiHostIp = "",
    [string]$OutputJson = "",
    [switch]$SkipAdb,
    [switch]$SkipIperf
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $OutputJson) {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    $OutputJson = Join-Path $repoRoot "bench-real-device-$stamp.json"
}

$adbArgs = @()
if ($DeviceSerial) { $adbArgs += @("-s", $DeviceSerial) }

function Invoke-Adb {
    param([string[]]$Cmd)
    & adb @adbArgs @Cmd
}

$report = [ordered]@{
    timestamp_utc  = (Get-Date).ToUniversalTime().ToString("o")
    size_mb        = $SizeMb
    device_serial  = $DeviceSerial
    wifi_host_ip   = $WifiHostIp
    railpipe_bench = $null
    adb_push_mbs   = $null
    adb_pull_mbs   = $null
    iperf3_mbps    = $null
    notes          = @()
}

# 1. Local railpipe-bench JSON baseline
Write-Host "[1/3] Running railpipe-bench (release, JSON)..." -ForegroundColor Cyan
Push-Location $repoRoot
try {
    $benchRaw = & cargo run --release -p railpipe-bench -- all --large-mb $SizeMb --small-count 5000 --json
    if ($LASTEXITCODE -eq 0 -and $benchRaw) {
        $jsonStart = ($benchRaw | Select-String -Pattern "^\{" | Select-Object -First 1).LineNumber
        if ($jsonStart) {
            $jsonText = ($benchRaw[($jsonStart - 1)..($benchRaw.Length - 1)]) -join "`n"
            $report.railpipe_bench = $jsonText | ConvertFrom-Json
        }
    } else {
        $report.notes += "railpipe-bench exited with code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

# 2. Raw adb push / pull baseline over connected device
if (-not $SkipAdb -and (Get-Command adb -ErrorAction SilentlyContinue)) {
    $devices = @(& adb devices | Where-Object { $_ -match "\tdevice$" })
    if ($devices.Count -eq 0) {
        Write-Host "[2/3] No ADB device connected; skipping raw adb push/pull." -ForegroundColor Yellow
        $report.notes += "No ADB device connected"
    } else {
        Write-Host "[2/3] Measuring raw adb push/pull baseline ($SizeMb MiB)..." -ForegroundColor Cyan
        $tmpFile = Join-Path $env:TEMP "railpipe_adb_bench.bin"
        $pullFile = Join-Path $env:TEMP "railpipe_adb_pull.bin"
        $remotePath = "/data/local/tmp/railpipe_adb_bench.bin"
        try {
            $sizeBytes = $SizeMb * 1MB
            $fs = [System.IO.File]::OpenWrite($tmpFile)
            $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
            $buf = New-Object byte[] (1MB)
            for ($i = 0; $i -lt $SizeMb; $i++) {
                $rng.GetBytes($buf)
                $fs.Write($buf, 0, $buf.Length)
            }
            $fs.Close()
            $rng.Dispose()

            $swPush = [System.Diagnostics.Stopwatch]::StartNew()
            Invoke-Adb @("push", $tmpFile, $remotePath) | Out-Null
            $swPush.Stop()
            if ($LASTEXITCODE -eq 0 -and $swPush.Elapsed.TotalSeconds -gt 0) {
                $report.adb_push_mbs = [math]::Round($SizeMb / $swPush.Elapsed.TotalSeconds, 2)
                Write-Host "    adb push: $($report.adb_push_mbs) MB/s ($($swPush.ElapsedMilliseconds) ms)"
            }

            $swPull = [System.Diagnostics.Stopwatch]::StartNew()
            Invoke-Adb @("pull", $remotePath, $pullFile) | Out-Null
            $swPull.Stop()
            if ($LASTEXITCODE -eq 0 -and $swPull.Elapsed.TotalSeconds -gt 0) {
                $report.adb_pull_mbs = [math]::Round($SizeMb / $swPull.Elapsed.TotalSeconds, 2)
                Write-Host "    adb pull: $($report.adb_pull_mbs) MB/s ($($swPull.ElapsedMilliseconds) ms)"
            }
        } finally {
            Invoke-Adb @("shell", "rm", "-f", $remotePath) 2>$null | Out-Null
            Remove-Item $tmpFile, $pullFile -Force -ErrorAction SilentlyContinue
        }
    }
} else {
    $report.notes += "ADB benchmark skipped"
}

# 3. Optional iperf3 physical ceiling measurement
if (-not $SkipIperf -and $WifiHostIp -and (Get-Command iperf3 -ErrorAction SilentlyContinue)) {
    Write-Host "[3/3] Measuring iperf3 ceiling against $WifiHostIp..." -ForegroundColor Cyan
    $iperfRaw = & iperf3 -c $WifiHostIp -t 5 -J 2>$null
    if ($LASTEXITCODE -eq 0 -and $iperfRaw) {
        $iperfObj = ($iperfRaw -join "`n") | ConvertFrom-Json
        $bps = $iperfObj.end.sum_received.bits_per_second
        if ($bps) {
            $report.iperf3_mbps = [math]::Round($bps / 1000000.0, 2)
            Write-Host "    iperf3: $($report.iperf3_mbps) Mbps"
        }
    } else {
        $report.notes += "iperf3 run failed against $WifiHostIp"
    }
} else {
    $report.notes += "iperf3 ceiling skipped (pass -WifiHostIp with iperf3 server running on device)"
}

$report | ConvertTo-Json -Depth 10 | Set-Content -Path $OutputJson -Encoding UTF8
Write-Host ""
Write-Host "Saved benchmark report to: $OutputJson" -ForegroundColor Green
