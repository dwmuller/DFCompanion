<#
.SYNOPSIS
Summarizes metadata-only Companion JSONL captures without inferring missing usage.
.DESCRIPTION
Reads files, wildcard paths, or directories (companion-*.jsonl). Correlates rotated
fragments by run_id and operation_id and separates runs, executables and full
effective settings. Each file is read through a shared, length-bounded snapshot so
active writers can continue; an unterminated final line is skipped and reported. Returned
objects can be filtered in PowerShell; -AsJson produces JSON. Loss markers,
malformed records and missing operation/request boundaries make the capture
incomplete. Terminal outcomes are observations, not proof of completeness.
The default full report preserves script compatibility. -View selects compact
sections; optional run/source/outcome/suppression/minimum-latency filters apply
before aggregation. Capture issues and losses always cover all supplied files.
.EXAMPLE
.\tools\analyze-telemetry.ps1 -Path "$env:LOCALAPPDATA\DFCompanion\DFCompanion\data\telemetry" -AsJson
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string[]]$Path,
    [switch]$AsJson,
    [ValidateSet('full', 'overview', 'operations', 'tools', 'requests', 'compactions', 'issues')]
    [string]$View = 'full',
    [string]$RunId,
    [Alias('Source')][string]$FilterSource,
    [string]$Outcome,
    [Alias('Suppressed')][ValidateSet('true', 'false', 'unknown')][string]$FilterSuppressed,
    [ValidateRange(0, [long]::MaxValue)][long]$MinLatencyMs = 0,
    [ValidateSet('latency_ms', 'requests', 'tools', 'operation_id')]
    [string]$SortBy = 'latency_ms'
)

$ErrorActionPreference = 'Stop'

function Get-Distribution($Values) {
    $sorted = @($Values | Where-Object { $null -ne $_ } | Sort-Object)
    if (!$sorted.Count) {
        return [pscustomobject]@{ samples = 0; min = $null; median = $null; p95 = $null; max = $null }
    }
    $middle = [int][Math]::Floor($sorted.Count / 2)
    $median = $sorted[$middle]
    if ($sorted.Count % 2 -eq 0) { $median = ($sorted[$middle - 1] + $median) / 2 }
    [pscustomobject]@{
        samples = $sorted.Count
        min = $sorted[0]
        median = $median
        p95 = $sorted[[int][Math]::Ceiling($sorted.Count * 0.95) - 1]
        max = $sorted[-1]
    }
}

function Get-Counts($Values) {
    @($Values | ForEach-Object {
        if ($null -eq $_ -or "$_" -eq '') { 'unknown' } else { "$_" }
    } | Group-Object -CaseSensitive | Sort-Object Name | ForEach-Object {
        [pscustomobject]@{ category = $_.Name; count = $_.Count }
    })
}

function Get-Usage($Requests) {
    $summary = [ordered]@{}
    foreach ($field in @('prompt_tokens', 'completion_tokens', 'cached_prompt_tokens',
            'cache_creation_tokens', 'reasoning_tokens', 'total_reported')) {
        $values = @($Requests | ForEach-Object {
            $value = $_.usage.$field
            if ($null -ne $value -and $value -is [ValueType] -and $value -isnot [bool] -and $value -ge 0) {
                [double]$value
            }
        })
        $summary[$field] = [pscustomobject]@{
            reported_sum = if ($values.Count) { ($values | Measure-Object -Sum).Sum } else { $null }
            observations = $values.Count
            missing = @($Requests).Count - $values.Count
        }
    }
    [pscustomobject]$summary
}

function Get-Key($Values) {
    ConvertTo-Json -InputObject @($Values) -Compress -Depth 10
}

$files = @($Path | ForEach-Object {
    foreach ($item in Get-Item -Path $_) {
        if ($item.PSIsContainer) { Get-ChildItem -LiteralPath $item.FullName -Filter 'companion-*.jsonl' -File }
        else { $item }
    }
} | Sort-Object FullName -Unique)
if (!$files.Count) { throw 'No Companion telemetry files matched the supplied paths.' }

