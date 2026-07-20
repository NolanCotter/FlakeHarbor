# FlakeHarbor

FlakeHarbor is a local-first CLI for finding patterns in JUnit test-result history: flaky outcomes, newly failing tests, slow regressions, and duration outliers. It uses a local SQLite file and needs no GitHub account, cloud account, authentication, telemetry, or network connection.

**FlakeHarbor detects patterns; it does not prove causation or identify a root cause.** Scores are explainable prioritization signals, not statistical causal claims.

## Five-minute demo

```sh
cargo build --release
BIN=./target/release/flakeharbor

# Ingest four local CI-style runs into one local database.
for run in 01 02 03 04; do
  "$BIN" --database demo.db ingest --run-id "run-$run" --branch main fixtures/junit/run-$run.xml
done

# Find mixed outcomes, then create a portable report.
"$BIN" --database demo.db analyze --minimum-runs 3
"$BIN" --database demo.db report --format html --output flakeharbor-report.html
"$BIN" compare fixtures/junit/run-01.xml fixtures/junit/run-04.xml
```

Sample output:

```text
TEST                                      RUNS  FAIL%  TRANS  CONSEC  P50s   P95s   REG   FLAKY
unit.auth::alternates                        4   50.0      3      1   0.21   0.22  20.0    83.0
performance::slow_regression                 3    0.0      0      0   1.50   2.20  20.0     0.0
```

## Commands

```text
flakeharbor ingest [--run-id ID] [--branch NAME] [--commit SHA] <FILES...>
flakeharbor analyze [--minimum-runs N] [--branch NAME] [--suite NAME] [--test TEXT] [--since YYYY-MM-DD]
flakeharbor report [--format terminal|json|markdown|html] [--output FILE] [filters]
flakeharbor compare <BASELINE> <CURRENT>
flakeharbor completions <bash|zsh|fish|powershell|elvish>
```

`ingest` accepts XML files or directories and discovers `.xml` files recursively. By default results live at `.flakeharbor/flakeharbor.db`; choose another local file with `--database`.

## Scoring model

FlakeHarbor reports failure rate, pass/fail transitions, consecutive failures, p50/p95 durations, a recent-regression score, and a flaky-test confidence score. The confidence score combines mixed pass/fail outcomes, the proportion of outcome transitions, and sample size; it is zero for fewer than three decisive outcomes or a test that only passes or only fails. Read the exact formulas and interpretation cautions in [docs/scoring.md](docs/scoring.md).

## Privacy and safety

All parsing, analysis, rendering, and storage happen on the local machine. FlakeHarbor has no telemetry, authentication, network client, cloud dependency, or code-execution feature. Its HTML reports escape report-derived text, contain no scripts, and never execute values from JUnit input. XML input is limited to 10 MiB per file and 100,000 testcases; failure text is capped at 64 KiB; SQLite databases are capped at 512 MiB.

## Limitations

- JUnit XML varies across tools; suite, source-file, timestamp, and retry semantics may not be represented consistently.
- FlakeHarbor tracks the history it is given. Missing runs, retries, merged reports, and changed test names can bias metrics.
- Percentiles and scores are less reliable with small samples.
- “Regression signal” and “flaky confidence” are observational patterns, not proof that a change, machine, dependency, or person caused the result.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
git diff --check
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md), and [completions/README.md](completions/README.md).
