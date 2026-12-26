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
$expectedEntry = '+' + ((Join-Path $workspace 'lua') -replace '\\', '/')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

try {
    [void](New-Item -ItemType Directory -Path $tools -Force)
    foreach ($name in @('dfhack.psm1', 'setup-workspace.ps1', 'generate-luarc.ps1', 'install-dfcompanion-lua.ps1')) {
        Copy-Item -LiteralPath (Join-Path $sourceRoot "tools\$name") -Destination $tools
    }
    Copy-Item -LiteralPath (Join-Path $sourceRoot '.luarc.json.in') -Destination $workspace
    Import-Module (Join-Path $tools 'dfhack.psm1') -Force
    Assert ((Resolve-DfHackExe) -eq 'dfhack-run.exe') 'Missing local settings should use PATH.'

    [void](New-Item -ItemType Directory -Path $configDir -Force)
    Set-Content -LiteralPath $scriptPaths -Value $baselineScriptPaths

    $failed = $false
    try { & (Join-Path $tools 'setup-workspace.ps1') -DfInstallDir $dfInstall -DfhackInstallDir $install }
    catch { $failed = $true }
    Assert $failed 'Setup must reject an installation without hack\scripts.'
    Assert (-not (Test-Path -LiteralPath (Join-Path $workspace '.dfcompanion.local.json'))) 'Invalid setup must not save settings.'
    Assert ((@(Get-Content -LiteralPath $scriptPaths) -join "`n") -eq ($baselineScriptPaths -join "`n")) 'Invalid setup must not modify script-paths.txt.'

    [void](New-Item -ItemType Directory -Path (Join-Path $install 'hack\scripts') -Force)
    $badDf = Join-Path $directory 'Not a DF installation'
    [void](New-Item -ItemType Directory -Path $badDf -Force)
    $failed = $false
    try { & (Join-Path $tools 'setup-workspace.ps1') -DfInstallDir $badDf -DfhackInstallDir $install }
    catch { $failed = $true }
    Assert $failed 'Setup must reject a DF installation without dfhack-config.'
    Assert (-not (Test-Path -LiteralPath (Join-Path $workspace '.dfcompanion.local.json'))) 'Setup with an invalid DF directory must not save settings.'

    & (Join-Path $tools 'setup-workspace.ps1') -DfInstallDir $dfInstall -DfhackInstallDir $install
    $settings = Get-Content -LiteralPath (Join-Path $workspace '.dfcompanion.local.json') -Raw | ConvertFrom-Json
    Assert ($settings.DF_INSTALL_DIR -eq $dfInstall) 'Setup must persist the DF installation directory.'
    Assert ($settings.DFHACK_INSTALL_DIR -eq $install) 'Setup must persist the DFHack installation directory.'
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (@($lines | Where-Object { $_.Trim() -eq $expectedEntry }).Count -eq 1) 'Setup must add the project lua directory to script-paths.txt.'
    Assert (($baselineScriptPaths | Where-Object { $lines -notcontains $_ }).Count -eq 0) 'Setup must preserve existing script-paths.txt entries.'

    & (Join-Path $tools 'setup-workspace.ps1') -DfInstallDir $dfInstall -DfhackInstallDir $install
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (@($lines | Where-Object { $_.Trim() -eq $expectedEntry }).Count -eq 1) 'Setup must not duplicate its script-paths.txt entry.'

    $raw = Get-Content -LiteralPath $scriptPaths -Raw
    Set-Content -LiteralPath $scriptPaths -Value ($raw.Replace($expectedEntry, '+C:/stale/lua')) -NoNewline
    & (Join-Path $tools 'setup-workspace.ps1') -DfInstallDir $dfInstall -DfhackInstallDir $install
    $lines = @(Get-Content -LiteralPath $scriptPaths)
    Assert (-not ($lines -contains '+C:/stale/lua')) 'Setup must replace its previous script-paths.txt entry.'
    Assert (@($lines | Where-Object { $_.Trim() -eq $expectedEntry }).Count -eq 1) 'Setup must restore its script-paths.txt entry.'
    Assert (($baselineScriptPaths | Where-Object { $lines -notcontains $_ }).Count -eq 0) 'Replacing the entry must preserve existing script-paths.txt entries.'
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
