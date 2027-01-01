//! Keep each TypeScript test's explanation through the real command line (#5506).
#![cfg(feature = "lang-typescript")]

#[path = "typescript_related_test_reports/added_guard.rs"]
mod added_guard;
#[path = "common/mod.rs"]
mod common;
#[path = "typescript_related_test_reports/guard_reflow.rs"]
mod guard_reflow;
#[path = "support/typescript_related_rows.rs"]
mod rows;

use serde_json::Value;

#[test]
fn typescript_rows_survive_source_order_context_and_human_reports() -> Result<(), String> {
    for reverse in [false, true] {
        let dir = rows::workspace(reverse)?;
        let root = dir.path();
        let full = rows::run(root, &["check", "--format", "human-full"])?;
        for finding in rows::findings(root)? {
            let id = finding["id"].as_str().ok_or("no finding id")?;
            let context: Value = serde_json::from_str(&rows::run(root, &["context", "--at", id])?)
                .map_err(|e| e.to_string())?;
            rows::verify_rows(&finding["related_tests"], &context["related_tests"])?;
            let explain = rows::run(root, &["explain", "--at", id])?;
            for row in finding["related_tests"].as_array().ok_or("no rows")? {
                let name = row["name"].as_str().ok_or("no test name")?;
                let marker = format!(" {name} uses ");
                for report in [&full, &explain] {
                    let line = report
                        .lines()
                        .find(|s| {
                            s.trim_start().starts_with("- related test ") && s.contains(&marker)
                        })
                        .ok_or(name)?;
                    if let Some(why) = row["why"].as_str() {
                        let label = if row["miss"] == "observation_unconfirmed" {
                            "unconfirmed"
                        } else {
                            "misses"
                        };
                        assert!(line.ends_with(&format!("; {label}: {why}")), "{line}");
                    } else {
                        assert!(
                            !line.contains("; misses:") && !line.contains("; unconfirmed:"),
                            "{line}"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}
