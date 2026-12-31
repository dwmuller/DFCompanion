<#
.SYNOPSIS
Stores the local Dwarf Fortress and DFHack installation paths.

.DESCRIPTION
Validates the installations and saves their roots as the DF_INSTALL_DIR and
DFHACK_INSTALL_DIR environment variables so every worktree and development tool
can find them. The variables live in the user environment by default; pass
-Scope Process to set them only for the current PowerShell session.
Restart VS Code, terminals and MCP servers after changing user variables.
Use Update-DFHackScriptPaths.ps1 to manage the project's script search path in
DFHack's script-paths.txt.

.PARAMETER Scope
Environment scope to store the variables in: User (default) or Process.

.EXAMPLE
.\tools\Set-DFInstallPaths.ps1 -DfInstallDir 'E:\SteamLibrary\steamapps\common\Dwarf Fortress' -DfhackInstallDir 'E:\SteamLibrary\steamapps\common\DFHack'
#>
param(
    [Parameter(Mandatory)][string]$DfInstallDir,
    [Parameter(Mandatory)][string]$DfhackInstallDir,
    [ValidateSet('Process', 'User')][string]$Scope = 'User'
)

$ErrorActionPreference = 'Stop'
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

[Environment]::SetEnvironmentVariable('DF_INSTALL_DIR', $dfDir, $Scope)
[Environment]::SetEnvironmentVariable('DFHACK_INSTALL_DIR', $dfhackDir, $Scope)
# Keep the current session in sync even when storing at user scope.
$env:DF_INSTALL_DIR = $dfDir
$env:DFHACK_INSTALL_DIR = $dfhackDir

Write-Host "Stored DF_INSTALL_DIR at '$dfDir' and DFHACK_INSTALL_DIR at '$dfhackDir' ($Scope scope)."
if ($Scope -eq 'User') {
    Write-Host 'Restart VS Code, terminals and MCP servers to pick up the updated variables.'
}
