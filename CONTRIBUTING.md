# Contributing

Thanks for helping improve FlakeHarbor. Keep changes local-first, deterministic, and narrow. Do not add telemetry, authentication, cloud requirements, network access, or code execution from report input.

Before opening a change, add or update tests and run:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
git diff --check
```

When altering scoring, update `docs/scoring.md`, preserve the statement that scores do not prove causation, and include representative fixtures.
