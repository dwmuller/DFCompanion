$ErrorActionPreference = 'Stop'
$sourceRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$directory = Join-Path $env:TEMP "dfcompanion-workspace-$([guid]::NewGuid())"
$workspace = Join-Path $directory 'workspace'
$tools = Join-Path $workspace 'tools'
$install = Join-Path $directory 'DFHack [fixture]'
$dfInstall = Join-Path $directory 'Dwarf Fortress [fixture]'
$configDir = Join-Path $dfInstall 'dfhack-config'
$scriptPaths = Join-Path $configDir 'script-paths.txt'
$baselineScriptPaths = @(
    '# Add additional script search paths here',
    '# Paths preceded by "+" will be searched first',
    '-E:\Other\scripts'
)
$expectedEntry = '+' + ((Join-Path $workspace 'lua\scripts_modinstalled') -replace '\\', '/')
$savedDf = $env:DF_INSTALL_DIR
$savedDfHack = $env:DFHACK_INSTALL_DIR

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

try {
    [void](New-Item -ItemType Directory -Path $tools -Force)
    foreach ($name in @('WorktreeSettings.psm1', 'Set-DFInstallPaths.ps1', 'Update-DFHackScriptPaths.ps1')) {
        Copy-Item -LiteralPath (Join-Path $sourceRoot "tools\$name") -Destination $tools
    }
    Remove-Item Env:DF_INSTALL_DIR -ErrorAction SilentlyContinue
    Remove-Item Env:DFHACK_INSTALL_DIR -ErrorAction SilentlyContinue
    Import-Module (Join-Path $tools 'WorktreeSettings.psm1') -Force
    Assert ((Resolve-DfHackExe) -eq 'dfhack-run.exe') 'Missing DFHACK_INSTALL_DIR should use PATH.'

    $update = Join-Path $tools 'Update-DFHackScriptPaths.ps1'
    $setPaths = Join-Path $tools 'Set-DFInstallPaths.ps1'
    $statusError = ''
    try { & $update }
    catch { $statusError = "$_" }
    Assert ($statusError -match 'Set-DFInstallPaths\.ps1') 'Missing DF_INSTALL_DIR must report the settings tool to run.'

    [void](New-Item -ItemType Directory -Path $configDir -Force)
    Set-Content -LiteralPath $scriptPaths -Value $baselineScriptPaths
    $status = @(& $update -DfInstallDir $dfInstall) -join "`n"
    Assert ($status -match 'No DFCompanion') 'Status must report that no project script path is registered.'

    $failed = $false
    try { & $setPaths -DfInstallDir $dfInstall -DfhackInstallDir $install -Scope Process }
    catch { $failed = $true }
    Assert $failed 'Set-DFInstallPaths must reject an installation without hack\scripts.'
    Assert ([string]::IsNullOrEmpty($env:DF_INSTALL_DIR)) 'Invalid settings must not set DF_INSTALL_DIR.'
    Assert ([string]::IsNullOrEmpty($env:DFHACK_INSTALL_DIR)) 'Invalid settings must not set DFHACK_INSTALL_DIR.'
    Assert ((@(Get-Content -LiteralPath $scriptPaths) -join "`n") -eq ($baselineScriptPaths -join "`n")) 'Invalid settings update must not modify script-paths.txt.'

    [void](New-Item -ItemType Directory -Path (Join-Path $install 'hack\scripts') -Force)
    $badDf = Join-Path $directory 'Not a DF installation'
    [void](New-Item -ItemType Directory -Path $badDf -Force)
    $failed = $false
    try { & $setPaths -DfInstallDir $badDf -DfhackInstallDir $install -Scope Process }
    catch { $failed = $true }
    Assert $failed 'Set-DFInstallPaths must reject a DF installation without dfhack-config.'
    Assert ([string]::IsNullOrEmpty($env:DF_INSTALL_DIR)) 'Invalid DF directory must not set DF_INSTALL_DIR.'
    Assert ([string]::IsNullOrEmpty($env:DFHACK_INSTALL_DIR)) 'Invalid DF directory must not set DFHACK_INSTALL_DIR.'
    Assert ((@(Get-Content -LiteralPath $scriptPaths) -join "`n") -eq ($baselineScriptPaths -join "`n")) 'Invalid DF directory must not modify script-paths.txt.'

    & $setPaths -DfInstallDir $dfInstall -DfhackInstallDir $install -Scope Process
    $dfPath = (Resolve-Path -LiteralPath $dfInstall).ProviderPath
    $dfHackPath = (Resolve-Path -LiteralPath $install).ProviderPath
    Assert ($env:DF_INSTALL_DIR -eq $dfPath) 'Set-DFInstallPaths must store the DF installation directory.'
    Assert ($env:DFHACK_INSTALL_DIR -eq $dfHackPath) 'Set-DFInstallPaths must store the DFHack installation directory.'
    Assert ((@(Get-Content -LiteralPath $scriptPaths) -join "`n") -eq ($baselineScriptPaths -join "`n")) 'Set-DFInstallPaths must not modify script-paths.txt.'

    & $update -Add -DfInstallDir $dfInstall
    $status = @(& $update -DfInstallDir $dfInstall) -join "`n"
    Assert ($status -match [regex]::Escape($expectedEntry)) 'Status must report the registered project script path.'

    $bothError = ''
    try { & $update -Add -Remove -DfInstallDir $dfInstall }
    catch { $bothError = "$_" }
    Assert ($bothError -match 'either -Add or -Remove') 'Supplying both -Add and -Remove must be rejected.'

    & $update -Remove -DfInstallDir $dfInstall
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (-not ($lines -contains $expectedEntry)) 'Removing must delete the project script directory entry.'
    Assert (@($lines | Where-Object { $_ -match 'DFCompanion development scripts' }).Count -eq 0) 'Removing must delete the managed marker.'
    Assert (($baselineScriptPaths | Where-Object { $lines -notcontains $_ }).Count -eq 0) 'Removing must preserve existing script-paths.txt entries.'
    Assert ($lines.Count -eq $baselineScriptPaths.Count) 'Removing must not leave extra lines.'
    $status = @(& $update -DfInstallDir $dfInstall) -join "`n"
    Assert ($status -match 'No DFCompanion') 'Status must report no project path after removal.'
    $before = @(Get-Content -LiteralPath $scriptPaths)
    & $update -Remove -DfInstallDir $dfInstall
    Assert ((@(Get-Content -LiteralPath $scriptPaths) -join "`n") -eq ($before -join "`n")) 'Removing an absent entry must leave the file unchanged.'
    & $update -Add -DfInstallDir $dfInstall
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (@($lines | Where-Object { $_.Trim() -eq $expectedEntry }).Count -eq 1) 'Adding must register the project script directory.'
    Assert (-not ($lines -contains '+C:/stale/lua')) 'Adding must not leave the stale entry behind.'

    & $update -Remove
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (-not ($lines -contains $expectedEntry)) 'Removing without an explicit directory must use DF_INSTALL_DIR.'
    Assert (($baselineScriptPaths | Where-Object { $lines -notcontains $_ }).Count -eq 0) 'Removing via DF_INSTALL_DIR must preserve existing entries.'
    & $update -Add
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (@($lines | Where-Object { $_.Trim() -eq $expectedEntry }).Count -eq 1) 'Adding without an explicit directory must use DF_INSTALL_DIR.'
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (@($lines | Where-Object { $_ -match 'DFCompanion development scripts' }).Count -eq 1) 'Adding must leave a single managed marker.'
    Assert ($lines -contains $expectedEntry) 'Adding must keep the managed project entry.'
    $status = @(& $update -DfInstallDir $dfInstall) -join "`n"
    Assert ($status -match [regex]::Escape($expectedEntry)) 'Status must report the managed project path.'

    $luarc = Get-Content -LiteralPath (Join-Path $sourceRoot '.luarc.json') -Raw | ConvertFrom-Json -AsHashtable
    Assert ($luarc['runtime.version'] -eq 'Lua 5.3') 'Lua settings must keep the runtime version.'
    Assert ($luarc['workspace.library'][0] -eq '${env:DFHACK_INSTALL_DIR}/hack/lua') 'Lua library path must use DFHACK_INSTALL_DIR.'
    Assert ($luarc['workspace.library'][1] -eq '${env:DFHACK_INSTALL_DIR}/hack/scripts') 'Lua scripts path must use DFHACK_INSTALL_DIR.'

    $exe = Join-Path $install 'hack\dfhack-run.exe'
    $failed = $false
    try { Resolve-DfHackExe } catch { $failed = $true }
    Assert $failed 'A missing configured executable must not silently fall back to PATH.'
    Set-Content -LiteralPath $exe -Value 'fixture'
    Assert ((Resolve-DfHackExe) -eq (Join-Path $dfHackPath 'hack\dfhack-run.exe')) 'DFHack executable must use the configured DFHack path.'

    $env:DFHACK_INSTALL_DIR = 'relative\path'
    $failed = $false
    try { Resolve-DfHackExe } catch { $failed = $true }
    Assert $failed 'A relative DFHACK_INSTALL_DIR must not silently fall back to PATH.'
    Write-Host 'Workspace setup tests passed.'
} finally {
    if ($null -ne $savedDf) { $env:DF_INSTALL_DIR = $savedDf }
    else { Remove-Item Env:DF_INSTALL_DIR -ErrorAction SilentlyContinue }
    if ($null -ne $savedDfHack) { $env:DFHACK_INSTALL_DIR = $savedDfHack }
    else { Remove-Item Env:DFHACK_INSTALL_DIR -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $directory) {
        Remove-Item -LiteralPath $directory -Recurse -Force
    }
}
