<#
.SYNOPSIS
Configures the local DFHack installation and Lua language server.

.EXAMPLE
.\tools\setup-workspace.ps1 -DfhackInstallDir 'E:\SteamLibrary\steamapps\common\DFHack'
#>
param([Parameter(Mandatory)][string]$DfhackInstallDir)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path -LiteralPath (Join-Path $DfhackInstallDir 'hack\scripts') -PathType Container)) {
    throw "DFHack scripts directory not found under '$DfhackInstallDir'."
}
$installDir = (Resolve-Path -LiteralPath $DfhackInstallDir).ProviderPath
$settingsFile = Join-Path $root '.dfcompanion.local.json'
@{ DFHACK_INSTALL_DIR = $installDir } |
    ConvertTo-Json | Set-Content -LiteralPath $settingsFile -Encoding utf8
& (Join-Path $PSScriptRoot 'generate-luarc.ps1')
Write-Host "Workspace configured for DFHack at '$installDir'."
