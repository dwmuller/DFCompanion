$ErrorActionPreference = 'Stop'
$sourceRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Import-Module (Join-Path $sourceRoot 'tools\Release.psm1') -Force
$directory = Join-Path $env:TEMP "dfcompanion-release-$([guid]::NewGuid())"

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Get-Failure([scriptblock]$Action) {
    try { & $Action | Out-Null; return '' }
    catch { return "$_" }
}

function Set-Mod([int]$Numeric, [string]$Displayed, [string]$Script) {
    Set-Content -LiteralPath (Join-Path $directory 'lua/info.txt') -Value "[ID:x]`n[NUMERIC_VERSION:$Numeric]`n[DISPLAYED_VERSION:$Displayed]`n" -NoNewline
    Set-Content -LiteralPath (Join-Path $directory 'lua/x.lua') -Value "$Script`n" -NoNewline
}

try {
    [void](New-Item -ItemType Directory -Path (Join-Path $directory 'lua') -Force)

    $cargo = Join-Path $directory 'Cargo.toml'
    Set-Content -LiteralPath $cargo -Value "[workspace.package]`nversion = `"9.9.9`"`n[package]`nname = `"x`"`nversion = `"1.2.3`"`n[dependencies]`nversion = `"4.5.6`""
    Assert ((Get-CargoVersion $cargo) -eq '1.2.3') 'The version must come from the package section.'

    Set-Mod 1 '0.1.0' 'return 1'
    Assert ((Get-Failure { Assert-ModVersionUpdated -Root $directory }) -eq '') 'The first release has nothing to compare with.'
    Invoke-Checked git @('-C', $directory, 'init', '--quiet')
    Invoke-Checked git @('-C', $directory, 'add', 'lua')
    Invoke-Checked git @('-C', $directory, '-c', 'user.name=Test', '-c', 'user.email=test@example.com', '-c', 'commit.gpgsign=false', 'commit', '--quiet', '-m', 'Release')
    Invoke-Checked git @('-C', $directory, '-c', 'tag.gpgsign=false', 'tag', 'v0.1.0')

    $check = { Assert-ModVersionUpdated -Root $directory -PreviousTag 'v0.1.0' }
    Assert ((Get-Failure $check) -eq '') 'Unchanged mod files need no new version.'
    Set-Mod 1 '0.1.0' 'return 2'
    Assert ((Get-Failure $check) -match 'lua/x\.lua.*NUMERIC_VERSION') 'Changed mod files need new versions.'
    Set-Mod 2 '0.1.0' 'return 2'
    Assert ((Get-Failure $check) -match 'DISPLAYED_VERSION') 'DISPLAYED_VERSION must change too.'
    Set-Mod 1 '0.2.0' 'return 2'
    Assert ((Get-Failure $check) -match 'NUMERIC_VERSION') 'NUMERIC_VERSION must increase too.'
    Set-Mod 2 '0.2.0' 'return 2'
    Assert ((Get-Failure $check) -eq '') 'New versions must be accepted.'

    Assert ((Get-ImportedDll (Join-Path $env:SystemRoot 'System32\user32.dll')) -contains 'gdi32.dll') 'Imported DLLs must be listed.'
    $pwsh = (Get-Process -Id $PID).Path
    Assert ((Get-Failure { Assert-WindowsImportsOnly $pwsh }) -match 'players might not have: .*api-ms-win-crt') 'Unexpected DLLs must be rejected.'
}
finally {
    if (Test-Path -LiteralPath $directory) { Remove-Item -LiteralPath $directory -Recurse -Force }
}
Write-Host 'Release checks passed.'
