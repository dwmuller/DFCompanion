<#
.SYNOPSIS
Adds, removes, or reports the project's DFCompanion script directory in DFHack's script search path.

.DESCRIPTION
Manages the DFCompanion development entry in
<df-root>/dfhack-config/script-paths.txt so DFHack can load the project's Lua
scripts directly. Other lines in the file are left unchanged. DFHack reads
script-paths.txt only at startup, so a restart is needed to apply changes.

With neither -Add nor -Remove, reports the DFCompanion project path currently
registered in script-paths.txt, or that none is registered.

.PARAMETER Add
Adds or replaces the single managed DFCompanion entry.

.PARAMETER Remove
Removes the managed DFCompanion entry.

.PARAMETER DfInstallDir
Dwarf Fortress installation root containing dfhack-config. Defaults to
DF_INSTALL_DIR in .dfcompanion.local.json, which tools/Update-WorkspaceSettings.ps1 creates.

.EXAMPLE
.\tools\Update-DFHackScriptPaths.ps1

.EXAMPLE
.\tools\Update-DFHackScriptPaths.ps1 -Add

.EXAMPLE
.\tools\Update-DFHackScriptPaths.ps1 -Remove
#>
param(
    [switch]$Add,
    [switch]$Remove,
    [string]$DfInstallDir
)

$ErrorActionPreference = 'Stop'
if ($Add -and $Remove) {
    throw 'Specify either -Add or -Remove, not both.'
}
Import-Module (Join-Path $PSScriptRoot 'WorktreeSettings.psm1') -Force -ErrorAction Stop
if (-not $DfInstallDir) { $DfInstallDir = Get-DfInstallDir }

$root = Split-Path -Parent $PSScriptRoot
$markers = @(
    '# DFCompanion development scripts (managed by tools/Update-DFHackScriptPaths.ps1)'
)
$entry = '+' + ((Join-Path $root 'lua\scripts_modinstalled') -replace '\\', '/')

if (-not (Test-Path -LiteralPath $DfInstallDir -PathType Container)) {
    throw "Dwarf Fortress installation directory not found at '$DfInstallDir'."
}
$dfDir = (Resolve-Path -LiteralPath $DfInstallDir).ProviderPath
$configDir = Join-Path $dfDir 'dfhack-config'
if (-not (Test-Path -LiteralPath $configDir -PathType Container)) {
    throw "DFHack configuration directory not found under '$DfInstallDir'."
}
$scriptPathsFile = Join-Path $configDir 'script-paths.txt'

$lines = if (Test-Path -LiteralPath $scriptPathsFile -PathType Leaf) {
    @([IO.File]::ReadAllLines($scriptPathsFile))
} else {
    @()
}

function Test-SameLines([string[]]$Left, [string[]]$Right) {
    if ($Left.Count -ne $Right.Count) { return $false }
    for ($i = 0; $i -lt $Left.Count; $i++) {
        if ($Left[$i] -cne $Right[$i]) { return $false }
    }
    return $true
}

function Write-ScriptPaths([string[]]$Updated) {
    $content = if ($Updated.Count -gt 0) { ($Updated -join [Environment]::NewLine) + [Environment]::NewLine } else { '' }
    [IO.File]::WriteAllText($scriptPathsFile, $content, [Text.UTF8Encoding]::new($false))
}

if (-not $Add -and -not $Remove) {
    if (-not (Test-Path -LiteralPath $scriptPathsFile -PathType Leaf)) {
        Write-Output "No DFCompanion project script path is registered: '$scriptPathsFile' does not exist."
        return
    }
    $found = [Collections.Generic.List[string]]::new()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $trimmed = $lines[$i].Trim()
        if ($markers -contains $trimmed) {
            if ($i + 1 -lt $lines.Count -and $lines[$i + 1].Trim() -match '^[+-]') {
                $path = $lines[$i + 1].Trim()
                if ($path -eq $entry) { $path = "$path (this project)" }
                if (-not $found.Contains($path)) { $found.Add($path) }
                $i++
            }
            continue
        }
        if ($trimmed -eq $entry) {
            $path = "$entry (this project)"
            if (-not $found.Contains($path)) { $found.Add($path) }
        }
    }
    if ($found.Count -eq 0) {
        Write-Output "No DFCompanion project script path is registered in '$scriptPathsFile'."
    } else {
        foreach ($path in $found) {
            Write-Output "DFCompanion project script path in '$scriptPathsFile': $path"
        }
    }
    return
}

if ($Remove) {
    if (-not (Test-Path -LiteralPath $scriptPathsFile -PathType Leaf)) {
        Write-Host "No script-paths.txt found at '$scriptPathsFile'; nothing to remove."
        return
    }
    $updated = [Collections.Generic.List[string]]::new()
    $removed = $false
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $trimmed = $lines[$i].Trim()
        if ($markers -contains $trimmed) {
            $removed = $true
            if ($i + 1 -lt $lines.Count -and $lines[$i + 1].Trim() -match '^[+-]') { $i++ }
            continue
        }
        if ($trimmed -eq $entry) {
            $removed = $true
            continue
        }
        $updated.Add($lines[$i])
    }
    if (-not $removed) {
        Write-Host "DFCompanion script directory is not registered in '$scriptPathsFile'."
        return
    }
    Write-ScriptPaths ($updated.ToArray())
    Write-Host "Removed DFCompanion script directory from '$scriptPathsFile'."
} else {
    # Drop any previously managed block or stray copy of the entry before appending one.
    $updated = [Collections.Generic.List[string]]::new()
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $trimmed = $lines[$i].Trim()
        if ($markers -contains $trimmed) {
            if ($i + 1 -lt $lines.Count -and $lines[$i + 1].Trim() -match '^[+-]') { $i++ }
            continue
        }
        if ($trimmed -eq $entry) { continue }
        $updated.Add($lines[$i])
    }
    $updated.Add($markers[0])
    $updated.Add($entry)

    if (Test-SameLines ($updated.ToArray()) $lines) {
        Write-Host "DFCompanion script directory is already registered in '$scriptPathsFile'."
        return
    }
    Write-ScriptPaths ($updated.ToArray())
    Write-Host "Registered '$entry' in '$scriptPathsFile'."
}

if (Get-Process -Name 'Dwarf Fortress' -ErrorAction SilentlyContinue) {
    Write-Warning 'Dwarf Fortress is running. DFHack reads script-paths.txt only at startup; restart Dwarf Fortress to apply the change.'
}
