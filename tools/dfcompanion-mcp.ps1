<#
.SYNOPSIS
Project development MCP server for DFHack commands and Companion telemetry.
.DESCRIPTION
Uses newline-delimited JSON-RPC on stdin/stdout. Diagnostics go to stderr.
Telemetry tools are read-only and restricted to the configured log directory.
#>
param(
    [string]$TelemetryDirectory = (Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'DFCompanion\DFCompanion\data\telemetry')
)

$ErrorActionPreference = 'Stop'
$TelemetryDirectory = [IO.Path]::GetFullPath($TelemetryDirectory)

# Ensure UTF-8 without BOM on stdout so VS Code's JSON-RPC parser never chokes
[Console]::InputEncoding  = [System.Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

function Send-McpResponse {
    param([Parameter(Mandatory)]$Payload)
    $json = $Payload | ConvertTo-Json -Depth 40 -Compress
    [Console]::Out.WriteLine($json)
    [Console]::Out.Flush()
}

function Assert-ToolArguments($Arguments, [string[]]$Allowed) {
    if ($null -eq $Arguments) { return }
    if ($Arguments -isnot [pscustomobject]) { throw 'Tool arguments must be a JSON object.' }
    foreach ($property in $Arguments.PSObject.Properties.Name) {
        if ($property -cnotin $Allowed) { throw "Unknown argument: $property" }
    }
}

function Get-TelemetryFiles {
    if (!(Test-Path -LiteralPath $TelemetryDirectory)) { return }
    if (!(Test-Path -LiteralPath $TelemetryDirectory -PathType Container)) {
        throw 'The telemetry directory is not a directory.'
    }
    Get-ChildItem -LiteralPath $TelemetryDirectory -Filter 'companion-*.jsonl' -File |
        Sort-Object -Property @{ Expression = 'LastWriteTimeUtc'; Descending = $true }, Name
}

function Invoke-DfHackCommand($Arguments) {
    Assert-ToolArguments $Arguments @('command', 'args')
    if ($Arguments.command -isnot [string] -or [string]::IsNullOrWhiteSpace($Arguments.command)) {
        throw 'command must be a nonempty string.'
    }
    if ($null -ne $Arguments.args -and
        ($Arguments.args -isnot [array] -or @($Arguments.args | Where-Object { $_ -isnot [string] }).Count)) {
        throw 'args must be an array of strings.'
    }
    # Resolve only for game calls, so telemetry also works without DFHack installed.
    Import-Module (Join-Path $PSScriptRoot 'dfhack.psm1') -ErrorAction Stop
    $exe = Resolve-DfHackExe
    $tokens = [System.Management.Automation.PSParser]::Tokenize($Arguments.command, [ref]$null) |
        Where-Object { $_.Type -in 'Command', 'CommandArgument', 'String' } |
        ForEach-Object { $_.Content }
    if (!$tokens) { $tokens = @($Arguments.command) }
    $extraArgs = @($Arguments.args | Where-Object { $null -ne $_ })
    $allArgs = @($tokens) + $extraArgs
    $output = & $exe @allArgs 2>&1 | Out-String
    $exitCode = $LASTEXITCODE
    if ([string]::IsNullOrWhiteSpace($output)) {
        $output = if ($exitCode -ne 0) { "dfhack-run.exe failed with exit code $exitCode." }
            else { '(Command succeeded with no output)' }
    }
    @{ text = $output.Trim(); isError = ($exitCode -ne 0) }
}

function Invoke-TelemetryList($Arguments) {
    Assert-ToolArguments $Arguments @()
    $files = @(Get-TelemetryFiles)
    $listing = [ordered]@{
        directory = $TelemetryDirectory
        directory_exists = Test-Path -LiteralPath $TelemetryDirectory -PathType Container
        logs = @($files | ForEach-Object {
            [ordered]@{
                name = $_.Name
                bytes = $_.Length
                last_write_time_utc = $_.LastWriteTimeUtc.ToString('o')
            }
        })
    }
    @{ text = ConvertTo-Json -InputObject $listing -Depth 5 -Compress; isError = $false }
}

function Invoke-TelemetryAnalysis($Arguments) {
    Assert-ToolArguments $Arguments @('files')
    $available = @(Get-TelemetryFiles)
    if ($null -ne $Arguments -and $Arguments.PSObject.Properties.Name -ccontains 'files') {
        if ($Arguments.files -isnot [array] -or !$Arguments.files.Count -or
            @($Arguments.files | Where-Object { $_ -isnot [string] -or [string]::IsNullOrWhiteSpace($_) }).Count) {
            throw 'files must be a nonempty array of log filenames.'
        }
        $selected = @(
            foreach ($name in $Arguments.files) {
                $file = $available | Where-Object Name -EQ $name | Select-Object -First 1
                if (!$file) { throw "Telemetry log is not available in the configured directory: $name" }
                $file.FullName
            }
        )
    } else {
        $selected = @($available | ForEach-Object FullName)
    }
    if (!$selected.Count) { throw 'No Companion telemetry logs are available in the configured directory.' }
    # Malformed/lost-record warnings are represented in the analyzer's report,
    # and must not corrupt the MCP stdout transport.
    $paths = @($selected | ForEach-Object { [System.Management.Automation.WildcardPattern]::Escape($_) })
    $report = & (Join-Path $PSScriptRoot 'analyze-telemetry.ps1') -Path $paths -AsJson -WarningAction SilentlyContinue
    @{ text = $report; isError = $false }
}

[Console]::Error.WriteLine('DFCompanion development MCP server starting...')

while ($null -ne ($line = [Console]::In.ReadLine())) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }

    try {
        $req = $line | ConvertFrom-Json
    } catch {
        continue
    }

    # Notifications (no 'id' property) do not expect a JSON-RPC response
    if ($null -eq $req.id) { continue }

    switch ($req.method) {
        "initialize" {
            Send-McpResponse @{
                jsonrpc = "2.0"
                id      = $req.id
                result  = @{
                    protocolVersion = "2024-11-05"
                    capabilities    = @{ tools = @{} }
                    serverInfo      = @{ name = "dfcompanion-dev"; version = "1.1.0" }
                }
            }
        }

        "tools/list" {
            Send-McpResponse @{
                jsonrpc = "2.0"
                id      = $req.id
                result  = @{
                    tools = @(
                        @{
                            name        = "dfhack_run"
                            description = "Execute a DFHack command in a running Dwarf Fortress instance via dfhack-run."
                            inputSchema = @{
                                type       = "object"
                                properties = @{
                                    command = @{
                                        type        = "string"
                                        description = "The DFHack command to run (e.g., 'ls', 'prospect all', 'lua print(df.global.world.frame_counter)')."
                                    }
                                    args = @{
                                        type        = "array"
                                        items       = @{ type = "string" }
                                        description = "Optional separate arguments if not included directly in the command string."
                                    }
                                }
                                required = @("command")
                                additionalProperties = $false
                            }
                        }
                        @{
                            name = 'list_telemetry_logs'
                            description = 'List available Companion telemetry log filenames, byte sizes and UTC modification times, newest first. Only the configured local telemetry directory is listed; no log content is returned.'
                            inputSchema = @{
                                type = 'object'
                                properties = @{}
                                additionalProperties = $false
                            }
                            annotations = @{ readOnlyHint = $true; destructiveHint = $false; idempotentHint = $true; openWorldHint = $false }
                        }
                        @{
                            name = 'analyze_telemetry_logs'
                            description = 'Analyze Companion telemetry using bounded shared snapshots, including active logs. By default reads all available logs; optionally select filenames returned by list_telemetry_logs. Correlates rotated files and reports usage, latency, estimates, tools, compaction, suppressed turns and incomplete captures. Missing usage remains unknown; no monetary costs or inferred cache hits/misses.'
                            inputSchema = @{
                                type = 'object'
                                properties = @{
                                    files = @{
                                        type = 'array'
                                        minItems = 1
                                        items = @{ type = 'string'; minLength = 1 }
                                        description = 'Optional log filenames from list_telemetry_logs, not paths. Omit to analyze all retained logs together.'
                                    }
                                }
                                additionalProperties = $false
                            }
                            annotations = @{ readOnlyHint = $true; destructiveHint = $false; idempotentHint = $true; openWorldHint = $false }
                        }
                    )
                }
            }
        }

        "tools/call" {
            try {
                if ($req.params.name -isnot [string]) { throw 'Tool name must be a string.' }
                $result = switch -CaseSensitive ($req.params.name) {
                    'dfhack_run' { Invoke-DfHackCommand $req.params.arguments }
                    'list_telemetry_logs' { Invoke-TelemetryList $req.params.arguments }
                    'analyze_telemetry_logs' { Invoke-TelemetryAnalysis $req.params.arguments }
                    default { throw "Unknown tool: $($req.params.name)" }
                }
            } catch {
                $result = @{ text = $_.Exception.Message; isError = $true }
            }

            Send-McpResponse @{
                jsonrpc = "2.0"
                id      = $req.id
                result  = @{
                    content = @(
                        @{
                            type = "text"
                            text = $result.text
                        }
                    )
                    isError = $result.isError
                }
            }
        }

        default {
            Send-McpResponse @{
                jsonrpc = "2.0"
                id      = $req.id
                error   = @{
                    code    = -32601
                    message = "Method not found: $($req.method)"
                }
            }
        }
    }
}
