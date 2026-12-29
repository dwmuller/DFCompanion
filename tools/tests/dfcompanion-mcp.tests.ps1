$ErrorActionPreference = 'Stop'
$tools = Split-Path -Parent $PSScriptRoot
$directory = Join-Path ([IO.Path]::GetTempPath()) "dfcompanion-mcp-$([guid]::NewGuid())"
$logs = Join-Path $directory 'telemetry [test]'
$server = Join-Path $directory 'dfcompanion-mcp.ps1'
$marker = Join-Path $directory 'dfhack-resolved'
$process = $null
$started = $false
$script:NextId = 0
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$http = $null

function Start-InspectionFixture {
    $listener.Start()
    $fixture = [PowerShell]::Create()
    [void]$fixture.AddScript({
        param($Listener)
        $ErrorActionPreference = 'Stop'
        while ($true) {
            try { $connection = $Listener.AcceptTcpClient() }
            catch [Net.Sockets.SocketException] { break }
            try {
                $stream = $connection.GetStream()
                $reader = [IO.StreamReader]::new($stream, [Text.Encoding]::UTF8, $false, 1024, $true)
                $request = $reader.ReadLine()
                $length = 0
                while ($line = $reader.ReadLine()) {
                    if ($line -match '^Content-Length: (\d+)$') { $length = [int]$Matches[1] }
                }
                $body = [char[]]::new($length)
                $offset = 0
                while ($offset -lt $length) {
                    $read = $reader.Read($body, $offset, $length - $offset)
                    if (!$read) { throw 'Incomplete HTTP request body.' }
                    $offset += $read
                }
                $path = $request.Split(' ')[1]
                $status = 200
                $headers = ''
                $json = @{ instance_id = 'a' * 32; request_path = $path; body = (-join $body) } | ConvertTo-Json -Compress
                switch -Regex ($path) {
                    'limit=1$' { $status = 302; $headers = "Location: http://127.0.0.1:1/not-followed`r`n" }
                    'limit=2$' { $json = '"' + ('x' * (2 * 1024 * 1024)) + '"' }
                    'limit=3$' { $json = 'not JSON' }
                    'limit=4$' { $json = @{ instance_id = 'a' * 32; text = '"' * 6000 } | ConvertTo-Json -Compress }
                    'limit=5$' { $json = @{ instance_id = 'a' * 32; text = '\"' * 1000 } | ConvertTo-Json -Compress }
                    'operations/99\?' { $status = 409; $json = '{"error":"Process changed"}' }
                    'operations/98\?' { $status = 404; $json = '{"error":"Operation evicted"}' }
                    'operations/97\?' { $status = 429; $json = '{"error":"Query already running"}' }
                    '/query$' {
                        $arguments = (-join $body) | ConvertFrom-Json
                        if ($arguments.name -eq 'read_note') {
                            $json = '{"instance_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","result":{"error":"Note not found"}}'
                        }
                    }
                }
                $bytes = [Text.Encoding]::UTF8.GetBytes($json)
                $prefix = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 $status Test`r`n${headers}Content-Type: application/json`r`nContent-Length: $($bytes.Length)`r`nConnection: close`r`n`r`n")
                try {
                    $stream.Write($prefix)
                    $stream.Write($bytes)
                } catch [IO.IOException] {
                    # The size-limit test deliberately disconnects before consuming the body.
                    if ($path -notmatch 'limit=2$') { throw }
                }
                $reader.Dispose()
            } finally { $connection.Dispose() }
        }
    }).AddArgument($listener)
    [void]$fixture.BeginInvoke()
    $fixture
}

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
    if ($Method -eq 'tools/call') {
        Assert ([Text.Encoding]::UTF8.GetByteCount($line) -le 12288) 'Final serialized MCP envelope exceeds 12 KiB.'
    }
    Assert ($response.jsonrpc -eq '2.0' -and $response.id -eq $script:NextId) 'Invalid JSON-RPC response envelope.'
    $response
}

function Invoke-Tool([string]$Name, $Arguments = @{}) {
    (Invoke-Rpc 'tools/call' @{ name = $Name; arguments = $Arguments }).result
}

