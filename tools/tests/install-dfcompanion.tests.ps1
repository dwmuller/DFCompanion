$ErrorActionPreference = 'Stop'
$sourceRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$testBase = Join-Path $env:TEMP "dfcompanion-install-$([guid]::NewGuid())"

function Assert([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "FAIL: $Message" }
}

function Assert-Throws([scriptblock]$Block, [string]$Pattern, [string]$Message) {
    $caught = ''
    try { & $Block } catch { $caught = "$_" }
    Assert ($caught -match $Pattern) "$Message (error was: '$caught')"
}

# Build a minimal fixture workspace mirroring the real project layout.
function New-Fixture {
    param(
        [string]$Base,
        [switch]$WithLua,
        [switch]$WithBinaries,
        [string]$Profile = 'dev',
        [switch]$WithCustomProfile   # adds [profile.custom] to Cargo.toml
    )
    $ws = Join-Path $Base 'workspace'
    $tools = Join-Path $ws 'tools'
    [void](New-Item -ItemType Directory -Path $tools -Force)

    # Copy real scripts.
    foreach ($f in @('WorktreeSettings.psm1', 'Install-DFCompanion.ps1')) {
        Copy-Item -LiteralPath (Join-Path $sourceRoot "tools\$f") -Destination $tools
    }

    # Minimal Cargo.toml.
    $extraProfile = if ($WithCustomProfile) { "`n[profile.custom]`nopt-level = 0`n" } else { '' }
    Set-Content -LiteralPath (Join-Path $ws 'Cargo.toml') -Value @"
[workspace]
members = ["."]

[package]
name = "dfcompanion"
version = "0.1.0"
edition = "2021"
$extraProfile
"@

    # Fake local settings pointing to a DF fixture.
    $dfRoot = Join-Path $Base 'df'
    [void](New-Item -ItemType Directory -Path (Join-Path $dfRoot 'mods') -Force)
    $settings = [pscustomobject]@{
        DF_INSTALL_DIR     = $dfRoot
        DFHACK_INSTALL_DIR = $dfRoot
    } | ConvertTo-Json
    Set-Content -LiteralPath (Join-Path $ws '.dfcompanion.local.json') -Value $settings

    # Optional lua source tree.
    if ($WithLua) {
        $lua = Join-Path $ws 'lua'
        [void](New-Item -ItemType Directory -Path (Join-Path $lua 'scripts_modinstalled') -Force)
        Set-Content -LiteralPath (Join-Path $lua 'info.txt')    -Value 'name:dfcompanion'
        Set-Content -LiteralPath (Join-Path $lua 'README.md')   -Value '# DFCompanion'
        Set-Content -LiteralPath (Join-Path $lua 'scripts_modinstalled\dfcompanion.lua') -Value '-- stub'
    }

    # Optional fake binaries.
    if ($WithBinaries) {
        $outDir = switch ($Profile) {
            'dev'     { Join-Path $ws 'target\debug' }
            'release' { Join-Path $ws 'target\release' }
            default   { Join-Path $ws "target\$Profile" }
        }
        [void](New-Item -ItemType Directory -Path $outDir -Force)
        Set-Content -LiteralPath (Join-Path $outDir 'dfcompanion.exe')    -Value 'fake-exe'
        Set-Content -LiteralPath (Join-Path $outDir 'WebView2Loader.dll') -Value 'fake-dll'
    }

    return $ws
}

function Invoke-Install {
    param([string]$WorkspaceRoot, [hashtable]$Params = @{})
    $script = Join-Path $WorkspaceRoot 'tools\Install-DFCompanion.ps1'
    Push-Location $WorkspaceRoot
    try { & $script @Params }
    finally { Pop-Location }
}

$failures = 0
$tests = 0

function Run-Test([string]$Name, [scriptblock]$Body) {
    $script:tests++
    try {
        & $Body
        Write-Host "  PASS  $Name"
    } catch {
        $script:failures++
        Write-Host "  FAIL  $Name`n        $_"
    }
}

