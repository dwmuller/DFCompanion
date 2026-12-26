<#
.SYNOPSIS
Installs the DFCompanion mod tree into a Dwarf Fortress installation.

.DESCRIPTION
Copies the contents of the project's lua directory (info.txt, README.md, and
scripts_modinstalled) to the target directory. Fails if the target directory
already exists; uninstall it first with uninstall-dfcompanion-lua.ps1.

.PARAMETER TargetDir
Directory to create for the installed mod. Defaults to
<df-root>/mods/dfcompanion.

.EXAMPLE
.\tools\install-dfcompanion-lua.ps1

.EXAMPLE
.\tools\install-dfcompanion-lua.ps1 -TargetDir 'E:\temp\dfcompanion'
#>
param([Parameter(Position = 0)][string]$TargetDir)

$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'WorktreeSettings.psm1') -Force -ErrorAction Stop
$root = Split-Path -Parent $PSScriptRoot
$sourceDir = Join-Path $root 'lua'
if (-not (Test-Path -LiteralPath $sourceDir -PathType Container)) {
    throw "Lua source directory not found at '$sourceDir'."
}
if (-not $TargetDir) {
    $TargetDir = Join-Path (Get-DfInstallDir) 'mods\dfcompanion'
}
$target = [IO.Path]::GetFullPath($TargetDir)
if (Test-Path -LiteralPath $target) {
    throw "Target directory already exists at '$target'. Remove it first with tools\uninstall-dfcompanion-lua.ps1."
}

$parent = Split-Path -Parent $target
[void](New-Item -ItemType Directory -Path $parent -Force)
Copy-Item -LiteralPath $sourceDir -Destination $target -Recurse -ErrorAction Stop

Write-Host "Installed DFCompanion mod to '$target'."
if (Get-Process -Name 'Dwarf Fortress' -ErrorAction SilentlyContinue) {
    Write-Warning 'Dwarf Fortress is running. DFHack loads mods at startup; restart Dwarf Fortress to apply the change.'
}
