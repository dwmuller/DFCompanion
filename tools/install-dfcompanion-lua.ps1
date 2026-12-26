<#
.SYNOPSIS
Installs the DFCompanion Lua files into DFHack without building the Rust binary.

.DESCRIPTION
Copies Lua files using DFHACK_INSTALL_DIR from .dfcompanion.local.json.
Reloads the modules in the running DFHack instance unless -NoReload is given.

.PARAMETER NoReload
Skip reloading the installed modules in DFHack.

.EXAMPLE
.\tools\install-dfcompanion-lua.ps1
#>
param([switch]$NoReload)

$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'WorktreeSettings.psm1') -ErrorAction Stop
$installDir = Get-DfHackInstallDir
$workspaceRoot = Split-Path -Parent $PSScriptRoot
$sourceRoot = Join-Path $workspaceRoot 'lua'
$scriptsDir = Join-Path $installDir 'hack\scripts'
$modulesDir = Join-Path $installDir 'hack\lua'
if (-not (Test-Path -LiteralPath $scriptsDir -PathType Container)) {
    throw "DFHack scripts directory not found at '$scriptsDir'. Check DFHACK_INSTALL_DIR."
}

function Install-LuaTree([string]$Source, [string]$Destination, [string]$Exclude) {
    Get-ChildItem -LiteralPath $Source -Recurse -File -Filter '*.lua' | ForEach-Object {
        $relative = [IO.Path]::GetRelativePath($Source, $_.FullName)
        if ($Exclude -and ($relative -eq $Exclude -or $relative.StartsWith("$Exclude\", [StringComparison]::OrdinalIgnoreCase))) {
            return
        }
        $target = Join-Path $Destination $relative
        $parent = Split-Path -Parent $target
        [void](New-Item -ItemType Directory -Path $parent -Force)
        if (-not (Test-Path -LiteralPath $target -PathType Leaf) -or
            (Get-FileHash -LiteralPath $_.FullName).Hash -ne (Get-FileHash -LiteralPath $target).Hash) {
            Copy-Item -LiteralPath $_.FullName -Destination $target -Force
        }
        Write-Host "Installed $relative to $Destination"
    }
}

Install-LuaTree (Join-Path $sourceRoot 'plugin') $scriptsDir ''
$obsolete = Join-Path $modulesDir 'rpc\dfcompanion'
if (Test-Path -LiteralPath $obsolete -PathType Container) {
    Remove-Item -LiteralPath $obsolete -Recurse -Force
}
Install-LuaTree $sourceRoot $modulesDir 'plugin'

if (-not $NoReload) {
    & (Join-Path $PSScriptRoot 'reload-dfcompanion.ps1')
}
