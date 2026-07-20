use chrono::{NaiveDate, Utc};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::{generate, shells};
use flakeharbor_core::{RunMetadata, TestResult, analyze, parse_junit_file};
use flakeharbor_report::{ReportFormat, render};
use flakeharbor_storage::{Database, Filters};
use serde::Serialize;
use std::{collections::BTreeMap, fs, io, path::PathBuf};
use thiserror::Error;
use walkdir::WalkDir;

#[derive(Parser)]
#[command(
    name = "flakeharbor",
    version,
    about = "Local-first test-history analysis"
)]
struct Cli {
    /// SQLite file. FlakeHarbor does not contact a network service.
    #[arg(long, global = true, default_value = ".flakeharbor/flakeharbor.db")]
    database: PathBuf,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Ingest JUnit XML files or directories recursively.
    Ingest {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long)]
        run_id: Option<String>,
        #[arg(long)]
        branch: Option<String>,
        #[arg(long)]
        commit: Option<String>,
    },
    /// Print an analysis table from local history.
    Analyze {
        #[command(flatten)]
        filters: FilterArgs,
    },
    /// Render a terminal, JSON, Markdown, or standalone static HTML report.
    Report {
        #[arg(long, value_enum, default_value_t = ReportFormat::Terminal)]
        format: ReportFormat,
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        filters: FilterArgs,
    },
    /// Compare JUnit XML files/directories without altering the local database.
    Compare {
        baseline: PathBuf,
        current: PathBuf,
        #[arg(long, value_enum, default_value_t = CompareFormat::Terminal)]
        format: CompareFormat,
    },
    /// Print shell completion definitions.
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(clap::Args, Default)]
struct FilterArgs {
    #[arg(long, default_value_t = 1)]
    minimum_runs: usize,
    #[arg(long)]
    branch: Option<String>,
    #[arg(long)]
    suite: Option<String>,
    #[arg(long)]
    test: Option<String>,
    #[arg(long, value_parser = parse_date)]
    since: Option<NaiveDate>,
}
impl From<FilterArgs> for Filters {
    fn from(value: FilterArgs) -> Self {
        Self {
            minimum_runs: value.minimum_runs,
            branch: value.branch,
            suite: value.suite,
            test_substring: value.test,
            since: value.since,
        }
    }
}
fn parse_date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| "expected YYYY-MM-DD".into())
}

#[derive(ValueEnum, Clone, Copy)]
enum Shell {
    Bash,
    Zsh,
    Fish,
    Powershell,
    Elvish,
}
#[derive(ValueEnum, Clone, Copy)]
enum CompareFormat {
    Terminal,
    Json,
    Markdown,
}

