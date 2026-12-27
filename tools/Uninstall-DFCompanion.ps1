<#
.SYNOPSIS
Removes an installed DFCompanion mod tree from a Dwarf Fortress installation.

.DESCRIPTION
Deletes the target directory after verifying that it contains info.txt whose
first line is exactly "[ID:dfcompanion]", so a directory that does not look like
an installed DFCompanion mod is not removed.

.PARAMETER TargetDir
Installed mod directory to remove. Defaults to <df-root>/mods/dfcompanion.

.EXAMPLE
.\tools\unInstall-DFCompanion.ps1

.EXAMPLE
.\tools\unInstall-DFCompanion.ps1 -TargetDir 'E:\temp\dfcompanion'
#>
param([Parameter(Position = 0)][string]$TargetDir)

$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'WorktreeSettings.psm1') -Force -ErrorAction Stop
if (-not $TargetDir) {
    $TargetDir = Join-Path (Get-DfInstallDir) 'mods\dfcompanion'
}
if (-not (Test-Path -LiteralPath $TargetDir -PathType Container)) {
    throw "Target directory not found at '$TargetDir'."
}
$target = (Resolve-Path -LiteralPath $TargetDir).ProviderPath
if ((Split-Path $target -Leaf) -ne 'dfcompanion') {
    throw "Target directory '$target' does not appear to be a DFCompanion mod directory."
}
$infoFile = Join-Path $target 'info.txt'
if (-not (Test-Path -LiteralPath $infoFile -PathType Leaf)) {
    throw "Refusing to remove '$target': info.txt not found, so it does not appear to be an installed DFCompanion mod directory."
}
$firstLine = [IO.File]::ReadAllLines($infoFile) | Select-Object -First 1
if ($firstLine -cne '[ID:dfcompanion]') {
    throw "Refusing to remove '$target': the first line of info.txt is not '[ID:dfcompanion]', so it does not appear to be an installed DFCompanion mod directory."
}

Remove-Item -LiteralPath $target -Recurse -Force -ErrorAction Stop
Write-Host "Removed DFCompanion mod from '$target'."
if (Get-Process -Name 'Dwarf Fortress' -ErrorAction SilentlyContinue) {
    Write-Warning 'Dwarf Fortress is running. DFHack loads mods at startup; restart Dwarf Fortress to apply the change.'
}
