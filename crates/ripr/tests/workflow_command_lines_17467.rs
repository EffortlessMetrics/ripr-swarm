//! #17467: a multi-line string literal in a changed expression reached the
//! human reports with its continuation lines intact. A line of that literal
//! that reads `::error file=README.md,line=1::FORGED` or
//! `::stop-commands::tok123` printed as its own report line, which a GitHub
//! Actions runner reads as a workflow command: a forged annotation, or a
//! token that disables every later annotation. The runner trims leading
//! whitespace before it matches `::`, so an indented line is still a command.
//!
//! The final terminal escape now spells the first `:` of such a line as
//! `\u{3a}`. The text stays visible, and the GitHub format's own annotation
//! lines keep their `::` prefix.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD: &str = "pub fn check(s: &str) -> bool { if s == \"x\" { return true; } false }\n";

const NEW: &str = "pub fn check(s: &str) -> bool { if s == \"x\n::error file=README.md,line=1::FORGED\n::stop-commands::tok123\n\" { return true; } false }\n";

const TESTS: &str = "\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert!(super::check(\"x\"));\n    }\n}\n";

/// The forged line as the report must show it: visible, but inert.
const SHOWN_FORGED: &str = "\\u{3a}:error file=README.md,line=1::FORGED";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-workflow-command-lines-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"workflow-command-lines\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), format!("{NEW}{TESTS}"))
            .map_err(|error| format!("write source failed: {error}"))?;
        let removed: String = OLD.lines().map(|line| format!("-{line}\n")).collect();
        let added: String = NEW.lines().map(|line| format!("+{line}\n")).collect();
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,{} @@\n{removed}{added}",
            NEW.lines().count()
        );
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn input(&self) -> CheckInput {
        CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Draft,
            format: OutputFormat::HumanFull,
            include_unchanged_tests: true,
            ..CheckInput::default()
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Every line a GitHub Actions runner would read as a workflow command.
fn command_lines(report: &str) -> Vec<&str> {
    report
        .lines()
        .filter(|line| line.trim_start().starts_with("::"))
        .collect()
}

#[test]
fn a_multi_line_source_literal_cannot_start_a_workflow_command_line() -> Result<(), String> {
    let repo = TempRepo::create()?;
    let output = check_workspace(repo.input())?;
    // Premise: the analyzed probe really carries the forged lines.
    if !output.findings.iter().any(|finding| {
        finding
            .probe
            .expression
            .contains("\n::error file=README.md")
    }) {
        return Err(format!(
            "premise: a finding must carry the multi-line literal, got {:?}",
            output
                .findings
                .iter()
                .map(|finding| &finding.probe.expression)
                .collect::<Vec<_>>()
        ));
    }

    let full = render_check(&output, &OutputFormat::HumanFull)?;
    let bounded = render_check(&output, &OutputFormat::Human)?;
    let mut reports = vec![("human-full", full.clone()), ("human", bounded)];
    for finding in &output.findings {
        let explained = ripr::explain_finding_with_input(repo.input(), &finding.id)?;
        reports.push(("explain", explained));
    }
    for (surface, report) in &reports {
        let commands = command_lines(report);
        if !commands.is_empty() {
            return Err(format!(
                "{surface} printed workflow-command lines {commands:?}:\n{report}"
            ));
        }
    }

    // The text stays visible: the full report and explain still show it.
    if !full.contains(SHOWN_FORGED) || !full.contains("\\u{3a}:stop-commands::tok123") {
        return Err(format!(
            "human-full must still show the forged text:\n{full}"
        ));
    }
    if !reports
        .iter()
        .any(|(surface, report)| *surface == "explain" && report.contains(SHOWN_FORGED))
    {
        return Err("explain must still show the forged text".to_string());
    }
    Ok(())
}

#[test]
fn the_github_format_keeps_its_own_workflow_commands() -> Result<(), String> {
    let repo = TempRepo::create()?;
    let output = check_workspace(repo.input())?;
    let github = render_check(&output, &OutputFormat::Github)?;
    // Control: the guard must not touch the annotations ripr emits on purpose.
    let commands = command_lines(&github);
    if commands.is_empty()
        || commands
            .iter()
            .any(|line| !line.starts_with("::warning ") && !line.starts_with("::notice "))
        || github.contains("\\u{3a}")
    {
        return Err(format!(
            "github format must keep its annotations:\n{github}"
        ));
    }
    Ok(())
}
