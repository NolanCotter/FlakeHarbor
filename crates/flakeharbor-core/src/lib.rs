//! Domain model, safe JUnit parsing, and deterministic test-history scoring.

use chrono::{DateTime, Utc};
use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
use thiserror::Error;

pub const MAX_XML_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_TESTCASES: usize = 100_000;
pub const MAX_FAILURE_TEXT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestStatus {
    Passed,
    Failed,
    Skipped,
    Errored,
}

impl TestStatus {
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Failed | Self::Errored)
    }

    pub fn is_decisive(self) -> bool {
        matches!(self, Self::Passed | Self::Failed | Self::Errored)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunMetadata {
    pub run_identifier: String,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestResult {
    pub suite_name: String,
    pub test_name: String,
    pub source_file: Option<String>,
    pub run: RunMetadata,
    pub result: TestStatus,
    pub duration_seconds: f64,
    pub failure_message: Option<String>,
    pub failure_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedReport {
    pub tests: Vec<ParsedTest>,
}

#[derive(Debug, Clone)]
pub struct ParsedTest {
    pub suite_name: String,
    pub test_name: String,
    pub source_file: Option<String>,
    pub result: TestStatus,
    pub duration_seconds: f64,
    pub failure_message: Option<String>,
    pub failure_type: Option<String>,
}

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("could not read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{path} is {actual} bytes, over the {limit}-byte XML limit")]
    TooLarge {
        path: String,
        actual: u64,
        limit: u64,
    },
    #[error("malformed JUnit XML in {path}: {source}")]
    Xml {
        path: String,
        source: quick_xml::Error,
    },
    #[error("{path} contains more than {limit} testcases")]
    TooManyTests { path: String, limit: usize },
    #[error("{path} has a testcase without a name")]
    MissingTestName { path: String },
    #[error("malformed JUnit XML in {path}: unexpected end of file")]
    UnexpectedEof { path: String },
}

fn attribute(start: &quick_xml::events::BytesStart<'_>, key: &[u8]) -> Option<String> {
    start
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|a| a.key.as_ref() == key)
        .and_then(|a| String::from_utf8(a.value.into_owned()).ok())
}

fn capped_text(text: &mut String, chunk: &str) {
    let remaining = MAX_FAILURE_TEXT_BYTES.saturating_sub(text.len());
    if chunk.len() <= remaining {
        text.push_str(chunk);
        return;
    }
    let mut end = 0;
    for (index, character) in chunk.char_indices() {
        let next = index + character.len_utf8();
        if next > remaining {
            break;
        }
        end = next;
    }
    text.push_str(&chunk[..end]);
}

/// Parses only JUnit data; it never evaluates report content or fetches resources.
pub fn parse_junit_file(path: &Path) -> Result<ParsedReport, ParseError> {
    let metadata = fs::metadata(path).map_err(|source| ParseError::Read {
        path: path.display().to_string(),
        source,
    })?;
    if metadata.len() > MAX_XML_BYTES {
        return Err(ParseError::TooLarge {
            path: path.display().to_string(),
            actual: metadata.len(),
            limit: MAX_XML_BYTES,
        });
    }
    let xml = fs::read(path).map_err(|source| ParseError::Read {
        path: path.display().to_string(),
        source,
    })?;
    parse_junit_bytes(&xml, &path.display().to_string())
}

