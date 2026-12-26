<#
.SYNOPSIS
Configures the local Dwarf Fortress and DFHack installations and Lua language server.

.DESCRIPTION
Stores the installation directories in .dfcompanion.local.json, adds the
project's lua directory to DFHack's script-paths.txt, and generates .luarc.json.
DFHack reads script-paths.txt only at startup, so restart it to apply changes.

.EXAMPLE
.\tools\setup-workspace.ps1 -DfInstallDir 'E:\SteamLibrary\steamapps\common\Dwarf Fortress' -DfhackInstallDir 'E:\SteamLibrary\steamapps\common\DFHack'
#>
param(
    [Parameter(Mandatory)][string]$DfInstallDir,
    [Parameter(Mandatory)][string]$DfhackInstallDir
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path -LiteralPath (Join-Path $DfhackInstallDir 'hack\scripts') -PathType Container)) {
    throw "DFHack scripts directory not found under '$DfhackInstallDir'."
}
if (-not (Test-Path -LiteralPath $DfInstallDir -PathType Container)) {
    throw "Dwarf Fortress installation directory not found at '$DfInstallDir'."
}
$dfhackDir = (Resolve-Path -LiteralPath $DfhackInstallDir).ProviderPath
$dfDir = (Resolve-Path -LiteralPath $DfInstallDir).ProviderPath
$configDir = Join-Path $dfDir 'dfhack-config'
if (-not (Test-Path -LiteralPath $configDir -PathType Container)) {
    throw "DFHack configuration directory not found under '$DfInstallDir'."
}

$entryMarker = '# DFCompanion development scripts (managed by tools/setup-workspace.ps1)'
$entry = '+' + ((Join-Path $root 'lua') -replace '\\', '/')
$scriptPathsFile = Join-Path $configDir 'script-paths.txt'
$lines = if (Test-Path -LiteralPath $scriptPathsFile -PathType Leaf) {
    @([IO.File]::ReadAllLines($scriptPathsFile))
} else {
    @()
}
$updated = [Collections.Generic.List[string]]::new()
$placed = $false
for ($i = 0; $i -lt $lines.Count; $i++) {
    $line = $lines[$i]
    if ($line.Trim() -eq $entryMarker) {
        if (-not $placed) {
            $updated.Add($entryMarker)
            $updated.Add($entry)
            $placed = $true
        }
        if ($i + 1 -lt $lines.Count -and $lines[$i + 1].Trim() -match '^[+-]') {
            $i++
        }
        continue
    }
    if ($line.Trim() -eq $entry) { continue }
    $updated.Add($line)
}
if (-not $placed) {
    $updated.Add($entryMarker)
    $updated.Add($entry)
}
$content = ($updated -join [Environment]::NewLine) + [Environment]::NewLine
[IO.File]::WriteAllText($scriptPathsFile, $content, [Text.UTF8Encoding]::new($false))

$settingsFile = Join-Path $root '.dfcompanion.local.json'
[ordered]@{ DF_INSTALL_DIR = $dfDir; DFHACK_INSTALL_DIR = $dfhackDir } |
    ConvertTo-Json | Set-Content -LiteralPath $settingsFile -Encoding utf8
& (Join-Path $PSScriptRoot 'generate-luarc.ps1')
Write-Host "Workspace configured for Dwarf Fortress at '$dfDir' and DFHack at '$dfhackDir'."
