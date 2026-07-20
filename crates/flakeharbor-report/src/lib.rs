//! Renderers. HTML escapes all report-derived text and contains no scripts.

use flakeharbor_core::TestAnalysis;
use thiserror::Error;

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum ReportFormat {
    Terminal,
    Json,
    Markdown,
    Html,
}

#[derive(Debug, Error)]
pub enum ReportError {
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub fn render(records: &[TestAnalysis], format: ReportFormat) -> Result<String, ReportError> {
    match format {
        ReportFormat::Terminal => Ok(terminal(records)),
        ReportFormat::Json => Ok(serde_json::to_string_pretty(records)?),
        ReportFormat::Markdown => Ok(markdown(records)),
        ReportFormat::Html => Ok(html(records)),
    }
}

fn terminal(records: &[TestAnalysis]) -> String {
    let mut output = String::from(
        "TEST                                      RUNS  FAIL%  TRANS  CONSEC  P50s   P95s   REG   FLAKY\n",
    );
    output.push_str("------------------------------------------------------------------------------------------------\n");
    for r in records {
        output.push_str(&format!(
            "{:<40} {:>4} {:>6.1} {:>6} {:>6} {:>6.2} {:>6.2} {:>5.1} {:>7.1}\n",
            format!("{}::{}", r.suite_name, r.test_name),
            r.total_runs,
            r.failure_rate * 100.0,
            r.transition_count,
            r.consecutive_failures,
            r.p50_duration_seconds,
            r.p95_duration_seconds,
            r.recent_regression_score,
            r.flaky_confidence_score
        ));
    }
    output
}

fn markdown(records: &[TestAnalysis]) -> String {
    let mut output = String::from(
        "# FlakeHarbor report\n\nPatterns are signals, not proof of root cause.\n\n| Test | Runs | Failure rate | Transitions | Consecutive failures | p50 | p95 | Regression | Flaky confidence |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    for r in records {
        output.push_str(&format!(
            "| {}::{} | {} | {:.1}% | {} | {} | {:.2}s | {:.2}s | {:.1} | {:.1} |\n",
            r.suite_name,
            r.test_name,
            r.total_runs,
            r.failure_rate * 100.0,
            r.transition_count,
            r.consecutive_failures,
            r.p50_duration_seconds,
            r.p95_duration_seconds,
            r.recent_regression_score,
            r.flaky_confidence_score
        ));
    }
    output
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn html(records: &[TestAnalysis]) -> String {
    let mut rows = String::new();
    for r in records {
        rows.push_str(&format!("<tr><td>{}</td><td>{}</td><td>{:.1}%</td><td>{}</td><td>{}</td><td>{:.2}s</td><td>{:.2}s</td><td>{:.1}</td><td>{:.1}</td></tr>", escape(&format!("{}::{}", r.suite_name, r.test_name)), r.total_runs, r.failure_rate * 100.0, r.transition_count, r.consecutive_failures, r.p50_duration_seconds, r.p95_duration_seconds, r.recent_regression_score, r.flaky_confidence_score));
    }
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>FlakeHarbor report</title><style>body{{font-family:system-ui;margin:2rem}}table{{border-collapse:collapse;width:100%}}th,td{{border:1px solid #ccc;padding:.45rem;text-align:left}}th{{background:#eef}}</style></head><body><h1>FlakeHarbor report</h1><p>Patterns are signals, not proof of root cause.</p><table><thead><tr><th>Test</th><th>Runs</th><th>Failure rate</th><th>Transitions</th><th>Consecutive failures</th><th>p50</th><th>p95</th><th>Regression</th><th>Flaky confidence</th></tr></thead><tbody>{rows}</tbody></table></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn html_escapes_names() {
        let record = TestAnalysis {
            suite_name: "<script>".into(),
            test_name: "x".into(),
            source_file: None,
            total_runs: 1,
            failure_rate: 0.0,
            transition_count: 0,
            consecutive_failures: 0,
            p50_duration_seconds: 0.0,
            p95_duration_seconds: 0.0,
            recent_regression_score: 0.0,
            flaky_confidence_score: 0.0,
        };
        assert!(!html(&[record]).contains("<script>"));
    }
}