pub fn parse_junit_bytes(xml: &[u8], source_path: &str) -> Result<ParsedReport, ParseError> {
    if xml.len() as u64 > MAX_XML_BYTES {
        return Err(ParseError::TooLarge {
            path: source_path.to_owned(),
            actual: xml.len() as u64,
            limit: MAX_XML_BYTES,
        });
    }
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut suites = Vec::<String>::new();
    let mut tests = Vec::new();
    let mut current: Option<ParsedTest> = None;
    let mut failure_text: Option<String> = None;
    let mut buffer = Vec::new();

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(start)) if start.name().as_ref() == b"testsuite" => {
                suites.push(attribute(&start, b"name").unwrap_or_else(|| "(unnamed suite)".into()));
            }
            Ok(Event::End(end)) if end.name().as_ref() == b"testsuite" => {
                suites.pop();
            }
            Ok(Event::Start(start)) if start.name().as_ref() == b"testcase" => {
                let test_name =
                    attribute(&start, b"name").ok_or_else(|| ParseError::MissingTestName {
                        path: source_path.to_owned(),
                    })?;
                let suite_name = suites
                    .last()
                    .cloned()
                    .or_else(|| attribute(&start, b"classname"))
                    .unwrap_or_else(|| "(unnamed suite)".into());
                current = Some(ParsedTest {
                    suite_name,
                    test_name,
                    source_file: attribute(&start, b"file")
                        .or_else(|| attribute(&start, b"sourcefile")),
                    result: TestStatus::Passed,
                    duration_seconds: attribute(&start, b"time")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0.0),
                    failure_message: None,
                    failure_type: None,
                });
            }
            Ok(Event::Empty(start)) if start.name().as_ref() == b"testcase" => {
                let test_name =
                    attribute(&start, b"name").ok_or_else(|| ParseError::MissingTestName {
                        path: source_path.to_owned(),
                    })?;
                let suite_name = suites
                    .last()
                    .cloned()
                    .or_else(|| attribute(&start, b"classname"))
                    .unwrap_or_else(|| "(unnamed suite)".into());
                tests.push(ParsedTest {
                    suite_name,
                    test_name,
                    source_file: attribute(&start, b"file")
                        .or_else(|| attribute(&start, b"sourcefile")),
                    result: TestStatus::Passed,
                    duration_seconds: attribute(&start, b"time")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0.0),
                    failure_message: None,
                    failure_type: None,
                });
                if tests.len() > MAX_TESTCASES {
                    return Err(ParseError::TooManyTests {
                        path: source_path.to_owned(),
                        limit: MAX_TESTCASES,
                    });
                }
            }
            Ok(Event::Start(start))
                if start.name().as_ref() == b"failure" || start.name().as_ref() == b"error" =>
            {
                if let Some(test) = current.as_mut() {
                    test.result = if start.name().as_ref() == b"error" {
                        TestStatus::Errored
                    } else {
                        TestStatus::Failed
                    };
                    test.failure_message = attribute(&start, b"message");
                    test.failure_type = attribute(&start, b"type");
                    failure_text = Some(String::new());
                }
            }
            Ok(Event::Empty(start))
                if start.name().as_ref() == b"failure" || start.name().as_ref() == b"error" =>
            {
                if let Some(test) = current.as_mut() {
                    test.result = if start.name().as_ref() == b"error" {
                        TestStatus::Errored
                    } else {
                        TestStatus::Failed
                    };
                    test.failure_message = attribute(&start, b"message");
                    test.failure_type = attribute(&start, b"type");
                }
            }
            Ok(Event::Start(start)) | Ok(Event::Empty(start))
                if start.name().as_ref() == b"skipped" =>
            {
                if let Some(test) = current.as_mut() {
                    test.result = TestStatus::Skipped;
                }
            }
            Ok(Event::Text(text)) => {
                if let Some(failure) = failure_text.as_mut() {
                    let decoded = text.unescape().map_err(|e| ParseError::Xml {
                        path: source_path.to_owned(),
                        source: e,
                    })?;
                    capped_text(failure, &decoded);
                }
            }
            Ok(Event::CData(text)) => {
                if let Some(failure) = failure_text.as_mut() {
                    let decoded = String::from_utf8_lossy(text.as_ref());
                    capped_text(failure, &decoded);
                }
            }
            Ok(Event::End(end))
                if end.name().as_ref() == b"failure" || end.name().as_ref() == b"error" =>
            {
                if let (Some(test), Some(text)) = (current.as_mut(), failure_text.take()) {
                    if test
                        .failure_message
                        .as_deref()
                        .unwrap_or_default()
                        .is_empty()
                        && !text.is_empty()
                    {
                        test.failure_message = Some(text);
                    }
                }
            }
            Ok(Event::End(end)) if end.name().as_ref() == b"testcase" => {
                if let Some(test) = current.take() {
                    tests.push(test);
                    if tests.len() > MAX_TESTCASES {
                        return Err(ParseError::TooManyTests {
                            path: source_path.to_owned(),
                            limit: MAX_TESTCASES,
                        });
                    }
                }
            }
            Ok(Event::Eof) => {
                if current.is_some() || !suites.is_empty() {
                    return Err(ParseError::UnexpectedEof {
                        path: source_path.to_owned(),
                    });
                }
                break;
            }
            Err(source) => {
                return Err(ParseError::Xml {
                    path: source_path.to_owned(),
                    source,
                });
            }
            _ => {}
        }
        buffer.clear();
    }
    Ok(ParsedReport { tests })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestAnalysis {
    pub suite_name: String,
    pub test_name: String,
    pub source_file: Option<String>,
    pub total_runs: usize,
    pub failure_rate: f64,
    pub transition_count: usize,
    pub consecutive_failures: usize,
    pub p50_duration_seconds: f64,
    pub p95_duration_seconds: f64,
    /// A 0–100 signal of recent deterioration, not an explanation of cause.
    pub recent_regression_score: f64,
    /// A 0–100 confidence that observed mixed outcomes are flaky behavior.
    pub flaky_confidence_score: f64,
}

