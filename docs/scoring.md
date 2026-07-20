# Scoring model

FlakeHarbor scores observed history; it does not infer a root cause and it never treats correlation as proof of causation.

## Failure rate

`failed + errored` divided by decisive outcomes (`passed`, `failed`, and `errored`). Skipped outcomes are retained but do not count as pass/fail evidence.

## Transition count and consecutive failures

A transition occurs when adjacent decisive runs change between a pass and a failure. Consecutive failures are counted backwards from the newest decisive result. These are raw facts, not predictions.

## Duration percentiles

Durations are sorted and nearest-rank p50/p95 values are emitted. They summarize the available local sample; with few runs, percentiles should be interpreted cautiously.

## Recent regression score (0–100)

`60 × max(recent failure rate − older failure rate, 0) + 20 × newest-is-failing + 20 × max(late mean duration / early mean duration − 1, 0)`.

“Recent” is the latest five decisive runs; “older” is the preceding history. The duration term is capped at one. A higher value means recent outcomes look worse, not that FlakeHarbor knows why.

## Flaky-test confidence (0–100)

For at least three decisive outcomes with at least one pass and one failure:

`100 × (0.45 × outcome-mix + 0.40 × transition-ratio + 0.15 × sample-coverage)`.

Outcome mix peaks at a 50/50 pass/fail split. Transition ratio is transitions divided by available adjacent pairs. Sample coverage rises linearly to its maximum at ten decisive runs. Tests with fewer than three decisive outcomes, or only one outcome type, receive zero confidence. This is an explainable prioritization signal, never a causal diagnosis.
