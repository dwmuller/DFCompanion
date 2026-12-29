<#
.SYNOPSIS
Installs the DFCompanion mod tree and/or binaries.

.DESCRIPTION
Without -Stage: copies the project's lua directory (info.txt, README.md, and
scripts_modinstalled) to a new target directory, and copies the built
dfcompanion.exe and WebView2Loader.dll to
<target>/scripts_modinstalled/internal/bin/x64. Fails if the target directory
already exists; uninstall it first with Uninstall-DFCompanion.ps1.

With -Stage: copies only the built binaries to
<target>/scripts_modinstalled/internal/bin/x64. The target must already exist
and contain scripts_modinstalled/dfcompanion.lua. Existing binaries are
overwritten. Defaults the target to the project's lua/ directory so you can
stage binaries alongside the development Lua files. Fails if an instance is
still running from the target, because Windows cannot overwrite a running
executable.

.PARAMETER TargetDir
Directory for the installed mod. Without -Stage, defaults to
<df-root>/mods/dfcompanion and must not exist. With -Stage, defaults to
<project-root>/lua and must exist.

.PARAMETER CargoProfile
Cargo profile to source binaries from. Built-in values: dev (default), release.
Custom profile names defined in Cargo.toml are also accepted. The profile
controls which target subdirectory the binaries are taken from.

.PARAMETER Build
Run 'cargo build --profile <Profile>' before copying. Exits on build failure.

.PARAMETER Stage
Copy only the binaries. The target must already exist and contain
scripts_modinstalled/dfcompanion.lua. Binaries are overwritten. Fails if an
instance is running from the target.

.EXAMPLE
.\tools\Install-DFCompanion.ps1

.EXAMPLE
.\tools\Install-DFCompanion.ps1 -TargetDir 'E:\temp\dfcompanion'

.EXAMPLE
.\tools\Install-DFCompanion.ps1 -Build -Profile release

.EXAMPLE
.\tools\Install-DFCompanion.ps1 -Stage -Build
#>
param(
    [Parameter(Position = 0)][string]$TargetDir,
    [string]$CargoProfile = 'dev',
    [switch]$Build,
    [switch]$Stage
)

$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'WorktreeSettings.psm1') -Force -ErrorAction Stop
$root = Split-Path -Parent $PSScriptRoot

# --- Resolve and validate the cargo profile ---

# Built-in Cargo profiles and their output directory names.
$builtInProfiles = @{ dev = 'debug'; release = 'release' }

# Read custom [profile.*] names from Cargo.toml.
$cargoToml = Join-Path $root 'Cargo.toml'
if (-not (Test-Path -LiteralPath $cargoToml -PathType Leaf)) {
    throw "Cargo.toml not found at '$cargoToml'."
}
$customProfiles = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
foreach ($line in Get-Content -LiteralPath $cargoToml) {
    if ($line -match '^\[profile\.([^\]]+)\]') {
        [void]$customProfiles.Add($Matches[1])
    }
}

$profileOutputDir = $null
if ($builtInProfiles.ContainsKey($CargoProfile)) {
    $profileOutputDir = Join-Path $root 'target' $builtInProfiles[$CargoProfile]
} elseif ($customProfiles.Contains($CargoProfile)) {
    $profileOutputDir = Join-Path $root 'target' $CargoProfile
} else {
    $known = (@($builtInProfiles.Keys) + @($customProfiles)) -join ', '
    throw "Unknown Cargo profile '$CargoProfile'. Known profiles: $known."
}

# --- Optionally build ---

if ($Build) {
    Write-Host "Building profile '$CargoProfile'..."
    $cargoArgs = @('build', '--profile', $CargoProfile)
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE."
    }
}

# --- Validate binary sources ---

$exeSource = Join-Path $profileOutputDir 'dfcompanion.exe'
$dllSource = Join-Path $profileOutputDir 'WebView2Loader.dll'

if (-not (Test-Path -LiteralPath $exeSource -PathType Leaf)) {
    throw "dfcompanion.exe not found at '$exeSource'. Build the project first (or use -Build)."
}
if (-not (Test-Path -LiteralPath $dllSource -PathType Leaf)) {
    throw "WebView2Loader.dll not found at '$dllSource'. Build the project first (or use -Build)."
}

# --- Resolve and validate the target directory ---

if (-not $TargetDir) {
    if ($Stage) {
        $TargetDir = Join-Path $root 'lua'
    } else {
        $TargetDir = Join-Path (Get-DfInstallDir) 'mods\dfcompanion'
    }
}
$target = [IO.Path]::GetFullPath($TargetDir)

if ($Stage) {
    if (-not (Test-Path -LiteralPath $target -PathType Container)) {
        throw "Target directory '$target' does not exist. -Stage requires an existing target."
    }
    $luaGuard = Join-Path $target 'scripts_modinstalled\dfcompanion.lua'
    if (-not (Test-Path -LiteralPath $luaGuard -PathType Leaf)) {
        throw "Target directory '$target' does not contain scripts_modinstalled\dfcompanion.lua. Is this a DFCompanion mod directory?"
    }
} else {
    $luaSource = Join-Path $root 'lua'
    if (-not (Test-Path -LiteralPath $luaSource -PathType Container)) {
        throw "Lua source directory not found at '$luaSource'."
    }
    if (Test-Path -LiteralPath $target) {
        throw "Target directory already exists at '$target'. Remove it first with tools\Uninstall-DFCompanion.ps1."
    }
}

# --- Guard against overwriting a running instance ---

# Windows refuses to overwrite a running executable or a DLL it has loaded, so an
# instance left running from the target would fail the copy below with a bare
# sharing violation. Report the process instead, before writing anything.
$binDest = Join-Path $target 'scripts_modinstalled\internal\bin\x64'
$destExe = Join-Path $binDest 'dfcompanion.exe'
$running = @(Get-Process -Name 'dfcompanion' -ErrorAction SilentlyContinue | Where-Object {
        $path = $null
        try { $path = $_.Path } catch { }
        $path -and [string]::Equals([IO.Path]::GetFullPath($path), $destExe, [StringComparison]::OrdinalIgnoreCase)
    })
if ($running.Count -gt 0) {
    $pids = ($running | ForEach-Object { $_.Id }) -join ', '
    throw "dfcompanion.exe is running from '$destExe' (PID $pids). Stop that instance and rerun; Windows cannot overwrite a running executable."
}

# --- Copy ---

if (-not $Stage) {
    # Copy Lua first so that Copy-Item creates $target as a fresh directory.
    # Binaries are added into the already-created target afterwards.
    $parent = Split-Path -Parent $target
    [void](New-Item -ItemType Directory -Path $parent -Force)
    Copy-Item -LiteralPath $luaSource -Destination $target -Recurse -ErrorAction Stop
    Write-Host "Installed DFCompanion mod to '$target'."
    if (Get-Process -Name 'Dwarf Fortress' -ErrorAction SilentlyContinue) {
        Write-Warning 'Dwarf Fortress is running. DFHack loads mods at startup; restart Dwarf Fortress to apply the change.'
    }
}

[void](New-Item -ItemType Directory -Path $binDest -Force)
Copy-Item -LiteralPath $exeSource -Destination (Join-Path $binDest 'dfcompanion.exe') -Force -ErrorAction Stop
Copy-Item -LiteralPath $dllSource -Destination (Join-Path $binDest 'WebView2Loader.dll') -Force -ErrorAction Stop
Write-Host "Copied binaries (profile '$CargoProfile') to '$binDest'."
