<#
.SYNOPSIS
    Stages, commits, and pushes changes to the private GitHub repository.
#>
[CmdletBinding()]
param(
    [string]$Message = "chore: update RailPipe"
)
$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    git add -A
    $status = git status --porcelain
    if (-not $status) {
        Write-Host "Nothing to commit; repository is already up to date." -ForegroundColor Yellow
        return
    }
    git commit -m $Message
    if ($LASTEXITCODE -ne 0) { throw "git commit failed" }
    git push origin main
    if ($LASTEXITCODE -ne 0) { throw "git push failed" }
    Write-Host "Synced cleanly to GitHub (origin/main)." -ForegroundColor Green
} finally {
    Pop-Location
}
