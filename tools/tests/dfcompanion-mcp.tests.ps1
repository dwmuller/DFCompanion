$ErrorActionPreference = 'Stop'
$tools = Split-Path -Parent $PSScriptRoot
$directory = Join-Path ([IO.Path]::GetTempPath()) "dfcompanion-mcp-$([guid]::NewGuid())"
$logs = Join-Path $directory 'telemetry [test]'
$server = Join-Path $directory 'dfcompanion-mcp.ps1'
$marker = Join-Path $directory 'dfhack-resolved'
$process = $null
$started = $false
$script:NextId = 0

function Assert($Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}

function Invoke-Rpc([string]$Method, $Parameters = @{}) {
    $script:NextId++
    $request = @{ jsonrpc = '2.0'; id = $script:NextId; method = $Method; params = $Parameters }
    $process.StandardInput.WriteLine((ConvertTo-Json -InputObject $request -Depth 10 -Compress))
    $read = $process.StandardOutput.ReadLineAsync()
    if (!$read.Wait(15000)) { throw "MCP request timed out: $Method" }
    $line = $read.GetAwaiter().GetResult()
    if ($null -eq $line) { throw "MCP server closed stdout during $Method." }
    $response = ConvertFrom-Json -InputObject $line
    Assert ($response.jsonrpc -eq '2.0' -and $response.id -eq $script:NextId) 'Invalid JSON-RPC response envelope.'
    $response
}

function Invoke-Tool([string]$Name, $Arguments = @{}) {
    (Invoke-Rpc 'tools/call' @{ name = $Name; arguments = $Arguments }).result
}

