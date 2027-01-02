#Requires -Version 7.4
<#
.SYNOPSIS
Checks and builds a release, then uploads it as a draft GitHub release.

.DESCRIPTION
The version comes from Cargo.toml. Nobody else sees the draft, and GitHub does
not create the vX.Y.Z tag, until you publish it on GitHub.

.PARAMETER CheckOnly
Run the checks and the build on any branch, without requiring a clean, pushed
main branch and without creating a draft.
#>
[CmdletBinding()]
param([switch]$CheckOnly)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
Import-Module (Join-Path $PSScriptRoot 'Release.psm1') -Force

$root = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$toolchain = "+stable-$target"

function Write-Step([string]$Text) { Write-Host "== $Text" -ForegroundColor Cyan }

Push-Location $root
try {
    $version = Get-CargoVersion (Join-Path $root 'Cargo.toml')
    $tag = "v$version"

    Write-Step "Checking the repository for $tag"
    Invoke-Checked git @('fetch', '--quiet', '--tags', 'origin')
    if (-not $CheckOnly) {
        if (Invoke-Checked git @('status', '--porcelain')) { throw 'Commit or stash your changes first.' }
        $branch = Invoke-Checked git @('branch', '--show-current')
        if ($branch -ne 'main') { throw "Releases are made from main, not '$branch'." }
        $commit = Invoke-Checked git @('rev-parse', 'HEAD')
        if ($commit -ne (Invoke-Checked git @('rev-parse', 'origin/main'))) { throw 'main and origin/main differ. Push or pull first.' }
        if (Invoke-Checked git @('tag', '--list', $tag)) { throw "Tag $tag already exists. Increase the version in Cargo.toml." }
        $releases = Invoke-Checked gh @('release', 'list', '--limit', '1000', '--json', 'tagName') | ConvertFrom-Json
        if ($tag -in $releases.tagName) { throw "A release or draft for $tag already exists on GitHub. Delete the draft to replace it." }
    }
    $previousTag = Invoke-Checked git @('tag', '--list', 'v[0-9]*', '--merged', 'HEAD', '--sort=-version:refname') |
        Where-Object { $_ -ne $tag } | Select-Object -First 1

    Write-Step 'Checking mod versions, notices and licenses'
    Assert-ModVersionUpdated -Root $root -PreviousTag $previousTag
    Assert-NoticeCurrent -Root $root
    Invoke-Checked cargo @('deny', '--locked', 'check', 'licenses')

    Write-Step 'Running tests'
    Invoke-Checked cargo @($toolchain, 'test', '--workspace', '--locked')
    Invoke-Checked node (@('--test') + (Get-ChildItem 'tools/tests/*.tests.js').FullName)
    foreach ($test in Get-ChildItem 'tools/tests/*.tests.ps1') {
        Invoke-Checked pwsh @('-NoProfile', '-File', $test.FullName)
    }

    Write-Step 'Building'
    Invoke-Checked cargo @($toolchain, 'build', '--release', '--locked', '--target', $target)
    $metadata = Invoke-Checked cargo @('metadata', '--format-version', '1', '--no-deps', '--locked') | ConvertFrom-Json
    $exe = Join-Path $metadata.target_directory "$target/release/dfcompanion.exe"
    Assert-WindowsImportsOnly $exe
    $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "$exe`nSHA-256: $hash"

    if ($CheckOnly) {
        Write-Host 'All checks passed. No draft was created.'
        return
    }
    # The tests and build take minutes; make sure they describe the tagged commit.
    if ((Invoke-Checked git @('status', '--porcelain')) -or (Invoke-Checked git @('rev-parse', 'HEAD')) -ne $commit) {
        throw 'The working tree changed during the build. Start again.'
    }

    Write-Step "Creating the draft release $tag"
    $notes = @"
Download ``dfcompanion.exe`` and follow the [user guide](https://github.com/dwmuller/DFCompanion/blob/$tag/docs/user-guide.md).

Windows will probably warn about an unrecognized app, because DFCompanion is not signed. The user guide explains what to do.

SHA-256 of ``dfcompanion.exe``: ``$hash``
"@
    Invoke-Checked gh @('release', 'create', $tag, $exe, '--draft', '--target', $commit, '--title', "DFCompanion $version", '--notes', $notes)
    Write-Host 'Test the draft, describe the changes in its notes, then publish it on GitHub.'
}
finally { Pop-Location }
