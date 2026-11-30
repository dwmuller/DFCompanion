#requires -Version 7.0
<#
.SYNOPSIS
Moves a reviewed draft to its sibling articles directory and registers it for bundling.

.DESCRIPTION
Article IDs are filenames without .md; metadata must not contain an id field.
The draft must be inside this repository. Existing destinations are never overwritten.
With --research, a running companion loads the promoted file on its next knowledge
refresh; it becomes embedded on the next build. This script does not commit changes.
After promotion, rustfmt formats only knowledge.rs; formatting failures are
reported without undoing the completed promotion.

.PARAMETER Draft
Full filename of the reviewed draft article.

.EXAMPLE
.\tools\promote-kb-article.ps1 -Draft C:\repo\kb\drafts\trade-depot-wagon-access.md
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory, Position = 0)]
    [string]$Draft
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$source = Get-Item -LiteralPath $Draft
if ($source.PSIsContainer -or $source.Extension -cne '.md' -or $source.Directory.Name -ne 'drafts') {
    throw 'Expected a Markdown file in a drafts directory.'
}
$id = $source.BaseName
if ($id.Length -gt 80 -or $id -cnotmatch '^[a-z0-9-]+$') {
    throw 'Article filename must contain lowercase ASCII letters, digits and hyphens (maximum 80 characters).'
}
$relativeSource = [IO.Path]::GetRelativePath($root, $source.FullName)
if ($relativeSource.StartsWith("..\") -or [IO.Path]::IsPathRooted($relativeSource)) {
    throw 'Draft must be inside the repository so its promoted article can be bundled.'
}
$text = [IO.File]::ReadAllText($source.FullName)
$header = [regex]::Match($text, '\A\+\+\+\r?\n(?<metadata>.*?)\r?\n\+\+\+\r?\n', 'Singleline')
if (-not $header.Success) {
    throw 'Article must have a +++ metadata header.'
}
if ($header.Groups['metadata'].Value -match '(?m)^\s*id\s*=') {
    throw 'Remove the id metadata field; the filename is the article ID.'
}

$articles = Join-Path $source.Directory.Parent.FullName 'articles'
$destination = Join-Path $articles $source.Name
if (Test-Path -LiteralPath $destination) {
    throw "Destination already exists: '$destination'."
}
$knowledgePath = Join-Path $root 'src\knowledge.rs'
$knowledge = [IO.File]::ReadAllText($knowledgePath)
$marker = '    // END BUNDLED ARTICLES - used by tools/promote-kb-article.ps1'
$markers = [regex]::Matches($knowledge, '(?m)^' + [regex]::Escape($marker) + '\r?$')
if ($markers.Count -ne 1) {
    throw "Expected exactly one BUNDLED marker in '$knowledgePath'."
}
$include = [IO.Path]::GetRelativePath((Split-Path -Parent $knowledgePath), $destination).Replace('\', '/')
if ($include.Contains('"')) {
    throw 'Article path cannot contain quotation marks.'
}
if ($knowledge.Contains("include_str!(`"$include`")") -or
    [regex]::IsMatch($knowledge, '\(\s*"' + [regex]::Escape($source.Name) + '"\s*,')) {
    throw "Article '$id' is already registered in BUNDLED."
}
$newline = if ($knowledge.Contains("`r`n")) { "`r`n" } else { "`n" }
$entry = "    (`"$($source.Name)`", include_str!(`"$include`")),$newline"
$updated = $knowledge.Insert($markers[0].Index, $entry)

if ($PSCmdlet.ShouldProcess($source.FullName, "Promote to '$destination' and register in BUNDLED")) {
    $temp = "$knowledgePath.$([guid]::NewGuid().ToString('N')).tmp"
    $moved = $false
    try {
        [IO.File]::WriteAllText($temp, $updated, [Text.UTF8Encoding]::new($false))
        [IO.Directory]::CreateDirectory($articles) | Out-Null
        if ([IO.File]::ReadAllText($knowledgePath) -cne $knowledge) {
            throw 'knowledge.rs changed during promotion; retry after reviewing the changes.'
        }
        [IO.File]::Move($source.FullName, $destination)
        $moved = $true
        [IO.File]::Move($temp, $knowledgePath, $true)
    }
    catch {
        if ($moved) {
            [IO.File]::Move($destination, $source.FullName)
        }
        throw
    }
    finally {
        if ([IO.File]::Exists($temp)) {
            [IO.File]::Delete($temp)
        }
    }
    Push-Location -LiteralPath $root
    try {
        & rustfmt --edition 2021 --config skip_children=true $knowledgePath
        if ($LASTEXITCODE -ne 0) {
            throw "rustfmt failed with exit code $LASTEXITCODE."
        }
    }
    catch {
        throw "Article was promoted to '$destination' and registered in BUNDLED, but formatting failed: $_"
    }
    finally {
        Pop-Location
    }
    Write-Output "Promoted '$destination', registered it in BUNDLED, and formatted knowledge.rs."
}
