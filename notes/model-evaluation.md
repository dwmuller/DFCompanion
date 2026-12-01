# Companion model evaluation

## Purpose

Broaden Companion testing before tuning application limits around one model's
reasoning habits. Keep direct DeepSeek `deepseek-flash` as a regression baseline,
not the sole driver of testing. Evaluate both answer quality and the practicality
of sustained interactive play.

This concerns the Companion, not the independent Knowledge Researcher. Dynamic
model selection for game-report processing remains a later goal; manual model
comparisons should establish which roles different models can handle first.

## Initial trial matrix

These are candidates, not validated recommendations. OpenRouter model IDs,
capabilities, pricing and availability were checked on 2026-11-30; recheck the
[model catalog](https://openrouter.ai/api/v1/models) before trials or publishing
setup recommendations.

| Role | Model | What to learn |
|---|---|---|
| Regression baseline | Direct DeepSeek `deepseek-flash` | Preserve comparisons with existing live experience and telemetry. |
| First everyday alternative | OpenRouter `anthropic/claude-haiku-5.5` | Test interactive tool use with reasoning disabled where supported, rather than assuming long deliberation is necessary. |
| Occasional quality reference | OpenRouter `anthropic/claude-sonnet-5.5` | Use difficult questions to help separate model limitations from missing tools or application problems. |
| Free-model candidate | OpenRouter `nvidia/nemotron-3.5-lightning:free` | Establish whether zero-token-cost inference can provide useful and dependable gameplay assistance. |

Start with Haiku alongside DeepSeek, then introduce the free candidate before
substantial limit tuning. The catalog advertises tool support for these
OpenRouter candidates, but that does not establish correct multi-round behavior
through our `genai` integration. Verify reasoning controls are actually honored.
Use explicit model IDs rather than an automatic free-model router when measuring
differences; record provider routing changes or fallbacks when observable.

Model references:

- [Claude Haiku 5.5](https://openrouter.ai/anthropic/claude-haiku-5.5)
- [Claude Sonnet 5.5](https://openrouter.ai/anthropic/claude-sonnet-5.5)
- [Nemotron 3.5 Lightning](https://openrouter.ai/nvidia/nemotron-3.5-lightning:free);
  verify the exact `:free` variant in the catalog, since model pages can describe
  the paid variant.

## Comparison method

- Compare similar questions with application limits, Persona, notes and history
  held as consistent as practical. A paused fortress can help stabilize game
  evidence; do not treat trials with materially different tool results as paired
  comparisons. Preserved fortress fixtures are not a prerequisite.
- Change model selection separately from context/output limits. Treat reasoning
  off, low and default as distinct configurations rather than interchangeable
  settings.
- Include routine report summaries, knowledge-backed mechanics questions,
  multi-step fortress investigations, note/correction recall and appropriate
  automatic silence. A model adequate for report triage may not suffice for
  unrestricted questions.
- Judge time to a useful committed answer, including retries, not merely first
  response time. Track provider rounds, repeated or unnecessary tool calls,
  output exhaustion, omitted results, partial answers and outright failures.
- Review correct tool selection/arguments, evidence-grounded answers, respect for
  notes and corrections, acknowledgment of unknowns, and appropriate knowledge
  searches. A quick but invented answer is not an improvement.
- Tag observations with model/profile, reasoning configuration and source
  fingerprint. Analyze initial/tool rounds separately from reasoning-off
  finalization and recovery; their estimate errors can differ substantially.
- Keep routine telemetry metadata-only. Any future captured-tool replay dataset
  is a separate, deliberate payload-capture feature.

## Free models and onboarding

Test free candidates before designing a setup wizard around them. Capability,
capacity, availability and provider data policies all matter; "free to try" is
not necessarily "practical for sustained play."

The [OpenRouter limits documentation](https://openrouter.ai/docs/api/reference/limits)
checked on 2026-11-30 lists 20 requests/minute and 50 requests/day for free
variants below the credit-purchase threshold, or 1,000 requests/day after $10
in cumulative credit purchases. Recheck the current rules and account-specific
limits before presenting these numbers to users.

Quotas apply to provider requests, not player turns. The first telemetry sample
used 15 requests across three turns: at that workload, a 50-request daily
allowance would cover roughly ten turns before retries or other requests.
Automatic Companion turns and any KR use of a shared allowance would also
consume capacity.

A future wizard should:

- Distinguish free-to-try, sustained-use free and inexpensive paid choices.
- Verify tool calling and adequate usable context for the Companion's schemas,
  notes, history and tool rounds, not just ordinary chat compatibility.
- Explain quotas, rate-limit failures, changing free-model availability and
  provider data-use policies. Do not equate zero token pricing with unlimited
  or private service.
- Require explicit consent for paid fallbacks; never silently turn a free
  selection into billable usage.
- Offer recommendations based on observed Companion quality and availability,
  with a checked-on date, rather than a permanent untested model ranking.
