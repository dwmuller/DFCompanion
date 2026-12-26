<#
.SYNOPSIS
Generates the Lua language-server configuration from local DFHack settings.
#>
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'WorktreeSettings.psm1') -ErrorAction Stop
$installDir = (Get-DfHackInstallDir) -replace '\\', '/'
$root = Split-Path -Parent $PSScriptRoot
$template = Get-Content -LiteralPath (Join-Path $root '.luarc.json.in') -Raw |
    ConvertFrom-Json -AsHashtable
$template['workspace.library'] = @($template['workspace.library'] | ForEach-Object {
    $_.Replace('@DFHACK_INSTALL_DIR@', $installDir)
})
$template | ConvertTo-Json -Depth 20 |
    Set-Content -LiteralPath (Join-Path $root '.luarc.json') -Encoding utf8
