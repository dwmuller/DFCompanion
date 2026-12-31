<#
.SYNOPSIS
Reads the configured DF and DFHack installation paths and resolves dfhack-run.exe.
#>
function Get-ConfiguredInstallDir {
    param([Parameter(Mandatory)][string]$Property, [switch]$Optional)

    $installDir = [Environment]::GetEnvironmentVariable($Property)
    if ([string]::IsNullOrWhiteSpace($installDir)) {
        if ($Optional) { return }
        throw "$Property is not set. Run tools\Set-DFInstallPaths.ps1 to store the DF and DFHack installation paths."
    }
    if (-not [IO.Path]::IsPathFullyQualified($installDir)) {
        throw "$Property must be an absolute path. Run tools\Set-DFInstallPaths.ps1."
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
        throw "DFHack executable not found at '$exePath'. Check DFHACK_INSTALL_DIR."
    }
    return $exePath
}

Export-ModuleMember -Function Get-DfInstallDir, Get-DfHackInstallDir, Resolve-DfHackExe