try {
    $http = Start-InspectionFixture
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
    foreach ($argument in @('-NoProfile', '-NonInteractive', '-File', $server, '-TelemetryDirectory', $logs,
            '-CompanionPort', $listener.LocalEndpoint.Port.ToString())) {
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
    Assert ($discovery.Count -eq 7) 'Expected game execution, two telemetry and four inspection tools.'
    foreach ($name in @('dfhack_run', 'list_telemetry_logs', 'analyze_telemetry_logs',
            'get_recent_activity', 'inspect_operation', 'list_companion_tools', 'query_companion')) {
        Assert (@($discovery | Where-Object name -EQ $name).Count -eq 1) "Missing tool: $name"
    }
    Assert (($discovery | Where-Object name -EQ 'analyze_telemetry_logs').annotations.readOnlyHint) 'Telemetry analysis must be declared read-only.'

    $recent = Invoke-Tool 'get_recent_activity' @{ limit = 10; after_id = 4; epoch = 0; instance_id = 'a' * 32 }
    $data = $recent.content[0].text | ConvertFrom-Json
    Assert (!$recent.isError -and $data.request_path -match '^/api/inspect/activity\?' -and $data.request_path -match 'after_id=4') 'Activity must use the fixed localhost endpoint and preserve its cursor.'
    $operation = Invoke-Tool 'inspect_operation' @{ operation_id = 1; instance_id = 'a' * 32 }
    Assert (!$operation.isError -and $operation.content[0].text -match '/operations/1\?instance_id=') "Operation details must include the process identity: $($operation.content[0].text)"
    Assert (!(Invoke-Tool 'list_companion_tools').isError) 'Running tool discovery should use HTTP without DFHack.'
    $filtered = Invoke-Tool 'get_recent_activity' @{ view = 'messages'; kinds = 'warning,diagnostic'; before_id = 40; epoch = 0; instance_id = 'a' * 32; text_chars = 128 }
    $data = $filtered.content[0].text | ConvertFrom-Json
    Assert (!$filtered.isError -and $data.request_path -match 'kinds=warning%2Cdiagnostic' -and $data.request_path -match 'before_id=40') 'Filtered backfill options must be forwarded as encoded query fields.'
    $evidence = Invoke-Tool 'inspect_operation' @{ operation_id = 1; instance_id = 'a' * 32; view = 'evidence'; event_index = 7; text_offset = 1024; text_chars = 256 }
    Assert (!$evidence.isError -and $evidence.content[0].text -match 'event_index=7') 'Selected evidence pages must preserve the stable event index.'
    $catalog = Invoke-Tool 'list_companion_tools' @{ name = 'read_note'; schemas = $true }
    Assert (!$catalog.isError -and $catalog.content[0].text -match 'schemas=true') 'Selected schema options must be forwarded.'
    $query = Invoke-Tool 'query_companion' @{ name = 'tool_help'; arguments = @{ name = 'inspect_tile' } }
    $data = $query.content[0].text | ConvertFrom-Json
    $posted = $data.body | ConvertFrom-Json
    Assert (!$query.isError -and $data.request_path -eq '/api/inspect/query' -and $posted.arguments.name -eq 'inspect_tile') 'Read-only queries must POST the tool name and arguments as JSON.'
    Assert ((Invoke-Tool 'query_companion' @{ name = 'read_note'; arguments = @{ id = 999 } }).isError) 'Companion tool failures must not look like successful MCP queries.'
    foreach ($id in @(97, 98, 99)) {
        Assert ((Invoke-Tool 'inspect_operation' @{ operation_id = $id; instance_id = 'a' * 32 }).isError) 'Busy, evicted and stale-process responses must be explicit errors.'
    }
    $redirect = Invoke-Tool 'get_recent_activity' @{ limit = 1 }
    Assert ($redirect.isError -and $redirect.content[0].text -match 'HTTP 302') 'Redirects must never be followed.'
    Assert ((Invoke-Tool 'get_recent_activity' @{ limit = 2 }).isError) 'Oversized HTTP replies must be rejected.'
    Assert ((Invoke-Tool 'get_recent_activity' @{ limit = 3 }).isError) 'Malformed HTTP JSON must be rejected.'
    $escaped = Invoke-Tool 'get_recent_activity' @{ limit = 4 }
    Assert ($escaped.isError -and $escaped.content[0].text -match '12 KiB') 'Double-escaped oversized MCP output must return an explicit error.'
    Assert (!(Invoke-Tool 'get_recent_activity' @{ limit = 5 }).isError) 'An escaped result below the final serialized budget should remain available.'
    foreach ($arguments in @(@{ limit = 101 }, @{ limit = 1.5 }, @{ after_id = 1 },
            @{ epoch = -1; after_id = 0 }, @{ instance_id = 'bad' }, @{ url = 'http://example.invalid' })) {
        $invalid = Invoke-Tool 'get_recent_activity' $arguments
        Assert $invalid.isError "Invalid activity arguments must be rejected: $(ConvertTo-Json $arguments -Compress); reply: $($invalid.content[0].text)"
    }
    Assert ((Invoke-Tool 'query_companion' @{ name = 'tool_help'; arguments = @() }).isError) 'Query arguments must be an object.'
    Assert ((Invoke-Tool 'query_companion' @{ name = 'tool_help'; arguments = @{ name = 'x' * 20000 } }).isError) 'Query bodies must be bounded.'
    Assert ((Invoke-Tool 'inspect_operation' @{ operation_id = 1 }).isError) 'Operation lookup must require a process identity.'
    Assert ((Invoke-Tool 'inspect_operation' @{ operation_id = 1; instance_id = 'a' * 32; part = 'anything' }).isError) 'Unknown evidence parts must be rejected.'
    Assert ((Invoke-Tool 'list_companion_tools' @{ schemas = 'true' }).isError) 'Schema selection must be a boolean.'
    Assert (!(Test-Path -LiteralPath $marker)) 'Inspection must not resolve DFHack or execute a command.'
    $listener.Stop()
    $http.Stop()
    Assert ((Invoke-Tool 'get_recent_activity').isError) 'An unavailable Companion must return an explicit tool error.'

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
        $_.executable_path = 'C:\stage\dfcompanion.exe'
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
    Assert ($report.files.Count -eq 2 -and $report.items.Count -eq 1 -and $report.items[0].operations -eq 1) 'Rotated logs should correlate in compact overview pages by default.'
    Assert ($report.items[0].usage.prompt_tokens.reported_sum -eq 20 -and $null -eq $report.items[0].usage.cached_prompt_tokens.reported_sum) 'Reported usage and unknown cache counters must survive MCP serialization.'
    Assert ($report.capture_incomplete -and $report.issues_by_category[0].category -eq 'malformed_json') 'Warnings must be returned inside valid MCP JSON, not written to stdout.'
    $issues = (Invoke-Tool 'analyze_telemetry_logs' @{ section = 'issues'; source = 'nonmatching' }).content[0].text | ConvertFrom-Json
    Assert ($issues.items[0].category -eq 'malformed_json' -and $issues.scope.matching_operations -eq 0) 'Global capture issues must remain inspectable even with no matching operations.'
    $operations = (Invoke-Tool 'analyze_telemetry_logs' @{ section = 'operations'; source = 'game_report'; suppressed = 'true'; min_latency_ms = 20 }).content[0].text | ConvertFrom-Json
    Assert ($operations.items[0].operation_id -eq 1 -and $operations.items[0].requests -eq 1) 'Filtered operation projections must preserve IDs and request counts.'
    Assert ($result.content[0].text -notmatch 'private unrelated data') 'Unrelated files must not be read.'
    $selected = Invoke-Tool 'analyze_telemetry_logs' @{ files = @('companion-first [test].jsonl') }
    $report = $selected.content[0].text | ConvertFrom-Json
    Assert (!$selected.isError -and $report.files.Count -eq 1 -and $report.items[0].incomplete_requests -eq 1) 'Selected filenames must be treated literally and preserve missing boundaries.'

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

    $many = Join-Path $logs 'companion-many.jsonl'
    @(
        for ($id = 1; $id -le 40; $id++) {
            foreach ($event in @('operation_started', 'operation_finished')) {
                @{ schema_version = 1; run_id = 'many'; executable_path = 'C:\stage\dfcompanion.exe'; operation_id = $id
                    event = $event; outcome = 'completed'; latency_ms = $id
                    settings = @{ kind = 'turn'; model = 'model' } } | ConvertTo-Json -Compress
            }
        }
    ) | Set-Content -LiteralPath $many -Encoding UTF8
    $after = 0
    $ids = @()
    do {
        $page = Invoke-Tool 'analyze_telemetry_logs' @{ files = @('companion-many.jsonl'); section = 'operations'; limit = 100; offset = $after }
        Assert (!$page.isError) "Paged analysis failed: $($page.content[0].text)"
        $data = $page.content[0].text | ConvertFrom-Json
        $ids += @($data.items | ForEach-Object operation_id)
        $after = $data.page.next_offset
    } while ($null -ne $after)
    Assert ($ids.Count -eq 40 -and @($ids | Select-Object -Unique).Count -eq 40 -and $ids[0] -eq 40) 'Ranked telemetry pages must cover every operation exactly once under the serialized budget.'
    [IO.File]::Delete($many)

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
'@ | Set-Content -LiteralPath (Join-Path $directory 'WorktreeSettings.psm1') -Encoding UTF8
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
    $listener.Stop()
    if ($http) { $http.Stop(); $http.Dispose() }
    if ($process) {
        if ($started -and !$process.HasExited) { Stop-Process -Id $process.Id -Force }
        $process.Dispose()
    }
    Remove-Item -LiteralPath $directory -Recurse -Force
}
