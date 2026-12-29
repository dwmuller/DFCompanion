$ErrorActionPreference = 'Stop'
$analyzer = Join-Path (Split-Path -Parent $PSScriptRoot) 'analyze-telemetry.ps1'
$directory = Join-Path ([IO.Path]::GetTempPath()) "dfcompanion-telemetry-analysis-$([guid]::NewGuid())"
[void][IO.Directory]::CreateDirectory($directory)

function Assert($Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}

function Record([string]$Run, $Operation, [string]$Event, [hashtable]$Fields = @{}, [string]$Model = 'model', [string]$Kind = 'turn') {
    $record = [ordered]@{
        schema_version = 1; run_id = $Run; executable_path = 'C:\stage\dfcompanion.exe'
        executable_mtime_utc = '2026-01-01T00:00:00+00:00'; event = $Event
    }
    if ($null -ne $Operation) {
        $record.operation_id = $Operation
        $record.settings = @{ kind = $Kind; model = $Model; profile_id = 'profile'; adapter = 'OpenAI' }
    }
    foreach ($key in $Fields.Keys) { $record[$key] = $Fields[$key] }
    ConvertTo-Json -InputObject $record -Compress -Depth 10
}

try {
    $first = Join-Path $directory 'companion-000.jsonl'
    $second = Join-Path $directory 'companion-001.jsonl'
    @(
        Record 'a' 1 'operation_started'
        Record 'a' 1 'turn_dispatched' @{ turn_id = 0 }
        Record 'a' 1 'turn_context' @{ user_interaction = $true }
        Record 'a' 1 'request_started' @{ request = 1; purpose = 'initial request'; estimated_input = 10 }
    ) | Set-Content -LiteralPath $first -Encoding UTF8
    @(
        Record 'a' 1 'request_finished' @{
            request = 1; purpose = 'initial request'; outcome = 'response'; estimated_input = 10; latency_ms = 20
            usage = @{ prompt_tokens = 20; completion_tokens = 3; cached_prompt_tokens = $null }
        }
        Record 'a' 1 'tool_finished' @{ tool = 'list_workshops'; error = $true; executed = $true; returned_tokens = 4; private_payload = 'do-not-include' }
        Record 'a' 1 'answer' @{ no_comment = $true }
        Record 'a' 1 'turn_committed'
        Record 'a' 1 'operation_finished' @{ outcome = 'completed'; latency_ms = 30; first_attempt_success = $true }
        Record 'b' 1 'operation_started'
        Record 'b' 1 'turn_context' @{ turn_source = 'startup_orientation' }
        Record 'b' $null 'cancellation_requested' @{ kind = 'turn'; turn_id = 9; cause = 'paused' }
        Record 'b' 1 'request_started' @{ request = 1; purpose = 'initial request' }
        Record 'b' 1 'request_finished' @{ request = 1; purpose = 'initial request'; outcome = 'cancelled'; usage = $null }
        Record 'b' 1 'turn_discarded' @{ turn_id = 9; reason = 'stale' }
        Record 'b' 1 'operation_finished' @{ outcome = 'discarded'; latency_ms = 2; requests = 2 }
        Record 'a' 2 'operation_started'
        Record 'a' 2 'turn_context' @{ turn_source = 'game_report'; user_interaction = $false }
        Record 'a' 2 'request_started' @{ request = 1; purpose = 'initial request' }
        Record 'a' 2 'request_finished' @{ request = 1; purpose = 'initial request'; outcome = 'response'; usage = @{ prompt_tokens = 5; completion_tokens = -1; cached_prompt_tokens = 0 } }
        Record 'a' 2 'turn_committed' @{ answer_suppressed = $true }
        Record 'a' 2 'operation_finished' @{ outcome = 'partial'; latency_ms = 40 }
        Record 'a' 3 'operation_started' @{} 'different-model'
        Record 'a' 3 'request_started' @{ request = 1; purpose = 'initial request' } 'different-model'
        Record 'a' 4 'request_finished' @{ request = 1; outcome = 'error'; error_category = 'rate_limit' }
        Record 'a' 5 'operation_started' @{} 'model' 'compaction'
        Record 'a' 5 'compaction_context' @{ history_tokens_before = 100; summary_tokens_before = 20 } 'model' 'compaction'
        Record 'a' 5 'request_started' @{ request = 1; purpose = 'compaction'; estimated_input = 4 } 'model' 'compaction'
        Record 'a' 5 'request_finished' @{ request = 1; purpose = 'compaction'; outcome = 'response'; estimated_input = 4; usage = @{ prompt_tokens = 8; completion_tokens = 2; cache_creation_tokens = 1 } } 'model' 'compaction'
        Record 'a' 5 'compaction_result' @{ history_tokens_after = 40; summary_tokens_after = 10; snapshot_bytes_after = 500 } 'model' 'compaction'
        Record 'a' 5 'compaction_applied' @{ compaction_id = 0 } 'model' 'compaction'
        Record 'a' 5 'operation_finished' @{ outcome = 'completed'; latency_ms = 5; requests = 1 } 'model' 'compaction'
        Record 'a' $null 'telemetry_loss' @{ lost_records = 2; capture_incomplete = $true }
        '{"partial_last_line":'
    ) | Set-Content -LiteralPath $second -Encoding UTF8

    $report = & $analyzer -Path @($first, $second, $first) -WarningVariable warnings
    Assert ($report.files.Count -eq 2) 'Duplicate input paths must not duplicate records.'
    Assert ($report.groups.Count -eq 4) 'Runs and effective settings must remain separate.'
    $a = $report.groups | Where-Object { $_.run_id -eq 'a' -and $_.settings.model -eq 'model' -and $_.settings.kind -eq 'turn' }
    Assert ($a.operations -eq 3) 'Rotated fragments must correlate into one operation.'
    Assert ($a.usage.prompt_tokens.reported_sum -eq 25) 'Reported usage must include all observed attempts.'
    Assert ($a.usage.completion_tokens.reported_sum -eq 3 -and $a.usage.completion_tokens.missing -eq 2) 'Negative and absent usage must remain missing.'
    Assert ($a.usage.cached_prompt_tokens.reported_sum -eq 0 -and $a.usage.cached_prompt_tokens.observations -eq 1) 'Reported zero cache tokens must differ from missing cache data.'
    $legacy = $a.turns_by_source | Where-Object source -EQ 'legacy_user_or_orientation'
    Assert ($legacy.attempts -eq 1 -and $legacy.visible -eq 1 -and $legacy.suppressed -eq 0) 'Legacy orientation cannot be guessed, and displayed NO_COMMENT is not suppressed.'
    $automatic = $a.turns_by_source | Where-Object source -EQ 'game_report'
    Assert ($automatic.suppressed_usage.prompt_tokens.reported_sum -eq 5) 'Suppressed usage must include a committed guard-limited turn.'
    Assert (($a.operation_details | Where-Object operation_id -EQ 2).usage.prompt_tokens.reported_sum -eq 5) 'Reported usage must also be available per turn.'
    Assert ($a.estimates_by_purpose[0].actual_to_estimated_ratio.median -eq 2) 'Estimator ratios must be actual divided by estimate.'
    Assert ($a.tools[0].failures[0].category -eq 'unknown') 'Opaque legacy tool errors must stay unknown.'
    $b = $report.groups | Where-Object run_id -EQ 'b'
    Assert ($b.operation_details[0].cancellation_cause -eq 'paused') 'Cancellation must correlate by run and dispatched turn ID.'
    Assert ($b.incomplete_operations -eq 1 -and $b.operation_details[0].boundaries_complete) 'Missing request pairs must be detected from terminal counts.'
    Assert ($b.usage.prompt_tokens.reported_sum -eq $null) 'Unreported usage must not become zero.'
    Assert ($a.incomplete_operations -eq 1 -and $a.incomplete_requests -eq 1) 'Orphan request/operation boundaries must be flagged.'
    Assert ($report.capture_incomplete -and $report.issues.Count -eq 1 -and $warnings.Count -eq 1) 'Loss and partial lines must be surfaced.'
    Assert (($report | ConvertTo-Json -Depth 30) -notmatch 'do-not-include') 'Analyzer output must exclude payloads.'
    $compaction = ($report.groups | Where-Object { $_.settings.kind -eq 'compaction' }).compactions[0]
    Assert ($compaction.applied -and $compaction.history_tokens_before -eq 100 -and $compaction.history_tokens_after -eq 40) 'Compaction measurements must distinguish results from application.'
    Assert ($compaction.usage.cache_creation_tokens.reported_sum -eq 1 -and $null -eq $compaction.usage.cached_prompt_tokens.reported_sum) 'Available compaction cache counters must not imply missing counters.'

    $filtered = & $analyzer -Path @($first, $second) -View operations -RunId a -Source game_report -Suppressed true -MinLatencyMs 35 -WarningAction SilentlyContinue
    Assert ($filtered.items.Count -eq 1 -and $filtered.items[0].operation_id -eq 2 -and $filtered.items[0].usage.prompt_tokens.reported_sum -eq 5) 'Filters must apply before operation projections and usage aggregation.'
    Assert ($filtered.capture_incomplete -and $filtered.issue_count -eq 1 -and $filtered.lost_records -eq 2 -and $filtered.scope.all_operations -eq 6) 'Narrowing must not hide global capture gaps or record-loss evidence.'
    $overview = & $analyzer -Path @($first, $second) -View overview -RunId a -Source game_report -WarningAction SilentlyContinue
    Assert ($overview.items.Count -eq 1 -and $overview.items[0].usage.prompt_tokens.reported_sum -eq 5 -and $overview.items[0].settings_id -eq $filtered.items[0].settings_id) 'Overview aggregates must use selected operations and stable full-settings identities.'
    $ranked = & $analyzer -Path @($first, $second) -View operations -WarningAction SilentlyContinue
    Assert ($ranked.items[0].operation_id -eq 2 -and $null -eq $ranked.items[-1].latency_ms) 'Latency ranking must place observed slow operations first and unknown latency last.'
    $tools = & $analyzer -Path @($first, $second) -View tools -RunId a -WarningAction SilentlyContinue
    Assert ($tools.items.Count -eq 1 -and $tools.items[0].tool -eq 'list_workshops' -and $tools.items[0].errors -eq 1) 'Tool projections must preserve error counts without raw payloads.'
    $issues = & $analyzer -Path @($first, $second) -View issues -Source absent -WarningAction SilentlyContinue
    Assert ($issues.items.Count -eq 2 -and $issues.scope.matching_operations -eq 0) 'Issues projection must include global loss and malformed records even for an empty filter.'

    $json = & $analyzer -Path $first -AsJson | ConvertFrom-Json
    Assert ($json.capture_incomplete -and $json.groups[0].incomplete_requests -eq 1) 'Started but unfinished requests must not score as completed.'

    $unicode = Join-Path $directory 'companion-unicode.jsonl'
    try {
        [IO.File]::WriteAllText($unicode, (Record 'unicode' $null 'process_started') + "`n", [Text.Encoding]::Unicode)
        $report = & $analyzer -Path $unicode
        Assert ($report.records -eq 1 -and !$report.capture_incomplete) 'BOM-detected UTF-16 records must retain their newline boundary.'
    } finally {
        [IO.File]::Delete($unicode)
    }

    $live = Join-Path $directory 'companion-live.jsonl'
    $writer = [IO.File]::Open($live, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write,
        ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try {
        $text = (Record 'live' $null 'process_started') + "`n" + (Record 'live' $null 'process_stopping')
        $bytes = [Text.Encoding]::UTF8.GetBytes($text)
        $writer.Write($bytes, 0, $bytes.Length)
        $writer.Flush()
        $report = & $analyzer -Path $live -WarningAction SilentlyContinue
        Assert ($report.records -eq 1 -and $report.capture_incomplete -and $report.issues[0].category -eq 'incomplete_final_line') 'A valid but unterminated line may be in progress and must not be counted.'

        $bytes = [Text.Encoding]::UTF8.GetBytes("`n")
        $writer.Write($bytes, 0, $bytes.Length)
        $writer.Flush()
        $report = & $analyzer -Path $live
        Assert ($report.records -eq 2 -and !$report.capture_incomplete) 'A completed line must be included on the next snapshot while the writer remains open.'

        $bytes = [Text.Encoding]::UTF8.GetBytes('{"partial":')
        $writer.Write($bytes, 0, $bytes.Length)
        $writer.Flush()
        $report = & $analyzer -Path $live -WarningAction SilentlyContinue
        Assert ($report.records -eq 2 -and $report.issues[0].category -eq 'incomplete_final_line') 'A partial final JSON record must be reported without parsing it.'
        $bytes = [Text.Encoding]::UTF8.GetBytes("`n")
        $writer.Write($bytes, 0, $bytes.Length)
        $writer.Flush()
        $report = & $analyzer -Path $live -WarningAction SilentlyContinue
        Assert ($report.issues[0].category -eq 'malformed_json') 'A newline-terminated malformed record must remain a malformed JSON issue.'
    } finally {
        $writer.Dispose()
        [IO.File]::Delete($live)
    }
    Write-Output 'Telemetry analyzer regression tests passed.'
}
finally {
    [IO.File]::Delete($first)
    [IO.File]::Delete($second)
    [IO.Directory]::Delete($directory)
}
