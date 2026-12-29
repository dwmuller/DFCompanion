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
    foreach ($name in @('WorktreeSettings.psm1', 'Update-WorkspaceSettings.ps1', 'generate-luarc.ps1', 'Install-DFCompanion.ps1',
            'unInstall-DFCompanion.ps1', 'Update-DFHackScriptPaths.ps1')) {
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
    $luaRoot = Join-Path $workspace 'lua'
    foreach ($relative in @('info.txt', 'README.md', 'scripts_modinstalled\dfcompanion.lua',
            'scripts_modinstalled\internal\dfcompanion\example.lua')) {
        $file = Join-Path $luaRoot $relative
        [void](New-Item -ItemType Directory -Path (Split-Path -Parent $file) -Force)
        Set-Content -LiteralPath $file -Value $relative
    }
    Set-Content -LiteralPath (Join-Path $luaRoot 'scripts_modinstalled\dfcompanion.lua') -Value 'scripts_modinstalled\dfcompanion.lua'
    Set-Content -LiteralPath (Join-Path $luaRoot 'info.txt') -Value @('[ID:dfcompanion]', '[NAME:Fixture]')
    # Install-DFCompanion.ps1 resolves the cargo profile from Cargo.toml and
    # copies the built binaries from target\<profile>, so the fixture needs both
    # even though the mod content is what these tests exercise.
    Set-Content -LiteralPath (Join-Path $workspace 'Cargo.toml') -Value @('[package]', 'name = "dfcompanion"')
    $binSource = Join-Path $workspace 'target\debug'
    [void](New-Item -ItemType Directory -Path $binSource -Force)
    Set-Content -LiteralPath (Join-Path $binSource 'dfcompanion.exe') -Value 'fake-exe'
    Set-Content -LiteralPath (Join-Path $binSource 'WebView2Loader.dll') -Value 'fake-dll'
    $installScript = Join-Path $tools 'Install-DFCompanion.ps1'
    $uninstallScript = Join-Path $tools 'unInstall-DFCompanion.ps1'
    $defaultModDir = Join-Path $dfInstall 'mods\dfcompanion'

    & $installScript
    Assert (Test-Path -LiteralPath (Join-Path $defaultModDir 'info.txt') -PathType Leaf) 'Install must copy the mod metadata to <df-root>\mods\dfcompanion.'
    Assert ((Get-Content -LiteralPath (Join-Path $defaultModDir 'scripts_modinstalled\internal\dfcompanion\example.lua') -Raw).Trim() -eq
        'scripts_modinstalled\internal\dfcompanion\example.lua') 'Install must copy the script tree.'
    Assert (-not (Test-Path -LiteralPath (Join-Path $defaultModDir 'lua'))) 'Install must copy the lua tree contents, not the lua directory itself.'

    $failed = $false
    try { & $installScript } catch { $failed = $true }
    Assert $failed 'Install must fail when the target directory already exists.'
    Assert (((Get-Content -LiteralPath (Join-Path $defaultModDir 'info.txt'))[0] -eq '[ID:dfcompanion]')) 'Failed install must not change the existing directory.'

    & $uninstallScript
    Assert (-not (Test-Path -LiteralPath $defaultModDir)) 'Uninstall must remove the installed mod directory.'

    $failed = $false
    try { & $uninstallScript } catch { $failed = $true }
    Assert $failed 'Uninstall must fail when the target directory does not exist.'

    $customTarget = Join-Path $directory 'custom target\dfcompanion'
    & $installScript -TargetDir $customTarget
    Assert (Test-Path -LiteralPath (Join-Path $customTarget 'info.txt') -PathType Leaf) 'Install must copy to an explicit target directory.'
    $failed = $false
    try { & $installScript -TargetDir $customTarget } catch { $failed = $true }
    Assert $failed 'Install must fail when an explicit target directory already exists.'
    & $uninstallScript -TargetDir $customTarget
    Assert (-not (Test-Path -LiteralPath $customTarget)) 'Uninstall must remove an explicit target directory.'

    $notMod = Join-Path $directory 'not a mod'
    [void](New-Item -ItemType Directory -Path $notMod -Force)
    Set-Content -LiteralPath (Join-Path $notMod 'keep.txt') -Value 'keep'
    $failed = $false
    try { & $uninstallScript -TargetDir $notMod } catch { $failed = $true }
    Assert $failed 'Uninstall must refuse a directory without info.txt.'
    Assert (Test-Path -LiteralPath (Join-Path $notMod 'keep.txt') -PathType Leaf) 'Refused uninstall must leave the directory intact.'

    foreach ($wrongInfo in @('[ID:othermod]', '[ID:dfcompanion] ', 'x[ID:dfcompanion]', '[id:dfcompanion]', '', '[NAME:DF Companion]')) {
        $wrong = Join-Path $directory "wrong-$([guid]::NewGuid())"
        [void](New-Item -ItemType Directory -Path $wrong -Force)
        if ($wrongInfo -ne '') {
            Set-Content -LiteralPath (Join-Path $wrong 'info.txt') -Value $wrongInfo
        } else {
            Set-Content -LiteralPath (Join-Path $wrong 'info.txt') -Value @('', '[ID:dfcompanion]')
        }
        Set-Content -LiteralPath (Join-Path $wrong 'keep.txt') -Value 'keep'
        $failed = $false
        try { & $uninstallScript -TargetDir $wrong } catch { $failed = $true }
        Assert $failed "Uninstall must refuse when the first info.txt line is '$wrongInfo'."
        Assert (Test-Path -LiteralPath (Join-Path $wrong 'keep.txt') -PathType Leaf) "Refused uninstall must leave '$wrongInfo' intact."
    }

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
