<#
.SYNOPSIS
    Generates a clean consolidated source snapshot at railpipe/code.txt.
#>
[CmdletBinding()]
param(
    [string]$OutputPath = ""
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $OutputPath) {
    $OutputPath = Join-Path $repoRoot "code.txt"
}

$excludedDirs = @("target", "node_modules", ".git", ".gradle", "build", "dist", ".idea", "jniLibs")
$excludedExts = @(".so", ".dll", ".exe", ".pdb", ".rlib", ".rmeta", ".jar", ".apk", ".aab", ".png", ".ico", ".jpg", ".jpeg", ".webp", ".zip", ".lock", ".bin")
$allowedExts  = @(".rs", ".toml", ".kt", ".kts", ".xml", ".ts", ".tsx", ".js", ".mjs", ".css", ".html", ".json", ".yml", ".yaml", ".ps1", ".bat", ".md", ".pro", ".properties")

function Test-ExcludedPath {
    param([string]$FullPath)
    $rel = $FullPath.Substring($repoRoot.Length).TrimStart('\', '/')
    $segments = $rel -split '[\\/]'
    foreach ($seg in $segments) {
        if ($excludedDirs -contains $seg) { return $true }
    }
    return $false
}

$allFiles = Get-ChildItem -Path $repoRoot -Recurse -File |
    Where-Object {
        -not (Test-ExcludedPath $_.FullName) -and
        $_.FullName -ne $OutputPath -and
        ($excludedExts -notcontains $_.Extension.ToLowerInvariant()) -and
        ($allowedExts -contains $_.Extension.ToLowerInvariant() -or $_.Name -in @("LICENSE-MIT", "LICENSE-APACHE", "gradlew", "gradlew.bat"))
    } |
    Sort-Object FullName

$sb = [System.Text.StringBuilder]::new()
[void]$sb.AppendLine("================================================================")
[void]$sb.AppendLine("RailPipe Consolidated Code Snapshot")
[void]$sb.AppendLine("Generated: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')")
[void]$sb.AppendLine("File count: $($allFiles.Count)")
[void]$sb.AppendLine("================================================================")
[void]$sb.AppendLine("")
[void]$sb.AppendLine("## Directory Tree")
[void]$sb.AppendLine("")

foreach ($f in $allFiles) {
    $rel = $f.FullName.Substring($repoRoot.Length).TrimStart('\', '/') -replace '\\', '/'
    [void]$sb.AppendLine("  $rel")
}

[void]$sb.AppendLine("")

foreach ($f in $allFiles) {
    $rel = $f.FullName.Substring($repoRoot.Length).TrimStart('\', '/') -replace '\\', '/'
    [void]$sb.AppendLine("================================================================")
    [void]$sb.AppendLine("FILE: $rel")
    [void]$sb.AppendLine("================================================================")
    try {
        $content = Get-Content -Path $f.FullName -Raw -Encoding UTF8
        [void]$sb.AppendLine($content)
    } catch {
        [void]$sb.AppendLine("[ERROR READING FILE: $($_.Exception.Message)]")
    }
    [void]$sb.AppendLine("")
}

$sb.ToString() | Set-Content -Path $OutputPath -Encoding UTF8
$sizeKb = [math]::Round((Get-Item $OutputPath).Length / 1KB, 1)
Write-Host "Wrote $($allFiles.Count) files to $OutputPath ($sizeKb KB)" -ForegroundColor Green