try {
    [void](New-Item -ItemType Directory -Path $testBase -Force)
    Write-Host "`nRunning Install-DFCompanion tests...`n"

    # -------------------------------------------------------------------------
    Run-Test 'should reject unknown profile' {
        $ws = New-Fixture -Base (Join-Path $testBase 't1') -WithLua -WithBinaries
        Assert-Throws { Invoke-Install $ws @{ CargoProfile = 'bogus' } } `
            'Unknown Cargo profile' 'Unknown profile must be reported.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should accept built-in dev and release profiles' {
        foreach ($p in @('dev', 'release')) {
            $ws = New-Fixture -Base (Join-Path $testBase "t2-$p") -WithLua -WithBinaries -Profile $p
            $dest = Join-Path $ws 'target-install'
            Invoke-Install $ws @{ TargetDir = $dest; CargoProfile = $p }
            Assert (Test-Path (Join-Path $dest 'scripts_modinstalled\internal\bin\x64\dfcompanion.exe')) "exe must be copied for profile $p."
        }
    }

    # -------------------------------------------------------------------------
    Run-Test 'should accept custom profile defined in Cargo.toml' {
        $ws = New-Fixture -Base (Join-Path $testBase 't3') -WithLua -WithBinaries -Profile 'custom' -WithCustomProfile
        $dest = Join-Path $ws 'target-install'
        Invoke-Install $ws @{ TargetDir = $dest; CargoProfile = 'custom' }
        Assert (Test-Path (Join-Path $dest 'scripts_modinstalled\internal\bin\x64\dfcompanion.exe')) 'exe must be copied for custom profile.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should reject custom profile not in Cargo.toml' {
        $ws = New-Fixture -Base (Join-Path $testBase 't4') -WithLua -WithBinaries
        Assert-Throws { Invoke-Install $ws @{ CargoProfile = 'playtest'; TargetDir = (Join-Path $ws 'dest') } } `
            'Unknown Cargo profile' 'Profile not in Cargo.toml must be rejected.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should report error when exe is missing' {
        $ws = New-Fixture -Base (Join-Path $testBase 't5') -WithLua
        Assert-Throws { Invoke-Install $ws @{ TargetDir = (Join-Path $ws 'dest') } } `
            'dfcompanion\.exe not found' 'Missing exe must be reported.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should report error when DLL is missing' {
        $ws = New-Fixture -Base (Join-Path $testBase 't6') -WithLua -WithBinaries
        Remove-Item -LiteralPath (Join-Path $ws 'target\debug\WebView2Loader.dll')
        Assert-Throws { Invoke-Install $ws @{ TargetDir = (Join-Path $ws 'dest') } } `
            'WebView2Loader\.dll not found' 'Missing DLL must be reported.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should copy lua and binaries on normal install' {
        $ws = New-Fixture -Base (Join-Path $testBase 't7') -WithLua -WithBinaries
        $dest = Join-Path $ws 'dest'
        Invoke-Install $ws @{ TargetDir = $dest }
        Assert (Test-Path (Join-Path $dest 'info.txt')) 'info.txt must be copied.'
        Assert (Test-Path (Join-Path $dest 'scripts_modinstalled\dfcompanion.lua')) 'Lua stub must be copied.'
        Assert (Test-Path (Join-Path $dest 'scripts_modinstalled\internal\bin\x64\dfcompanion.exe')) 'exe must be copied.'
        Assert (Test-Path (Join-Path $dest 'scripts_modinstalled\internal\bin\x64\WebView2Loader.dll')) 'DLL must be copied.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should reject install when target already exists' {
        $ws = New-Fixture -Base (Join-Path $testBase 't8') -WithLua -WithBinaries
        $dest = Join-Path $ws 'dest'
        [void](New-Item -ItemType Directory -Path $dest -Force)
        Assert-Throws { Invoke-Install $ws @{ TargetDir = $dest } } `
            'already exists' 'Pre-existing target must be rejected on normal install.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should report missing lua source on normal install' {
        $ws = New-Fixture -Base (Join-Path $testBase 't9') -WithBinaries
        Assert-Throws { Invoke-Install $ws @{ TargetDir = (Join-Path $ws 'dest') } } `
            'Lua source directory not found' 'Missing lua source must be reported.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should copy only binaries in stage mode' {
        $ws = New-Fixture -Base (Join-Path $testBase 't10') -WithLua -WithBinaries
        $lua = Join-Path $ws 'lua'
        Invoke-Install $ws @{ Stage = $true; TargetDir = $lua }
        Assert (Test-Path (Join-Path $lua 'scripts_modinstalled\internal\bin\x64\dfcompanion.exe')) 'exe must be staged.'
        Assert (Test-Path (Join-Path $lua 'scripts_modinstalled\internal\bin\x64\WebView2Loader.dll')) 'DLL must be staged.'
        Assert (-not (Test-Path (Join-Path $lua 'lua'))) 'Lua subtree must not be copied in stage mode.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should overwrite existing binaries in stage mode' {
        $ws = New-Fixture -Base (Join-Path $testBase 't11') -WithLua -WithBinaries
        $lua = Join-Path $ws 'lua'
        Invoke-Install $ws @{ Stage = $true; TargetDir = $lua }
        Set-Content -LiteralPath (Join-Path $ws 'target\debug\dfcompanion.exe') -Value 'updated-exe'
        Invoke-Install $ws @{ Stage = $true; TargetDir = $lua }
        $content = Get-Content -LiteralPath (Join-Path $lua 'scripts_modinstalled\internal\bin\x64\dfcompanion.exe') -Raw
        Assert ($content.Trim() -eq 'updated-exe') 'Second stage must overwrite the existing binary.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should use lua/ as default target dir in stage mode' {
        $ws = New-Fixture -Base (Join-Path $testBase 't12') -WithLua -WithBinaries
        Invoke-Install $ws @{ Stage = $true }
        Assert (Test-Path (Join-Path $ws 'lua\scripts_modinstalled\internal\bin\x64\dfcompanion.exe')) 'Default stage target must be <root>/lua.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should reject stage when target does not exist' {
        $ws = New-Fixture -Base (Join-Path $testBase 't13') -WithBinaries
        $missing = Join-Path $ws 'nonexistent'
        Assert-Throws { Invoke-Install $ws @{ Stage = $true; TargetDir = $missing } } `
            'does not exist' 'Missing target must be rejected in stage mode.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should reject stage when dfcompanion.lua is absent' {
        $ws = New-Fixture -Base (Join-Path $testBase 't14') -WithBinaries
        $badTarget = Join-Path $ws 'not-a-mod'
        [void](New-Item -ItemType Directory -Path $badTarget -Force)
        Assert-Throws { Invoke-Install $ws @{ Stage = $true; TargetDir = $badTarget } } `
            'dfcompanion\.lua' 'Target without dfcompanion.lua must be rejected in stage mode.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should use dev profile output dir by default' {
        $ws = New-Fixture -Base (Join-Path $testBase 't15') -WithLua -WithBinaries -Profile 'dev'
        $dest = Join-Path $ws 'dest'
        Invoke-Install $ws @{ TargetDir = $dest }
        $content = Get-Content -LiteralPath (Join-Path $dest 'scripts_modinstalled\internal\bin\x64\dfcompanion.exe') -Raw
        Assert ($content.Trim() -eq 'fake-exe') 'Default profile must source binaries from target/debug.'
    }

    # -------------------------------------------------------------------------
    Run-Test 'should reject stage while an instance runs from the target' {
        $ws = New-Fixture -Base (Join-Path $testBase 't16') -WithLua -WithBinaries
        $destExe = Join-Path $ws 'lua\scripts_modinstalled\internal\bin\x64\dfcompanion.exe'
        [void](New-Item -ItemType Directory -Path (Split-Path -Parent $destExe) -Force)
        # A copy of cmd.exe occupies the destination path as a process named
        # dfcompanion, without needing a game or a visible window.
        Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\cmd.exe') -Destination $destExe -Force
        $proc = $null
        try {
            $proc = Start-Process -FilePath $destExe -ArgumentList '/c', 'ping -n 30 127.0.0.1 > nul' -PassThru -WindowStyle Hidden
            $deadline = (Get-Date).AddSeconds(15)
            $found = @()
            while ((Get-Date) -lt $deadline) {
                $found = @(Get-Process -Name 'dfcompanion' -ErrorAction SilentlyContinue | Where-Object { $_.Id -eq $proc.Id })
                if ($found.Count -gt 0) { break }
                Start-Sleep -Milliseconds 100
            }
            if ($found.Count -eq 0) { throw "Test setup failed: '$destExe' never appeared as a running process." }
            Assert-Throws { Invoke-Install $ws @{ Stage = $true } } `
                'is running from' 'A running instance must be reported before anything is copied.'
            $content = Get-Content -LiteralPath $destExe -Raw
            Assert ($content -ne 'fake-exe') 'Rejected install must not overwrite the running binary.'
        } finally {
            if ($proc) {
                Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
                Wait-Process -Id $proc.Id -Timeout 15 -ErrorAction SilentlyContinue
            }
        }
    }

} finally {
    Remove-Item -LiteralPath $testBase -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host ""
if ($failures -gt 0) {
    Write-Error "$failures of $tests tests FAILED."
} else {
    Write-Host "$tests tests passed."
}