try {
    [void][IO.Directory]::CreateDirectory($directory)
    Copy-Item -LiteralPath (Join-Path $tools 'dfcompanion-mcp.ps1') -Destination $server
    Copy-Item -LiteralPath (Join-Path $tools 'analyze-telemetry.ps1') -Destination $directory
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = (Get-Process -Id $PID).Path
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.WorkingDirectory = $directory
    foreach ($argument in @('-NoProfile', '-NonInteractive', '-File', $server, '-TelemetryDirectory', $logs)) {
        $start.ArgumentList.Add($argument)
    }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $start
    $started = $process.Start()
    Assert $started 'MCP server did not start.'
    $process.StandardInput.AutoFlush = $true
    $stderr = $process.StandardError.ReadToEndAsync()

    $initialize = Invoke-Rpc 'initialize' @{ protocolVersion = '2024-11-05'; capabilities = @{}; clientInfo = @{ name = 'test'; version = '1' } }
    Assert ($initialize.result.serverInfo.name -eq 'dfcompanion-dev') 'Renamed server identity was not advertised.'
    $process.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized"}')
    $discovery = (Invoke-Rpc 'tools/list').result.tools
    Assert ($discovery.Count -eq 3) 'Expected game execution and two telemetry tools.'
    foreach ($name in @('dfhack_run', 'list_telemetry_logs', 'analyze_telemetry_logs')) {
        Assert (@($discovery | Where-Object name -EQ $name).Count -eq 1) "Missing tool: $name"
    }
    Assert (($discovery | Where-Object name -EQ 'analyze_telemetry_logs').annotations.readOnlyHint) 'Telemetry analysis must be declared read-only.'

    $listing = Invoke-Tool 'list_telemetry_logs'
    $data = $listing.content[0].text | ConvertFrom-Json
    Assert (!$listing.isError -and !$data.directory_exists -and $data.logs.Count -eq 0) 'A not-yet-created log directory should be explicit and empty.'
    $empty = Invoke-Tool 'analyze_telemetry_logs'
    Assert ($empty.isError -and $empty.content[0].text -match 'No Companion telemetry logs') 'Analysis without logs must return a tool error.'

    [void][IO.Directory]::CreateDirectory($logs)
    $first = Join-Path $logs 'companion-first [test].jsonl'
    $second = Join-Path $logs 'companion-second.jsonl'
    $unrelated = Join-Path $logs 'unrelated.jsonl'
    $rows = @(
        @{ event = 'operation_started'; operation_id = 1 }
        @{ event = 'turn_context'; operation_id = 1; turn_source = 'game_report'; user_interaction = $false }
        @{ event = 'request_started'; operation_id = 1; request = 1; purpose = 'initial request'; estimated_input = 10 }
        @{ event = 'request_finished'; operation_id = 1; request = 1; purpose = 'initial request'; outcome = 'response'; estimated_input = 10; usage = @{ prompt_tokens = 20; completion_tokens = 3 } }
        @{ event = 'turn_committed'; operation_id = 1; answer_suppressed = $true }
        @{ event = 'operation_finished'; operation_id = 1; outcome = 'completed'; requests = 1; latency_ms = 25; first_attempt_success = $true }
    ) | ForEach-Object {
        $_.schema_version = 1
        $_.run_id = 'test-run'
        $_.source_fingerprint = 'test-build'
        $_.settings = @{ kind = 'turn'; model = 'model'; profile_id = 'profile' }
        ConvertTo-Json -InputObject $_ -Compress -Depth 10
    }
    $rows[0..2] | Set-Content -LiteralPath $first -Encoding UTF8
    $rows[3..5] | Set-Content -LiteralPath $second -Encoding UTF8
    '{"partial_line":' | Add-Content -LiteralPath $second -Encoding UTF8
    'private unrelated data' | Set-Content -LiteralPath $unrelated -Encoding UTF8
    (Get-Item -LiteralPath $first).LastWriteTimeUtc = [datetime]::UtcNow.AddMinutes(-1)
    (Get-Item -LiteralPath $second).LastWriteTimeUtc = [datetime]::UtcNow
    $listing = (Invoke-Tool 'list_telemetry_logs').content[0].text | ConvertFrom-Json
    Assert ($listing.directory_exists -and $listing.logs.Count -eq 2) 'Only Companion JSONL logs should be listed.'
    Assert ($listing.logs[0].name -eq 'companion-second.jsonl' -and $listing.logs[0].bytes -gt 0 -and $listing.logs[0].last_write_time_utc) 'Logs should have metadata and be newest-first.'

    $result = Invoke-Tool 'analyze_telemetry_logs'
    Assert (!$result.isError) 'Incomplete captures should be analyzed, not rejected.'
    $report = $result.content[0].text | ConvertFrom-Json
    Assert ($report.files.Count -eq 2 -and $report.groups.Count -eq 1 -and $report.groups[0].operations -eq 1) 'Rotated logs should correlate by default.'
    Assert ($report.groups[0].usage.prompt_tokens.reported_sum -eq 20 -and $null -eq $report.groups[0].usage.cached_prompt_tokens.reported_sum) 'Reported usage and unknown cache counters must survive MCP serialization.'
    Assert ($report.capture_incomplete -and $report.issues[0].category -eq 'malformed_json') 'Warnings must be returned inside valid MCP JSON, not written to stdout.'
    Assert ($result.content[0].text -notmatch 'private unrelated data') 'Unrelated files must not be read.'
    $selected = Invoke-Tool 'analyze_telemetry_logs' @{ files = @('companion-first [test].jsonl') }
    $report = $selected.content[0].text | ConvertFrom-Json
    Assert (!$selected.isError -and $report.files.Count -eq 1 -and $report.groups[0].incomplete_requests -eq 1) 'Selected filenames must be treated literally and preserve missing boundaries.'

    $writer = [IO.File]::Open($first, [IO.FileMode]::Append, [IO.FileAccess]::Write,
        ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try {
        $selected = Invoke-Tool 'analyze_telemetry_logs' @{ files = @('companion-first [test].jsonl') }
        $report = $selected.content[0].text | ConvertFrom-Json
        Assert (!$selected.isError -and $report.records -eq 3) 'MCP analysis must read a log held open by its writer.'
        $bytes = [Text.Encoding]::UTF8.GetBytes($rows[3] + "`n")
        $writer.Write($bytes, 0, $bytes.Length)
        $writer.Flush()
        $selected = Invoke-Tool 'analyze_telemetry_logs' @{ files = @('companion-first [test].jsonl') }
        $report = $selected.content[0].text | ConvertFrom-Json
        Assert (!$selected.isError -and $report.records -eq 4) 'The writer must remain usable after MCP analysis.'
    } finally {
        $writer.Dispose()
    }

    foreach ($arguments in @(
        @{ files = @('..\unrelated.jsonl') },
        @{ files = @($unrelated) },
        @{ files = @('unrelated.jsonl') },
        @{ files = @('missing.jsonl') },
        @{ files = @() },
        @{ files = $null },
        @{ files = 'companion-second.jsonl' },
        @{ files = @(3) },
        @{ path = $directory }
    )) {
        Assert ((Invoke-Tool 'analyze_telemetry_logs' $arguments).isError) 'Invalid file selections must return a tool error.'
    }
    Assert ((Invoke-Tool 'list_telemetry_logs' @{ path = $directory }).isError) 'Listing must not accept an arbitrary directory.'
    $invalidName = Invoke-Rpc 'tools/call' @{ name = @('dfhack_run', 'list_telemetry_logs'); arguments = @{ command = 'echo' } }
    Assert ($invalidName.result.isError) 'A non-string tool name must not dispatch multiple tools.'
    Assert ((Invoke-Tool 'not_a_tool' @{ command = 'echo' }).isError) 'Unknown tool names must not execute DFHack.'
    Assert (!(Test-Path -LiteralPath $marker)) 'Telemetry must not resolve or execute DFHack.'

    @'
function Resolve-DfHackExe {
    Set-Content -LiteralPath (Join-Path $PSScriptRoot 'dfhack-resolved') -Value 'called'
    Join-Path $PSScriptRoot 'fake-dfhack.ps1'
}
Export-ModuleMember -Function Resolve-DfHackExe
'@ | Set-Content -LiteralPath (Join-Path $directory 'dfhack.psm1') -Encoding UTF8
    @'
if ($args[0] -eq 'fail') {
    $global:LASTEXITCODE = 7
    Write-Output 'fake DFHack failure'
    return
}
$global:LASTEXITCODE = 0
ConvertTo-Json -InputObject @($args) -Compress
'@ | Set-Content -LiteralPath (Join-Path $directory 'fake-dfhack.ps1') -Encoding UTF8
    $game = Invoke-Tool 'dfhack_run' @{ command = 'echo "two words"'; args = @('extra value') }
    $received = $game.content[0].text | ConvertFrom-Json
    Assert (!$game.isError -and $received.Count -eq 3 -and $received[0] -eq 'echo' -and $received[1] -eq 'two words' -and $received[2] -eq 'extra value') 'DFHack command quoting and separate arguments must be preserved.'
    $failure = Invoke-Tool 'dfhack_run' @{ command = 'fail' }
    Assert ($failure.isError) "DFHack exit failures must remain tool errors: $($failure | ConvertTo-Json -Depth 5 -Compress)"
    Assert ((Invoke-Tool 'dfhack_run' @{ command = ' ' }).isError) 'Empty DFHack commands must fail explicitly.'
    Assert ((Invoke-Tool 'dfhack_run' @{ command = 'echo'; args = 'not-an-array' }).isError) 'Invalid DFHack arguments must fail explicitly.'
    Assert (!(Invoke-Tool 'list_telemetry_logs').isError) 'A failed tool call must not terminate the server.'
    Assert ((Invoke-Rpc 'unsupported').error.code -eq -32601) 'Unknown MCP methods must return JSON-RPC errors.'

    $process.StandardInput.Close()
    Assert ($process.WaitForExit(15000)) 'MCP server did not exit after stdin closed.'
    Assert ($process.ExitCode -eq 0 -and [string]::IsNullOrWhiteSpace($process.StandardOutput.ReadToEnd())) 'Only requested JSON-RPC responses may appear on stdout.'
    Assert ($stderr.GetAwaiter().GetResult() -match 'DFCompanion development MCP server starting') 'Startup diagnostics should go to stderr.'
    Write-Output 'DFCompanion MCP subprocess tests passed (no live game required).'
}
finally {
    if ($process) {
        if ($started -and !$process.HasExited) { Stop-Process -Id $process.Id -Force }
        $process.Dispose()
    }
    Remove-Item -LiteralPath $directory -Recurse -Force
}