$issues = [Collections.Generic.List[object]]::new()
$records = [Collections.Generic.List[object]]::new()
foreach ($file in $files) {
    $lineNumber = 0
    $snapshot = [IO.MemoryStream]::new()
    try {
        $stream = [IO.File]::Open($file.FullName, [IO.FileMode]::Open, [IO.FileAccess]::Read,
            ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
        try {
            $remaining = $stream.Length
            $buffer = [byte[]]::new(65536)
            while ($remaining -gt 0) {
                $count = [int][Math]::Min($buffer.Length, $remaining)
                $read = $stream.Read($buffer, 0, $count)
                if ($read -eq 0) { throw "Telemetry file was truncated during snapshot: $($file.FullName)" }
                $snapshot.Write($buffer, 0, $read)
                $remaining -= $read
            }
        } finally {
            $stream.Dispose()
        }
        $snapshot.Position = 0
        $decoder = [IO.StreamReader]::new($snapshot, $true)
        try {
            $text = $decoder.ReadToEnd()
        } finally {
            $decoder.Dispose()
        }
        $unterminated = $text.Length -gt 0 -and !$text.EndsWith("`n") -and !$text.EndsWith("`r")
        $reader = [IO.StringReader]::new($text)
        try {
            while ($null -ne ($line = $reader.ReadLine())) {
                $lineNumber++
                if ($unterminated -and $reader.Peek() -eq -1) {
                    $issues.Add([pscustomobject]@{ file = $file.FullName; line = $lineNumber; category = 'incomplete_final_line' })
                    Write-Warning "$($file.FullName):${lineNumber}: unterminated final line skipped; capture is incomplete."
                    break
                }
                if ([string]::IsNullOrWhiteSpace($line)) { continue }
                try { $record = ConvertFrom-Json -InputObject $line }
                catch {
                    $issues.Add([pscustomobject]@{ file = $file.FullName; line = $lineNumber; category = 'malformed_json' })
                    Write-Warning "$($file.FullName):${lineNumber}: malformed JSON; capture is incomplete."
                    continue
                }
                if ($record -isnot [pscustomobject] -or
                    $record.run_id -isnot [string] -or !$record.run_id -or
                    $record.event -isnot [string] -or !$record.event -or $record.schema_version -ne 1) {
                    $issues.Add([pscustomobject]@{ file = $file.FullName; line = $lineNumber; category = 'unsupported_or_missing_metadata' })
                    Write-Warning "$($file.FullName):${lineNumber}: unsupported schema or missing metadata; record skipped."
                    continue
                }
                $records.Add($record)
            }
        } finally {
            $reader.Dispose()
        }
    } finally {
        $snapshot.Dispose()
    }
}

$causes = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
foreach ($record in $records | Where-Object event -EQ 'cancellation_requested') {
    $id = if ($record.kind -eq 'turn') { $record.turn_id } else { $record.compaction_id }
    if ($null -ne $id -and $record.cause) {
        $key = Get-Key @($record.run_id, $record.kind, $id)
        if (!$causes.ContainsKey($key)) { $causes[$key] = $record.cause }
    }
}

$operations = @($records | Where-Object { $null -ne $_.operation_id } |
    Group-Object -CaseSensitive -Property { Get-Key @($_.run_id, $_.operation_id) } |
    ForEach-Object {
        $events = @($_.Group)
        $identity = $events | Where-Object { $null -ne $_.settings } | Select-Object -First 1
        $settings = [ordered]@{}
        if ($identity) {
            foreach ($property in $identity.settings.PSObject.Properties | Sort-Object Name) {
                $settings[$property.Name] = $property.Value
            }
        }
        $operationStarts = @($events | Where-Object event -EQ 'operation_started')
        $operationEnds = @($events | Where-Object event -EQ 'operation_finished')
        $boundariesComplete = $operationStarts.Count -eq 1 -and $operationEnds.Count -eq 1
        $end = $events | Where-Object event -EQ 'operation_finished' | Select-Object -Last 1
        $context = $events | Where-Object event -EQ 'turn_context' | Select-Object -Last 1
        $commit = $events | Where-Object event -EQ 'turn_committed' | Select-Object -Last 1
        $answer = $events | Where-Object event -EQ 'answer' | Select-Object -Last 1
        $sourceRecord = $events | Where-Object turn_source | Select-Object -First 1
        $source = if ($sourceRecord) { $sourceRecord.turn_source }
            elseif ($settings.kind -eq 'compaction') { 'compaction' }
            elseif ($context.user_interaction -eq $true) { 'legacy_user_or_orientation' }
            elseif ($context.user_interaction -eq $false) { 'legacy_automatic' }
            else { 'unknown' }
        $suppressed = $null
        if ($commit) {
            if ($null -ne $commit.answer_suppressed) { $suppressed = $commit.answer_suppressed }
            elseif ($null -ne $context.user_interaction -and $null -ne $answer.no_comment) {
                $suppressed = !$context.user_interaction -and $answer.no_comment
            }
        }
        $dispatch = $events | Where-Object {
            $_.event -in @('turn_dispatched', 'compaction_dispatched',
                'turn_committed', 'turn_discarded', 'turn_rejected',
                'compaction_applied', 'compaction_discarded', 'compaction_rejected')
        } |
            Select-Object -First 1
        $id = if ($settings.kind -eq 'turn') { $dispatch.turn_id } else { $dispatch.compaction_id }
        $causeKey = Get-Key @($events[0].run_id, $settings.kind, $id)
        $cause = if ($causes.ContainsKey($causeKey)) { $causes[$causeKey] } else { 'unknown' }
        $requests = @($events | Where-Object event -EQ 'request_finished')
        foreach ($request in $requests) {
            if (!$request.purpose) {
                $requestStart = $events | Where-Object {
                    $_.event -eq 'request_started' -and $_.request -eq $request.request
                } | Select-Object -First 1
                $purpose = if ($requestStart.purpose) { $requestStart.purpose } else { 'unknown' }
                $request | Add-Member -NotePropertyName purpose -NotePropertyValue $purpose -Force
            }
        }
        $countsMatch = $true
        foreach ($pair in @(
            @('requests', 'request_started'), @('requests', 'request_finished'),
            @('tool_responses', 'tool_finished'), @('guard_hits', 'guard'), @('recoveries', 'recovery')
        )) {
            if ($null -ne $end.($pair[0]) -and
                $end.($pair[0]) -ne @($events | Where-Object event -EQ $pair[1]).Count) {
                $countsMatch = $false
            }
        }
        [pscustomobject]@{
            run_id = $events[0].run_id
            operation_id = $events[0].operation_id
            executable_path = $events[0].executable_path
            executable_mtime_utc = $events[0].executable_mtime_utc
            settings = [pscustomobject]$settings
            source = $source
            outcome = if ($end) { $end.outcome } else { 'incomplete' }
            boundaries_complete = $boundariesComplete
            records_complete = $boundariesComplete -and $countsMatch
            committed = [bool]$commit
            suppressed = $suppressed
            cancellation_cause = $cause
            latency_ms = $end.latency_ms
            first_attempt_success = $end.first_attempt_success
            notes_changed = $commit.notes_changed
            request_count = @($events | Where-Object event -EQ 'request_started').Count
            tool_count = @($events | Where-Object event -EQ 'tool_finished').Count
            events = $events
            requests = $requests
        }
    })

function Get-Groups($Operations) {
@($Operations | Group-Object -CaseSensitive -Property {
    Get-Key @($_.run_id, $_.settings)
} | ForEach-Object {
    $ops = @($_.Group)
    $events = @($ops | ForEach-Object events)
    $requests = @($ops | ForEach-Object requests)
    $starts = @($events | Where-Object event -EQ 'request_started')
    $tools = @($events | Where-Object event -EQ 'tool_finished')
    $requestBoundaries = @($events | Where-Object { $_.event -in @('request_started', 'request_finished') } |
        Group-Object -CaseSensitive -Property { Get-Key @($_.operation_id, $_.request) })
    $incompleteRequests = @($requestBoundaries | Where-Object {
        @($_.Group | Where-Object event -EQ 'request_started').Count -ne 1 -or
        @($_.Group | Where-Object event -EQ 'request_finished').Count -ne 1
    }).Count
    $turns = @($ops | Where-Object { $_.settings.kind -eq 'turn' })
    [pscustomobject]@{
        run_id = $ops[0].run_id
        executable_path = $ops[0].executable_path
        executable_mtime_utc = $ops[0].executable_mtime_utc
        settings = $ops[0].settings
        operations = $ops.Count
        incomplete_operations = @($ops | Where-Object { !$_.records_complete }).Count
        outcomes = @(Get-Counts @($ops | ForEach-Object outcome))
        first_attempt_success = @($ops | Where-Object { $_.records_complete -and $_.first_attempt_success -eq $true }).Count
        success_after_recovery = @($ops | Where-Object {
            $_.records_complete -and $_.outcome -eq 'completed' -and
            @($_.events | Where-Object event -EQ 'recovery').Count -gt 0
        }).Count
        requests_started = $starts.Count
        requests_finished = $requests.Count
        incomplete_requests = $incompleteRequests
        usage = Get-Usage $requests
        request_outcomes = @(Get-Counts @($requests | ForEach-Object outcome))
        request_failures = @(Get-Counts @($requests | Where-Object outcome -EQ 'error' | ForEach-Object error_category))
        request_stops = @(Get-Counts @($requests | Where-Object outcome -EQ 'response' | ForEach-Object stop))
        request_latency_ms = Get-Distribution @($requests | ForEach-Object latency_ms)
        turns_by_source = @($turns | Group-Object -CaseSensitive source | ForEach-Object {
            $sourceOps = @($_.Group)
            $suppressedOps = @($sourceOps | Where-Object { $_.suppressed -eq $true })
            [pscustomobject]@{
                source = $_.Name
                attempts = $sourceOps.Count
                committed = @($sourceOps | Where-Object committed).Count
                suppressed = $suppressedOps.Count
                visible = @($sourceOps | Where-Object { $_.suppressed -eq $false }).Count
                visibility_unknown = @($sourceOps | Where-Object { $null -eq $_.suppressed }).Count
                outcomes = @(Get-Counts @($sourceOps | ForEach-Object outcome))
                usage = Get-Usage @($sourceOps | ForEach-Object requests)
                suppressed_usage = Get-Usage @($suppressedOps | ForEach-Object requests)
                latency_ms = Get-Distribution @($sourceOps | ForEach-Object latency_ms)
            }
        })
        estimates_by_purpose = @($requests | Group-Object -CaseSensitive purpose | ForEach-Object {
            $ratios = @($_.Group | Where-Object {
                $_.estimated_input -gt 0 -and $null -ne $_.usage.prompt_tokens -and $_.usage.prompt_tokens -ge 0
            } | ForEach-Object { $_.usage.prompt_tokens / $_.estimated_input })
            [pscustomobject]@{ purpose = $_.Name; actual_to_estimated_ratio = Get-Distribution $ratios }
        })
        tools = @($tools | Group-Object -CaseSensitive tool | ForEach-Object {
            $calls = @($_.Group)
            [pscustomobject]@{
                tool = $_.Name
                calls = $calls.Count
                executed = @($calls | Where-Object executed).Count
                errors = @($calls | Where-Object error).Count
                omitted = @($calls | Where-Object omitted).Count
                failures = @(Get-Counts @($calls | Where-Object error | ForEach-Object error_category))
                returned_tokens = ($calls | Measure-Object returned_tokens -Sum).Sum
                attempted_tokens = Get-Distribution @($calls | ForEach-Object attempted_tokens)
                latency_ms = Get-Distribution @($calls | ForEach-Object latency_ms)
            }
        })
        guards = @(Get-Counts @($events | Where-Object event -EQ 'guard' | ForEach-Object reason))
        recoveries = @(Get-Counts @($events | Where-Object event -EQ 'recovery' | ForEach-Object reason))
        cancellations = @(Get-Counts @($ops | Where-Object { $_.outcome -in @('cancelled', 'discarded') } | ForEach-Object cancellation_cause))
        compactions = @($ops | Where-Object { $_.settings.kind -eq 'compaction' } | ForEach-Object {
            $before = $_.events | Where-Object event -EQ 'compaction_context' | Select-Object -First 1
            $after = $_.events | Where-Object event -EQ 'compaction_result' | Select-Object -Last 1
            [pscustomobject]@{
                operation_id = $_.operation_id
                outcome = $_.outcome
                applied = [bool]($_.events | Where-Object event -EQ 'compaction_applied')
                history_tokens_before = $before.history_tokens_before
                history_tokens_after = $after.history_tokens_after
                summary_tokens_before = $before.summary_tokens_before
                summary_tokens_after = $after.summary_tokens_after
                snapshot_bytes_after = $after.snapshot_bytes_after
                usage = Get-Usage $_.requests
            }
        })
        operation_details = @($ops | Select-Object operation_id, source, outcome, boundaries_complete, records_complete,
            committed, suppressed, cancellation_cause, latency_ms,
            @{ Name = 'usage'; Expression = { Get-Usage $_.requests } })
    }
})
}

$groups = @(Get-Groups $operations)
$incomplete = $issues.Count -gt 0 -or
    @($records | Where-Object event -EQ 'telemetry_loss').Count -gt 0 -or
    @($groups | Where-Object { $_.incomplete_operations -gt 0 -or $_.incomplete_requests -gt 0 }).Count -gt 0
$allOperationCount = $operations.Count
if ($RunId -or $FilterSource -or $Outcome -or $FilterSuppressed -or $MinLatencyMs -gt 0) {
    $operations = @($operations | Where-Object {
        (!$RunId -or $_.run_id -ceq $RunId) -and
        (!$FilterSource -or $_.source -ceq $FilterSource) -and
        (!$Outcome -or $_.outcome -ceq $Outcome) -and
        (!$FilterSuppressed -or
            ($FilterSuppressed -eq 'unknown' -and $null -eq $_.suppressed) -or
            ($FilterSuppressed -eq 'true' -and $_.suppressed -eq $true) -or
            ($FilterSuppressed -eq 'false' -and $_.suppressed -eq $false)) -and
        ($MinLatencyMs -eq 0 -or ($null -ne $_.latency_ms -and $_.latency_ms -ge $MinLatencyMs))
    })
    $groups = @(Get-Groups $operations)
}
$report = [pscustomobject]@{
    files = @($files | ForEach-Object FullName)
    records = $records.Count
    capture_incomplete = $incomplete
    issues = @($issues.ToArray())
    losses = @($records | Where-Object event -EQ 'telemetry_loss' |
        Select-Object run_id, lost_records, capture_incomplete)
    groups = $groups
    limitations = @(
        'Legacy user-interaction turns may be player requests or orientation; never infer orientation from operation order.',
        'Usage totals are sums of observed nonnegative counters, with missing observations explicit. Unfinished requests may have unreported provider usage.',
        'Cache counters are not inferred from absent data. No monetary costs or causal cache effects are calculated.',
        'Tool result tokens describe the returned payload, not provider billing or tokenizer ground truth.',
        'Each file is a snapshot of bytes present at open; later or buffered records may be absent, and snapshots of multiple files are not simultaneous.',
        'No detected gaps is not proof that earlier operations or rotated files are present.',
        'Latency distributions include every observed terminal outcome, including failures and cancellations; inspect operation_details for censored/incomplete work.'
    )
}
if ($View -ne 'full') {
    function Get-SettingsId($Settings) {
        $bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-Json -InputObject $Settings -Compress -Depth 10))
        [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
    }
    $rows = @(
        switch ($View) {
            'overview' {
                foreach ($group in $groups) {
                    [pscustomobject]@{
                        run_id = $group.run_id; executable_path = $group.executable_path
                        executable_mtime_utc = $group.executable_mtime_utc
                        settings_id = Get-SettingsId $group.settings; settings = $group.settings
                        operations = $group.operations; incomplete_operations = $group.incomplete_operations
                        incomplete_requests = $group.incomplete_requests; outcomes = $group.outcomes
                        requests = $group.requests_started; usage = $group.usage
                        request_latency_ms = $group.request_latency_ms
                        estimates_by_purpose = $group.estimates_by_purpose
                        guards = $group.guards; recoveries = $group.recoveries
                        first_attempt_success = $group.first_attempt_success
                        success_after_recovery = $group.success_after_recovery
                        sources = @($group.turns_by_source | Select-Object source, attempts, committed,
                            suppressed, visible, visibility_unknown)
                    }
                }
            }
            'operations' {
                $property = @{ requests = 'request_count'; tools = 'tool_count'; latency_ms = 'latency_ms'; operation_id = 'operation_id' }[$SortBy]
                foreach ($op in $operations | Sort-Object @{ Expression = $property; Descending = $true }, run_id, operation_id) {
                    [pscustomobject]@{
                        run_id = $op.run_id
                        settings_id = Get-SettingsId $op.settings; operation_id = $op.operation_id
                        source = $op.source; outcome = $op.outcome; records_complete = $op.records_complete
                        committed = $op.committed; suppressed = $op.suppressed; notes_changed = $op.notes_changed
                        cancellation_cause = $op.cancellation_cause; latency_ms = $op.latency_ms
                        requests = $op.request_count; tools = $op.tool_count
                        usage = Get-Usage $op.requests
                        inspection_instance_id = ($op.events | Where-Object inspection_instance_id | Select-Object -First 1).inspection_instance_id
                    }
                }
            }
            'requests' {
                foreach ($op in $operations | Sort-Object run_id, operation_id) {
                    foreach ($request in $op.requests | Sort-Object request) {
                        [pscustomobject]@{
                            run_id = $op.run_id; operation_id = $op.operation_id
                            settings_id = Get-SettingsId $op.settings
                            request = $request.request; purpose = $request.purpose
                            outcome = $request.outcome; error_category = $request.error_category
                            latency_ms = $request.latency_ms; estimated_input = $request.estimated_input
                            stop = $request.stop; usage = Get-Usage @($request)
                        }
                    }
                }
            }
            { $_ -in @('tools', 'compactions') } {
                foreach ($group in $groups) {
                    foreach ($item in $group.$View | Sort-Object tool, operation_id) {
                        $row = [ordered]@{ run_id = $group.run_id; executable_path = $group.executable_path
                            settings_id = Get-SettingsId $group.settings }
                        foreach ($property in $item.PSObject.Properties) { $row[$property.Name] = $property.Value }
                        [pscustomobject]$row
                    }
                }
            }
            'issues' {
                $report.issues
                $report.losses | Select-Object @{ Name = 'category'; Expression = { 'telemetry_loss' } }, run_id, lost_records, capture_incomplete
            }
        }
    )
    $report = [pscustomobject]@{
        section = $View; observed_at_utc = [datetime]::UtcNow.ToString('o')
        files = $report.files; records = $report.records; capture_incomplete = $incomplete
        scope = @{
            run_id = $RunId; source = $FilterSource; outcome = $Outcome; suppressed = $FilterSuppressed
            min_latency_ms = $MinLatencyMs; sort_by = $SortBy
            all_operations = $allOperationCount; matching_operations = $operations.Count
            aggregates = 'Selected operations, separated by run/build/full settings. Issues/losses cover all selected files regardless of filters.'
        }
        issue_count = $report.issues.Count; loss_marker_count = $report.losses.Count
        issues_by_category = @(Get-Counts @($report.issues | ForEach-Object category))
        lost_records = if ($report.losses.Count) { ($report.losses | Measure-Object lost_records -Sum).Sum } else { 0 }
        items = $rows
        limitations = @(
            'Missing usage/costs/cache data remain unknown; only nonnegative observed counters are summed.',
            'Live file snapshots may change between pages, and multiple files are not simultaneous. No detected gaps is not proof of full retention.',
            'Use section=issues for global malformed/loss details; request counts include starts and requests view includes only observed finishes.',
            'Legacy source labels and cancelled/incomplete latency samples do not imply completed or visible answers.'
        )
    }
}
if ($AsJson) { ConvertTo-Json -InputObject $report -Depth 30 }
else { $report }