/// Computes descriptive signals from run-ordered results. Scores identify patterns only;
/// they never establish a root cause or a statistical causal relationship.
pub fn analyze(results: &[TestResult], minimum_runs: usize) -> Vec<TestAnalysis> {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<(String, String, Option<String>), Vec<&TestResult>> = BTreeMap::new();
    for result in results {
        groups
            .entry((
                result.suite_name.clone(),
                result.test_name.clone(),
                result.source_file.clone(),
            ))
            .or_default()
            .push(result);
    }
    groups
        .into_iter()
        .filter_map(|((suite_name, test_name, source_file), mut runs)| {
            runs.sort_by_key(|result| result.run.recorded_at);
            if runs.len() < minimum_runs {
                return None;
            }
            let decisive: Vec<_> = runs
                .iter()
                .copied()
                .filter(|r| r.result.is_decisive())
                .collect();
            let failures = decisive.iter().filter(|r| r.result.is_failure()).count();
            let failure_rate = if decisive.is_empty() {
                0.0
            } else {
                failures as f64 / decisive.len() as f64
            };
            let transition_count = decisive
                .windows(2)
                .filter(|pair| pair[0].result.is_failure() != pair[1].result.is_failure())
                .count();
            let consecutive_failures = decisive
                .iter()
                .rev()
                .take_while(|r| r.result.is_failure())
                .count();
            let mut durations: Vec<f64> = runs
                .iter()
                .map(|r| r.duration_seconds)
                .filter(|v| v.is_finite())
                .collect();
            durations.sort_by(f64::total_cmp);
            let percentile = |p: f64| -> f64 {
                if durations.is_empty() {
                    0.0
                } else {
                    durations[((durations.len() - 1) as f64 * p).round() as usize]
                }
            };
            let split = decisive.len().saturating_sub(5).max(1).min(decisive.len());
            let baseline = &decisive[..split];
            let recent = &decisive[split..];
            let rate = |slice: &[&TestResult]| -> f64 {
                if slice.is_empty() {
                    0.0
                } else {
                    slice.iter().filter(|r| r.result.is_failure()).count() as f64
                        / slice.len() as f64
                }
            };
            let failure_increase = (rate(recent) - rate(baseline)).max(0.0);
            let latest_failed = decisive.last().is_some_and(|r| r.result.is_failure()) as u8 as f64;
            let duration_increase = if durations.len() >= 4 {
                let early = durations[..durations.len() / 2].iter().sum::<f64>()
                    / (durations.len() / 2) as f64;
                let late = durations[durations.len() / 2..].iter().sum::<f64>()
                    / (durations.len() - durations.len() / 2) as f64;
                if early > 0.0 {
                    ((late / early) - 1.0).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let recent_regression_score =
                (60.0 * failure_increase + 20.0 * latest_failed + 20.0 * duration_increase)
                    .min(100.0);
            let mix = (1.0 - (2.0 * failure_rate - 1.0).abs()).max(0.0);
            let transition_ratio = if decisive.len() < 2 {
                0.0
            } else {
                transition_count as f64 / (decisive.len() - 1) as f64
            };
            let sample = (decisive.len() as f64 / 10.0).min(1.0);
            let flaky_confidence_score =
                if decisive.len() < 3 || failures == 0 || failures == decisive.len() {
                    0.0
                } else {
                    (100.0 * (0.45 * mix + 0.40 * transition_ratio + 0.15 * sample)).min(100.0)
                };
            Some(TestAnalysis {
                suite_name,
                test_name,
                source_file,
                total_runs: runs.len(),
                failure_rate,
                transition_count,
                consecutive_failures,
                p50_duration_seconds: percentile(0.50),
                p95_duration_seconds: percentile(0.95),
                recent_regression_score,
                flaky_confidence_score,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_failure_and_source() {
        let report = parse_junit_bytes(br#"<testsuite name='s'><testcase name='t' file='x.rs' time='1.5'><failure type='Assertion' message='no'>detail</failure></testcase></testsuite>"#, "x.xml").unwrap();
        assert_eq!(report.tests.len(), 1);
        assert_eq!(report.tests[0].result, TestStatus::Failed);
        assert_eq!(report.tests[0].source_file.as_deref(), Some("x.rs"));
        assert_eq!(report.tests[0].failure_type.as_deref(), Some("Assertion"));
    }
    #[test]
    fn reports_malformed_file_name() {
        let error = parse_junit_bytes(b"<testsuite>", "broken.xml").unwrap_err();
        assert!(error.to_string().contains("broken.xml"));
    }
    #[test]
    fn alternating_results_score_as_flaky() {
        let now = Utc::now();
        let data = (0..6)
            .map(|index| TestResult {
                suite_name: "s".into(),
                test_name: "t".into(),
                source_file: None,
                run: RunMetadata {
                    run_identifier: index.to_string(),
                    branch: None,
                    commit: None,
                    recorded_at: now + chrono::Duration::seconds(index),
                },
                result: if index % 2 == 0 {
                    TestStatus::Passed
                } else {
                    TestStatus::Failed
                },
                duration_seconds: 1.0,
                failure_message: None,
                failure_type: None,
            })
            .collect::<Vec<_>>();
        let analysis = analyze(&data, 1);
        assert_eq!(analysis[0].transition_count, 5);
        assert!(analysis[0].flaky_confidence_score > 50.0);
    }
    #[test]
    fn preserves_duplicate_names_in_separate_suites() {
        let report = parse_junit_bytes(b"<testsuites><testsuite name='one'><testcase name='same'/></testsuite><testsuite name='two'><testcase name='same'/></testsuite></testsuites>", "duplicates.xml").unwrap();
        assert_eq!(report.tests.len(), 2);
        assert_ne!(report.tests[0].suite_name, report.tests[1].suite_name);
    }
    #[test]
    fn skipped_only_test_has_zero_scores() {
        let result = TestResult {
            suite_name: "s".into(),
            test_name: "skipped".into(),
            source_file: None,
            run: RunMetadata {
                run_identifier: "one".into(),
                branch: None,
                commit: None,
                recorded_at: Utc::now(),
            },
            result: TestStatus::Skipped,
            duration_seconds: 0.0,
            failure_message: None,
            failure_type: None,
        };
        let analysis = analyze(&[result], 1);
        assert_eq!(analysis[0].failure_rate, 0.0);
        assert_eq!(analysis[0].flaky_confidence_score, 0.0);
    }
}
