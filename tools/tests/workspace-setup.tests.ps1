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

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

try {
    [void](New-Item -ItemType Directory -Path $tools -Force)
    foreach ($name in @('WorktreeSettings.psm1', 'Update-WorkspaceSettings.ps1', 'generate-luarc.ps1', 'install-dfcompanion-lua.ps1',
            'Update-DFHackScriptPaths.ps1')) {
        Copy-Item -LiteralPath (Join-Path $sourceRoot "tools\$name") -Destination $tools
    }
    Copy-Item -LiteralPath (Join-Path $sourceRoot '.luarc.json.in') -Destination $workspace
    Import-Module (Join-Path $tools 'WorktreeSettings.psm1') -Force
    Assert ((Resolve-DfHackExe) -eq 'dfhack-run.exe') 'Missing local settings should use PATH.'

    $update = Join-Path $tools 'Update-DFHackScriptPaths.ps1'
    $statusError = ''
    try { & $update }
    catch { $statusError = "$_" }
    Assert ($statusError -match 'Update-WorkspaceSettings\.ps1') 'Missing local settings must report the settings tool to run.'

    [void](New-Item -ItemType Directory -Path $configDir -Force)
    Set-Content -LiteralPath $scriptPaths -Value $baselineScriptPaths
    $status = @(& $update -DfInstallDir $dfInstall) -join "`n"
    Assert ($status -match 'No DFCompanion') 'Status must report that no project script path is registered.'

    $failed = $false
    try { & (Join-Path $tools 'Update-WorkspaceSettings.ps1') -DfInstallDir $dfInstall -DfhackInstallDir $install }
    catch { $failed = $true }
    Assert $failed 'Settings update must reject an installation without hack\scripts.'
    Assert (-not (Test-Path -LiteralPath (Join-Path $workspace '.dfcompanion.local.json'))) 'Invalid settings update must not save settings.'
    Assert ((@(Get-Content -LiteralPath $scriptPaths) -join "`n") -eq ($baselineScriptPaths -join "`n")) 'Invalid settings update must not modify script-paths.txt.'

    [void](New-Item -ItemType Directory -Path (Join-Path $install 'hack\scripts') -Force)
    $badDf = Join-Path $directory 'Not a DF installation'
    [void](New-Item -ItemType Directory -Path $badDf -Force)
    $failed = $false
    try { & (Join-Path $tools 'Update-WorkspaceSettings.ps1') -DfInstallDir $badDf -DfhackInstallDir $install }
    catch { $failed = $true }
    Assert $failed 'Settings update must reject a DF installation without dfhack-config.'
    Assert (-not (Test-Path -LiteralPath (Join-Path $workspace '.dfcompanion.local.json'))) 'Settings update with an invalid DF directory must not save settings.'

    & (Join-Path $tools 'Update-WorkspaceSettings.ps1') -DfInstallDir $dfInstall -DfhackInstallDir $install
    $settings = Get-Content -LiteralPath (Join-Path $workspace '.dfcompanion.local.json') -Raw | ConvertFrom-Json
    Assert ($settings.DF_INSTALL_DIR -eq $dfInstall) 'Settings update must persist the DF installation directory.'
    Assert ($settings.DFHACK_INSTALL_DIR -eq $install) 'Settings update must persist the DFHack installation directory.'
    Assert ((@(Get-Content -LiteralPath $scriptPaths) -join "`n") -eq ($baselineScriptPaths -join "`n")) 'Settings update must not modify script-paths.txt.'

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
    Assert (-not ($lines -contains $expectedEntry)) 'Removing without an explicit directory must use local settings.'
    Assert (($baselineScriptPaths | Where-Object { $lines -notcontains $_ }).Count -eq 0) 'Removing via local settings must preserve existing entries.'
    & $update -Add
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (@($lines | Where-Object { $_.Trim() -eq $expectedEntry }).Count -eq 1) 'Adding without an explicit directory must use local settings.'
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (@($lines | Where-Object { $_ -match 'DFCompanion development scripts' }).Count -eq 1) 'Adding must leave a single managed marker.'
    Assert ($lines -contains $expectedEntry) 'Adding must keep the managed project entry.'
    $status = @(& $update -DfInstallDir $dfInstall) -join "`n"
    Assert ($status -match [regex]::Escape($expectedEntry)) 'Status must report the managed project path.'
    $luarc = Get-Content -LiteralPath (Join-Path $workspace '.luarc.json') -Raw | ConvertFrom-Json -AsHashtable
    $expectedRoot = $install -replace '\\', '/'
    Assert ($luarc['runtime.version'] -eq 'Lua 5.3') 'Generated Lua settings must retain the template.'
    Assert ($luarc['workspace.library'][0] -eq "$expectedRoot/hack/lua") 'Lua library path must use the configured directory.'
    Assert ($luarc['workspace.library'][1] -eq "$expectedRoot/hack/scripts") 'Lua scripts path must use the configured directory.'

    $exe = Join-Path $install 'hack\dfhack-run.exe'
    $failed = $false
    try { Resolve-DfHackExe } catch { $failed = $true }
    Assert $failed 'A missing configured executable must not silently fall back to PATH.'
    Set-Content -LiteralPath $exe -Value 'fixture'
    Assert ((Resolve-DfHackExe) -eq $exe) 'DFHack executable must use local settings.'
    foreach ($relative in @('plugin\dfcompanion.lua', 'dfcompanion\internal\example.lua', 'rpc\dfcompanion.lua')) {
        $file = Join-Path (Join-Path $workspace 'lua') $relative
        [void](New-Item -ItemType Directory -Path (Split-Path -Parent $file) -Force)
        Set-Content -LiteralPath $file -Value $relative
    }
    $obsolete = Join-Path $install 'hack\lua\rpc\dfcompanion'
    [void](New-Item -ItemType Directory -Path $obsolete -Force)
    Set-Content -LiteralPath (Join-Path $obsolete 'old.lua') -Value 'legacy'
    & (Join-Path $tools 'install-dfcompanion-lua.ps1') -NoReload
    $plugin = Join-Path $install 'hack\scripts\dfcompanion.lua'
    $module = Join-Path $install 'hack\lua\dfcompanion\internal\example.lua'
    $rpc = Join-Path $install 'hack\lua\rpc\dfcompanion.lua'
    Assert ((Test-Path -LiteralPath $plugin) -and (Test-Path -LiteralPath $module) -and
        (Test-Path -LiteralPath $rpc)) 'Lua files must be installed to their proper destinations.'
    Assert (-not (Test-Path -LiteralPath (Join-Path $install 'hack\lua\plugin\dfcompanion.lua'))) 'Plugin scripts must not be copied as modules.'
    Assert (-not (Test-Path -LiteralPath $obsolete)) 'The obsolete RPC namespace must be removed.'
    (Get-Item -LiteralPath $module).LastWriteTimeUtc = [datetime]'2000-01-01'
    & (Join-Path $tools 'install-dfcompanion-lua.ps1') -NoReload
    Assert ((Get-Item -LiteralPath $module).LastWriteTimeUtc.Year -eq 2000) 'Unchanged Lua files must not be rewritten.'
    Set-Content -LiteralPath (Join-Path $workspace 'lua\dfcompanion\internal\example.lua') -Value 'updated'
    & (Join-Path $tools 'install-dfcompanion-lua.ps1') -NoReload
    Assert ((Get-Content -LiteralPath $module -Raw).Trim() -eq 'updated') 'Changed Lua files must be updated.'

    Set-Content -LiteralPath (Join-Path $workspace '.dfcompanion.local.json') -Value '{invalid'
    $failed = $false
    try { Resolve-DfHackExe } catch { $failed = $true }
    Assert $failed 'Invalid local settings must not silently fall back to PATH.'
    Write-Host 'Workspace setup and Lua installation tests passed.'
} finally {
    if (Test-Path -LiteralPath $directory) {
        Remove-Item -LiteralPath $directory -Recurse -Force
    }
}
