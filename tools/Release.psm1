<#
.SYNOPSIS
Release checks used by New-Release.ps1.
#>

# DLLs that are part of every supported Windows version. Add a name only after
# checking that Windows itself provides it.
$windowsDlls = @(
    'advapi32.dll', 'bcrypt.dll', 'bcryptprimitives.dll', 'combase.dll', 'comctl32.dll', 'crypt32.dll',
    'dwmapi.dll', 'gdi32.dll', 'imm32.dll', 'kernel32.dll', 'ntdll.dll', 'ole32.dll', 'oleaut32.dll',
    'shell32.dll', 'shlwapi.dll', 'user32.dll', 'uxtheme.dll', 'ws2_32.dll'
)

function Invoke-Checked {
    param([Parameter(Mandatory)][string]$Command, [string[]]$Arguments = @())

    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw "'$Command $($Arguments -join ' ')' failed with exit code $LASTEXITCODE." }
}

function Get-CargoVersion {
    param([Parameter(Mandatory)][string]$Path)

    $section = ''
    foreach ($line in Get-Content -LiteralPath $Path) {
        if ($line -match '^\s*\[(.+)\]\s*$') { $section = $Matches[1] }
        elseif ($section -eq 'package' -and $line -match '^version\s*=\s*"(\d+\.\d+\.\d+)"') { return $Matches[1] }
    }
    throw "No X.Y.Z package version found in '$Path'."
}

function Get-ModVersion {
    param([Parameter(Mandatory)][string]$InfoText)

    if ($InfoText -notmatch '\[NUMERIC_VERSION:(\d+)\]') { throw 'info.txt has no valid NUMERIC_VERSION.' }
    $numeric = [int]$Matches[1]
    if ($InfoText -notmatch '\[DISPLAYED_VERSION:([^\]]+)\]') { throw 'info.txt has no DISPLAYED_VERSION.' }
    return [pscustomobject]@{ Numeric = $numeric; Displayed = $Matches[1] }
}

function Assert-ModVersionUpdated {
    <# Fails if lua/ differs from the previous release without new mod versions. #>
    param([Parameter(Mandatory)][string]$Root, [string]$PreviousTag)

    $current = Get-ModVersion (Get-Content -LiteralPath (Join-Path $Root 'lua/info.txt') -Raw)
    if (-not $PreviousTag) { return }

    $changed = @(Invoke-Checked git @('-C', $Root, 'diff', '--name-only', $PreviousTag, '--', 'lua'))
    if (-not $changed) { return }

    $previous = Get-ModVersion ((Invoke-Checked git @('-C', $Root, 'show', "${PreviousTag}:lua/info.txt")) -join "`n")
    if ($current.Numeric -le $previous.Numeric -or $current.Displayed -eq $previous.Displayed) {
        throw ("Mod files changed since $PreviousTag ($($changed -join ', ')). In lua/info.txt, increase " +
            "NUMERIC_VERSION (was $($previous.Numeric)) and change DISPLAYED_VERSION (was $($previous.Displayed)).")
    }
}

function Get-ImportedDll {
    <# Lists the DLLs a Windows executable imports, including delay-loaded ones. #>
    param([Parameter(Mandatory)][string]$Path)

    $bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Path).ProviderPath)
    $stream = [IO.MemoryStream]::new($bytes)
    $reader = [Reflection.PortableExecutable.PEReader]::new($stream)
    try {
        $headers = $reader.PEHeaders
        $toOffset = {
            param([int]$Rva)
            $index = $headers.GetContainingSectionIndex($Rva)
            if ($index -lt 0) { throw "Invalid address $Rva in '$Path'." }
            $section = $headers.SectionHeaders[$index]
            $Rva - $section.VirtualAddress + $section.PointerToRawData
        }
        $tables = @(
            @{ Directory = $headers.PEHeader.ImportTableDirectory; EntrySize = 20; NameField = 12 }
            @{ Directory = $headers.PEHeader.DelayImportTableDirectory; EntrySize = 32; NameField = 4 }
        )
        $names = foreach ($table in $tables) {
            if ($table.Directory.Size -eq 0) { continue }
            $entry = & $toOffset $table.Directory.RelativeVirtualAddress
            while (($nameRva = [BitConverter]::ToInt32($bytes, $entry + $table.NameField)) -ne 0) {
                $start = & $toOffset $nameRva
                $end = [Array]::IndexOf($bytes, [byte]0, $start)
                [Text.Encoding]::ASCII.GetString($bytes, $start, $end - $start).ToLowerInvariant()
                $entry += $table.EntrySize
            }
        }
        return $names | Sort-Object -Unique
    }
    finally { $reader.Dispose() }
}

function Assert-WindowsImportsOnly {
    param([Parameter(Mandatory)][string]$Path)

    $imports = @(Get-ImportedDll $Path)
    if (-not $imports) { throw "No imported DLLs found in '$Path'." }
    $unexpected = @($imports | Where-Object { $_ -notin $windowsDlls -and $_ -notlike 'api-ms-win-core-*' })
    if ($unexpected) { throw "'$Path' imports DLLs that players might not have: $($unexpected -join ', ')." }
}

function Assert-NoticeCurrent {
    param([Parameter(Mandatory)][string]$Root)

    $generated = [IO.Path]::GetTempFileName()
    Push-Location $Root
    try {
        Invoke-Checked cargo @('about', 'generate', '--locked', '--fail', 'about.hbs', '-o', $generated)
        $expected = (Get-Content -LiteralPath $generated -Raw) -replace "`r`n", "`n"
        $actual = (Get-Content -LiteralPath 'NOTICE.md' -Raw) -replace "`r`n", "`n"
        if ($expected -cne $actual) {
            throw 'NOTICE.md is out of date. Run: cargo about generate --fail about.hbs -o NOTICE.md'
        }
    }
    finally {
        Pop-Location
        Remove-Item -LiteralPath $generated
    }
}

Export-ModuleMember -Function Invoke-Checked, Get-CargoVersion, Get-ModVersion, Assert-ModVersionUpdated,
    Get-ImportedDll, Assert-WindowsImportsOnly, Assert-NoticeCurrent
