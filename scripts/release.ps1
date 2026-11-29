<#
.SYNOPSIS
    Releases a new GoodAgent version: bumps Cargo.toml, runs the checks, commits, tags and
    pushes. The pushed tag starts the GitHub release workflow.

.EXAMPLE
    ./scripts/release.ps1 patch
    ./scripts/release.ps1 0.2.0
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$Version
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$CargoToml = Join-Path $Root 'Cargo.toml'

function Invoke-Native {
    param([string]$Command, [string[]]$Arguments)
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "'$Command $($Arguments -join ' ')' failed with exit code $LASTEXITCODE"
    }
}

# The remote's default branch, else a local 'main', else 'master'.
function Get-MainBranch {
    $remoteHead = git symbolic-ref --quiet --short refs/remotes/origin/HEAD
    if ($remoteHead) {
        return $remoteHead -replace '^origin/', ''
    }
    git show-ref --verify --quiet refs/heads/main
    if ($LASTEXITCODE -eq 0) {
        return 'main'
    }
    return 'master'
}

function Assert-ReadyToRelease {
    param([string]$MainBranch)
    if (git status --porcelain) {
        throw 'The working tree has uncommitted changes; commit or stash them first.'
    }
    if (-not (git remote)) {
        throw 'No git remote; add the GitHub repository as origin first.'
    }
    $branch = git rev-parse --abbrev-ref HEAD
    if ($branch -ne $MainBranch) {
        throw "Releases are made from '$MainBranch', not '$branch'."
    }
}

function Get-CurrentVersion {
    $match = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $match) {
        throw 'No version found in Cargo.toml.'
    }
    return $match.Matches[0].Groups[1].Value
}

# "patch", "minor" or "major" bumps the current version; anything else must be X.Y.Z.
function Get-NextVersion {
    param([string]$Current, [string]$Request)
    $parts = $Current.Split('.') | ForEach-Object { [int]$_ }
    switch ($Request) {
        'major' { return "$($parts[0] + 1).0.0" }
        'minor' { return "$($parts[0]).$($parts[1] + 1).0" }
        'patch' { return "$($parts[0]).$($parts[1]).$($parts[2] + 1)" }
    }
    if ($Request -notmatch '^\d+\.\d+\.\d+$') {
        throw "'$Request' is not patch, minor, major or a version like 1.2.3."
    }
    return $Request
}

function Assert-NewTag {
    param([string]$Tag)
    git rev-parse -q --verify "refs/tags/$Tag" | Out-Null
    if ($LASTEXITCODE -eq 0) {
        throw "Tag $Tag already exists."
    }
}

# Replaces only the package version (the first version line), keeping the file's encoding.
function Set-CargoVersion {
    param([string]$Next)
    $text = [IO.File]::ReadAllText($CargoToml)
    $pattern = [regex]'(?m)^version\s*=\s*"[^"]+"'
    $text = $pattern.Replace($text, "version = `"$Next`"", 1)
    [IO.File]::WriteAllText($CargoToml, $text, (New-Object Text.UTF8Encoding $false))
}

function Invoke-Checks {
    Invoke-Native cargo @('check', '--quiet')
    Invoke-Native cargo @('fmt', '--check')
    Invoke-Native cargo @('clippy', '--all-targets', '--quiet', '--', '-D', 'warnings')
    Invoke-Native cargo @('test', '--quiet')
}

function Confirm-Push {
    param([string]$Tag)
    $answer = Read-Host "Commit, tag and push $Tag to origin? [y/N]"
    return $answer -match '^(y|yes)$'
}

function Undo-VersionChange {
    Invoke-Native git @('checkout', '--', 'Cargo.toml', 'Cargo.lock')
}

function Publish-Release {
    param([string]$Tag, [string]$MainBranch)
    Invoke-Native git @('add', 'Cargo.toml', 'Cargo.lock')
    Invoke-Native git @('commit', '-m', "Release $Tag")
    Invoke-Native git @('tag', '-a', $Tag, '-m', "Release $Tag")
    Invoke-Native git @('push', 'origin', $MainBranch)
    Invoke-Native git @('push', 'origin', $Tag)
}

Push-Location $Root
try {
    $mainBranch = Get-MainBranch
    Assert-ReadyToRelease -MainBranch $mainBranch
    $current = Get-CurrentVersion
    $next = Get-NextVersion -Current $current -Request $Version
    $tag = "v$next"
    Assert-NewTag -Tag $tag
    Write-Host "Releasing $current -> $next"
    Set-CargoVersion -Next $next
    try {
        Invoke-Checks
    } catch {
        Undo-VersionChange
        throw
    }
    if (-not (Confirm-Push -Tag $tag)) {
        Undo-VersionChange
        Write-Host 'Cancelled; Cargo.toml and Cargo.lock are back as they were.'
        return
    }
    Publish-Release -Tag $tag -MainBranch $mainBranch
    Write-Host "Pushed $tag. The GitHub release workflow builds and publishes it."
} finally {
    Pop-Location
}
