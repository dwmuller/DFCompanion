#requires -Version 7.0
# Run directly with pwsh; uses isolated fixture repositories and no Pester dependency.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) "dfcompanion-promotion-$([guid]::NewGuid().ToString('N'))"
$script = Join-Path (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)) 'tools\promote-kb-article.ps1'
$fixtureKnowledge = @'
const BUNDLED: &[(&str, &str)] = &[
    // END BUNDLED ARTICLES - used by tools/promote-kb-article.ps1
];
mod untouched;
fn fixture( ){ }
'@
$article = "+++`r`ntitle = `"Reviewed article`"`r`nsources = [`"A source`"]`r`n+++`r`n`r`nUnchanged body.`r`n"

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

try {
    foreach ($case in @('success', 'what-if', 'destination', 'registration', 'marker', 'metadata', 'rollback', 'format-failure')) {
        $fixture = Join-Path $root $case
        foreach ($directory in @('tools', 'src', 'kb\drafts', 'kb\articles')) {
            [IO.Directory]::CreateDirectory((Join-Path $fixture $directory)) | Out-Null
        }
        $promote = Join-Path $fixture 'tools\promote-kb-article.ps1'
        Copy-Item -LiteralPath $script -Destination $promote
        $draft = Join-Path $fixture 'kb\drafts\reviewed-article.md'
        $destination = Join-Path $fixture 'kb\articles\reviewed-article.md'
        $knowledge = Join-Path $fixture 'src\knowledge.rs'
        $untouched = Join-Path $fixture 'src\untouched.rs'
        [IO.File]::WriteAllText($untouched, 'pub fn untouched( ){ }')
        $original = $fixtureKnowledge
        switch ($case) {
            'destination' { [IO.File]::WriteAllText($destination, 'Existing article') }
            'registration' {
                $original = $original.Replace('    // END', "    (`n        `"reviewed-article.md`", include_str!(`"../other/reviewed-article.md`"),`n    ),`n    // END")
            }
            'marker' { $original = $original.Replace('END BUNDLED ARTICLES', 'NO MARKER') }
            'metadata' { $articleForCase = $article.Replace('title =', "id = `"reviewed-article`"`r`ntitle =") }
            'format-failure' { $original += "`nfn broken( }" }
        }
        if ($case -ne 'metadata') { $articleForCase = $article }
        [IO.File]::WriteAllText($draft, $articleForCase, [Text.UTF8Encoding]::new($false))
        [IO.File]::WriteAllText($knowledge, $original, [Text.UTF8Encoding]::new($false))
        $beforeBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($draft))
        $lock = $null
        if ($case -eq 'rollback') {
            $lock = [IO.File]::Open($knowledge, 'Open', 'Read', 'Read')
        }
        $failed = $false
        $failure = ''
        try {
            & $promote -Draft $draft -WhatIf:($case -eq 'what-if') | Out-Null
        }
        catch {
            $failed = $true
            $failure = $_.ToString()
        }
        finally {
            if ($lock) { $lock.Dispose() }
        }
        if ($case -in @('success', 'format-failure')) {
            Assert-True ($failed -eq ($case -eq 'format-failure')) "Unexpected formatting outcome for $case."
            Assert-True (-not [IO.File]::Exists($draft)) 'Draft was not moved.'
            Assert-True ([Convert]::ToBase64String([IO.File]::ReadAllBytes($destination)) -ceq $beforeBytes) 'Article bytes changed.'
            $formatted = [IO.File]::ReadAllText($knowledge)
            $expected = '\(\s*"reviewed-article.md",\s*include_str!\("../kb/articles/reviewed-article.md"\),?\s*\),'
            Assert-True ($formatted -match $expected) 'BUNDLED entry is missing or incorrect.'
            Assert-True (-not ([IO.File]::ReadAllBytes($knowledge)[0] -eq 0xEF)) 'Knowledge file gained a BOM.'
            if ($case -eq 'success') {
                Assert-True ($formatted.Contains('fn fixture() {}')) 'Knowledge file was not formatted.'
            }
            else {
                Assert-True ($failure.Contains('was promoted') -and $failure.Contains('formatting failed')) 'Formatting failure did not report the completed promotion.'
            }
        }
        else {
            Assert-True ($failed -eq ($case -ne 'what-if')) "Unexpected outcome for $case."
            Assert-True ([IO.File]::Exists($draft)) "Draft lost in $case."
            Assert-True ([IO.File]::ReadAllText($knowledge) -ceq $original) "Source changed in $case."
            if ($case -eq 'destination') {
                Assert-True ([IO.File]::ReadAllText($destination) -ceq 'Existing article') 'Destination was overwritten.'
            }
            else {
                Assert-True (-not [IO.File]::Exists($destination)) "Unexpected promoted file in $case."
            }
        }
        Assert-True ([IO.File]::ReadAllText($untouched) -ceq 'pub fn untouched( ){ }') "Formatting modified another file in $case."
        Assert-True (@(Get-ChildItem -LiteralPath (Join-Path $fixture 'src') -Filter '*.tmp').Count -eq 0) "Temporary files remain in $case."
        Write-Output "PASS: $case"
    }
}
finally {
    if ([IO.Directory]::Exists($root)) {
        [IO.Directory]::Delete($root, $true)
    }
}
