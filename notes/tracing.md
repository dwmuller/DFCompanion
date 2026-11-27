# Tracing program activity

Debugging Rust programs in VSCode is hard, especially multi-threaded ones. The
currently available debugger is poor, and network operations time out frequently
while paused in the debugger. So diagnosing problems has to rely heavily on
tracing and logging, like a "real" network service.

DFCompanion uses the `tracing` crate, which is widely popular and maintained by
the developers of the also-popular `tokio` async library, which has essentially
replaced the now-deprecated standard `asyn` crate. `tracing` is compatible with
clients that use the standard `log` crate, and is also used directly by many
crates.

## Log level order

`tracing` uses the now-standard log levels which derive from conventions in UC
Berkeley's `syslog`, part of the Sendmail project, in the early 1980s. (`syslog`
defined eight levels.) Since they represent a precedence order which I have
trouble remembering, here they are for reference:

1. TRACE
2. DEBUG
3. INFO
4. WARN 
5. ERROR
6. FATAL

## Guidelines for Choosing Log Levels in a Networked Service

### Core Decision Tree

```
Is the process about to die or in an unrecoverable state?
├── Yes → FATAL
└── No
    └── Did the operation fail and the caller cannot proceed?
        ├── Yes → ERROR
        └── No
            └── Did something unexpected happen that the system absorbed?
                ├── Yes → WARN
                └── No
                    └── Is this a significant business or lifecycle event?
                        ├── Yes → INFO
                        └── No
                            └── Is this useful for diagnosing a specific bug?
                                ├── Yes → DEBUG
                                └── No
                                    └── Is this per-iteration/per-byte detail
                                        (loop body, packet header, state
                                        machine transition)?
                                        ├── Yes → TRACE
                                        └── No → don't log   
```

### Scenario Table

| Scenario | Level | Rationale |
|---|---|---|
| Service started / config loaded | INFO | Lifecycle milestone |
| HTTP request or DFHack report completed successfully | INFO | Audit trail for network activity |
| Fortress loaded, chat restored, or companion turn completed | INFO | Significant Dwarf Fortress lifecycle or gameplay event |
| AI provider timeout, **retry succeeded** | WARN | Degraded but recovered |
| History compaction or snapshot soft limit crossed | WARN | Pre-failure signal that context or persistence may become constrained |
| Plugin session mismatch or stale fortress report detected | WARN | Unexpected state absorbed by resynchronization |
| AI provider returned an error after retries or a turn failed | ERROR | Processing failed and the player cannot proceed |
| DFHack plugin or HTTP API request hit an unhandled exception | ERROR | Bug that needs investigation |
| Localhost listener cannot bind or required startup state is unavailable | FATAL | The companion cannot provide its network service |
| Internal queue state or cache/restore decision | DEBUG | Dev-time detail only |
| Chat event dispatch or worker loop iteration | TRACE | Per-event/per-iteration detail |

### Key Principles for Networked Services

1. **Match HTTP semantics.** 2xx → INFO/DEBUG, 4xx (client error) → INFO or WARN
   (not ERROR), 5xx → ERROR. Logging a 404 as ERROR floods the alert channel
   with expected behavior.
2. **Retries that succeed are WARN, not ERROR.** In distributed systems
   transient blips are normal. If the system recovered, the caller got their
   answer, and no human action is needed, it's WARN at most.
3. **ERROR = "someone should look at this."** If an ERROR doesn't trigger an
   alert or ticket, it's probably mislabeled. Conversely, don't use ERROR for
   conditions that are part of normal flow (validation failures, missing
   optional resources).
4. **FATAL = the process is dying or in an unrecoverable state.** Reserve it
   for: missing required config at startup, database completely unreachable with
   no failover, crash-loop conditions. It should page the on-call team
   immediately.
5. **Be consistent across services.** A timeout that's ERROR in one service and
   INFO in another breaks triage. Codify the definitions in a shared team
   document.
6. **Production defaults:** Run at **INFO** (or WARN for very high-volume
   services). Keep DEBUG/TRACE off by default but make levels **dynamically
   adjustable at runtime** so you can increase verbosity during incidents
   without a restart.
7. **Include correlation context.** Every log should carry a `trace_id` /
   `request_id` so you can follow a request across service boundaries. Without
   this, log levels are much less useful for distributed debugging.
8. **Alert on ERROR and sustained WARN spikes**, not on INFO volume. If your
   paging system fires on the same signal your dashboards use, you'll either
   under-alert or drown in noise.

