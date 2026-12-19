<#
.SYNOPSIS
Reads local DFHack development settings and resolves dfhack-run.exe.
#>
function Get-DfHackInstallDir {
    param([switch]$Optional)

    $settingsFile = Join-Path (Split-Path -Parent $PSScriptRoot) '.dfcompanion.local.json'
    if (-not (Test-Path -LiteralPath $settingsFile -PathType Leaf)) {
        if ($Optional) { return }
        throw "DFHack settings not found at '$settingsFile'. Run tools\setup-workspace.ps1 first."
    }
    try {
        $settings = Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json -ErrorAction Stop
    } catch {
        throw "Could not read DFHack settings from '$settingsFile': $_"
    }
    $installDir = $settings.DFHACK_INSTALL_DIR
    if ($installDir -isnot [string] -or [string]::IsNullOrWhiteSpace($installDir) -or
        -not [IO.Path]::IsPathFullyQualified($installDir)) {
        throw "DFHACK_INSTALL_DIR in '$settingsFile' must be an absolute path. Run tools\setup-workspace.ps1."
    }
    return $installDir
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

Export-ModuleMember -Function Get-DfHackInstallDir, Resolve-DfHackExe