#[derive(Debug, Error)]
enum AppError {
    #[error(transparent)]
    Parse(#[from] flakeharbor_core::ParseError),
    #[error(transparent)]
    Storage(#[from] flakeharbor_storage::StorageError),
    #[error(transparent)]
    Report(#[from] flakeharbor_report::ReportError),
    #[error(transparent)]
    Walk(#[from] walkdir::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("no XML files found under {0}")]
    NoFiles(String),
    #[error("cannot compare an empty report set")]
    EmptyComparison,
}

fn collect_xml_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, AppError> {
    let mut output = Vec::new();
    for path in paths {
        if path.is_file() {
            output.push(path.clone());
        } else if path.is_dir() {
            for entry in WalkDir::new(path).follow_links(false) {
                let entry = entry?;
                if entry.file_type().is_file()
                    && entry
                        .path()
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
                {
                    output.push(entry.into_path());
                }
            }
        } else {
            return Err(AppError::NoFiles(path.display().to_string()));
        }
    }
    output.sort();
    output.dedup();
    if output.is_empty() {
        return Err(AppError::NoFiles(
            paths
                .first()
                .map_or_else(|| "input".into(), |p| p.display().to_string()),
        ));
    }
    Ok(output)
}

fn parse_paths(paths: &[PathBuf], run: RunMetadata) -> Result<Vec<TestResult>, AppError> {
    let mut results = Vec::new();
    for file in collect_xml_paths(paths)? {
        let report = parse_junit_file(&file)?;
        results.extend(report.tests.into_iter().map(|test| TestResult {
            suite_name: test.suite_name,
            test_name: test.test_name,
            source_file: test.source_file,
            run: run.clone(),
            result: test.result,
            duration_seconds: test.duration_seconds,
            failure_message: test.failure_message,
            failure_type: test.failure_type,
        }));
    }
    Ok(results)
}

#[derive(Serialize)]
struct Comparison {
    suite: String,
    test: String,
    baseline_failure_rate: f64,
    current_failure_rate: f64,
    baseline_p95_seconds: f64,
    current_p95_seconds: f64,
    regression_signal: bool,
}
fn comparisons(baseline: &[TestResult], current: &[TestResult]) -> Vec<Comparison> {
    let b: BTreeMap<_, _> = analyze(baseline, 1)
        .into_iter()
        .map(|x| {
            (
                (
                    x.suite_name.clone(),
                    x.test_name.clone(),
                    x.source_file.clone(),
                ),
                x,
            )
        })
        .collect();
    let c: BTreeMap<_, _> = analyze(current, 1)
        .into_iter()
        .map(|x| {
            (
                (
                    x.suite_name.clone(),
                    x.test_name.clone(),
                    x.source_file.clone(),
                ),
                x,
            )
        })
        .collect();
    c.into_iter()
        .map(|(key, now)| {
            let old = b.get(&key);
            let before_rate = old.map_or(0.0, |x| x.failure_rate);
            let before_p95 = old.map_or(0.0, |x| x.p95_duration_seconds);
            Comparison {
                suite: key.0,
                test: key.1,
                baseline_failure_rate: before_rate,
                current_failure_rate: now.failure_rate,
                baseline_p95_seconds: before_p95,
                current_p95_seconds: now.p95_duration_seconds,
                regression_signal: now.failure_rate > before_rate
                    || (before_p95 > 0.0 && now.p95_duration_seconds > before_p95 * 1.25),
            }
        })
        .collect()
}
fn render_comparison(
    items: &[Comparison],
    format: CompareFormat,
) -> Result<String, serde_json::Error> {
    match format {
        CompareFormat::Json => serde_json::to_string_pretty(items),
        CompareFormat::Terminal => Ok(items
            .iter()
            .map(|x| {
                format!(
                    "{}::{}  failure: {:.1}% -> {:.1}%  p95: {:.2}s -> {:.2}s{}\n",
                    x.suite,
                    x.test,
                    x.baseline_failure_rate * 100.0,
                    x.current_failure_rate * 100.0,
                    x.baseline_p95_seconds,
                    x.current_p95_seconds,
                    if x.regression_signal {
                        "  REGRESSION SIGNAL"
                    } else {
                        ""
                    }
                )
            })
            .collect()),
        CompareFormat::Markdown => {
            let mut s = String::from(
                "# FlakeHarbor comparison\n\nA regression signal is a pattern, not proof of cause.\n\n| Test | Failure rate | p95 duration | Signal |\n|---|---:|---:|---|\n",
            );
            for x in items {
                s.push_str(&format!(
                    "| {}::{} | {:.1}% → {:.1}% | {:.2}s → {:.2}s | {} |\n",
                    x.suite,
                    x.test,
                    x.baseline_failure_rate * 100.0,
                    x.current_failure_rate * 100.0,
                    x.baseline_p95_seconds,
                    x.current_p95_seconds,
                    if x.regression_signal { "yes" } else { "no" }
                ));
            }
            Ok(s)
        }
    }
}

fn run() -> Result<(), AppError> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Ingest {
            files,
            run_id,
            branch,
            commit,
        } => {
            let run = RunMetadata {
                run_identifier: run_id.unwrap_or_else(|| {
                    format!("local-{}", Utc::now().format("%Y%m%dT%H%M%S%.3fZ"))
                }),
                branch,
                commit,
                recorded_at: Utc::now(),
            };
            let results = parse_paths(&files, run)?;
            let count = results.len();
            let mut database = Database::open(&cli.database)?;
            database.ingest(&results)?;
            println!(
                "Ingested {count} test results into {}",
                cli.database.display()
            );
        }
        Commands::Analyze { filters } => {
            let database = Database::open(&cli.database)?;
            let filters: Filters = filters.into();
            let records = analyze(&database.results(&filters)?, filters.minimum_runs);
            print!("{}", render(&records, ReportFormat::Terminal)?);
        }
        Commands::Report {
            format,
            output,
            filters,
        } => {
            let database = Database::open(&cli.database)?;
            let filters: Filters = filters.into();
            let report = render(
                &analyze(&database.results(&filters)?, filters.minimum_runs),
                format,
            )?;
            if let Some(output) = output {
                fs::write(output, report)?;
            } else {
                print!("{report}");
            }
        }
        Commands::Compare {
            baseline,
            current,
            format,
        } => {
            let base = parse_paths(
                &[baseline],
                RunMetadata {
                    run_identifier: "baseline".into(),
                    branch: None,
                    commit: None,
                    recorded_at: Utc::now(),
                },
            )?;
            let now = parse_paths(
                &[current],
                RunMetadata {
                    run_identifier: "current".into(),
                    branch: None,
                    commit: None,
                    recorded_at: Utc::now(),
                },
            )?;
            if base.is_empty() || now.is_empty() {
                return Err(AppError::EmptyComparison);
            }
            print!(
                "{}",
                render_comparison(&comparisons(&base, &now), format)
                    .map_err(|error| AppError::Io(io::Error::other(error)))?
            );
        }
        Commands::Completions { shell } => {
            let mut command = Cli::command();
            match shell {
                Shell::Bash => {
                    generate(shells::Bash, &mut command, "flakeharbor", &mut io::stdout())
                }
                Shell::Zsh => generate(shells::Zsh, &mut command, "flakeharbor", &mut io::stdout()),
                Shell::Fish => {
                    generate(shells::Fish, &mut command, "flakeharbor", &mut io::stdout())
                }
                Shell::Powershell => generate(
                    shells::PowerShell,
                    &mut command,
                    "flakeharbor",
                    &mut io::stdout(),
                ),
                Shell::Elvish => generate(
                    shells::Elvish,
                    &mut command,
                    "flakeharbor",
                    &mut io::stdout(),
                ),
            };
        }
    }
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("flakeharbor: {error}");
        std::process::exit(2);
    }
}
