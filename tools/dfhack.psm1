<#
.SYNOPSIS
Reads local development settings and resolves dfhack-run.exe.
#>
function Get-LocalSettings {
    param([switch]$Optional)

    $settingsFile = Join-Path (Split-Path -Parent $PSScriptRoot) '.dfcompanion.local.json'
    if (-not (Test-Path -LiteralPath $settingsFile -PathType Leaf)) {
        if ($Optional) { return }
        throw "Local settings not found at '$settingsFile'. Run tools\Update-WorkspaceSettings.ps1 to create it."
    }
    try {
        return Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json -ErrorAction Stop
    } catch {
        throw "Could not read local settings from '$settingsFile': $_"
    }
}

function Get-ConfiguredInstallDir {
    param([Parameter(Mandatory)][string]$Property, [switch]$Optional)

    $settings = Get-LocalSettings -Optional:$Optional
    if ($null -eq $settings) { return }
    $settingsFile = Join-Path (Split-Path -Parent $PSScriptRoot) '.dfcompanion.local.json'
    $installDir = $settings.$Property
    if ($installDir -isnot [string] -or [string]::IsNullOrWhiteSpace($installDir) -or
        -not [IO.Path]::IsPathFullyQualified($installDir)) {
        throw "$Property in '$settingsFile' must be an absolute path. Run tools\Update-WorkspaceSettings.ps1."
    }
    return $installDir
}

function Get-DfInstallDir {
    param([switch]$Optional)
    Get-ConfiguredInstallDir -Property DF_INSTALL_DIR -Optional:$Optional
}

function Get-DfHackInstallDir {
    param([switch]$Optional)
    Get-ConfiguredInstallDir -Property DFHACK_INSTALL_DIR -Optional:$Optional
}

function Resolve-DfHackExe {
    $installDir = Get-DfHackInstallDir -Optional
    if (-not $installDir) { return 'dfhack-run.exe' }
    $exePath = Join-Path $installDir 'hack\dfhack-run.exe'
    if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
        throw "DFHack executable not found at '$exePath'. Check DFHACK_INSTALL_DIR in .dfcompanion.local.json."
    }
    return $exePath
}

Export-ModuleMember -Function Get-DfInstallDir, Get-DfHackInstallDir, Resolve-DfHackExe
