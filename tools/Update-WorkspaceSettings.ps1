<#
.SYNOPSIS
Configures the local Dwarf Fortress and DFHack installations and Lua language server.

.DESCRIPTION
Stores the installation directories in .dfcompanion.local.json and generates
.luarc.json. Use Update-DFHackScriptPaths.ps1 to manage the project's script
search path in DFHack's script-paths.txt.

.EXAMPLE
.\tools\Update-WorkspaceSettings.ps1 -DfInstallDir 'E:\SteamLibrary\steamapps\common\Dwarf Fortress' -DfhackInstallDir 'E:\SteamLibrary\steamapps\common\DFHack'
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

$settingsFile = Join-Path $root '.dfcompanion.local.json'
[ordered]@{ DF_INSTALL_DIR = $dfDir; DFHACK_INSTALL_DIR = $dfhackDir } |
    ConvertTo-Json | Set-Content -LiteralPath $settingsFile -Encoding utf8
& (Join-Path $PSScriptRoot 'generate-luarc.ps1')
Write-Host "Workspace configured for Dwarf Fortress at '$dfDir' and DFHack at '$dfhackDir'."
