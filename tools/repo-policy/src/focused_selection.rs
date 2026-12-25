//! Test selection for the manual `Focused Tests` workflow's `touched` filter
//! (#19956).
//!
//! Between 2026-12-17 and 2026-12-24, 67 of about 80 pull requests that broke
//! a merge-queue group had run no hosted check before they were queued, and
//! half of the `Focused Tests` dispatches that did run used `all()`, which
//! costs about as much as the queue's own two shards. This module turns the
//! paths a branch changed into the smallest Cargo invocations that still cover
//! the classes that broke the queue: every `ripr` library unit test when the
//! library changed (26 of the 53 failing tests were library tests, and the
//! library test build is the cost, not the test run), the integration test
//! binaries the branch itself edits (21), and the automation packages when
//! their sources or the workflows they pin changed (6).
//!
//! The selection is development evidence only. An existing integration test
//! that a library change breaks is not selected; the queue's full run remains
//! the proof of record.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

/// One `cargo nextest run` invocation per entry, as its package and target
/// arguments.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Invocations for the `lib` leg. Each one ends in `--lib`.
    pub lib: Vec<String>,
    /// Invocations for the `other` leg.
    pub other: Vec<String>,
    /// Whether the change can move a golden or a fixture contract.
    pub goldens: bool,
    /// Changed test-support paths that no single test target owns.
    pub unmapped: Vec<String>,
}

const RIPR_TESTS: &str = "crates/ripr/tests/";

/// Paths whose change rebuilds every workspace package.
fn is_workspace_input(path: &str) -> bool {
    matches!(
        path,
        "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml" | "clippy.toml"
    ) || path.starts_with(".cargo/")
}

/// Map changed repository paths to test invocations. `integration_target`
/// answers whether `<stem>` names a `ripr` integration test target in the
/// checkout (`crates/ripr/tests/<stem>.rs` or `crates/ripr/tests/<stem>/main.rs`).
pub fn select(paths: &[String], integration_target: &dyn Fn(&str) -> bool) -> Selection {
    let mut ripr_lib = false;
    let mut contract = false;
    let mut xtask = false;
    let mut repo_policy = false;
    let mut goldens = false;
    let mut targets = BTreeSet::new();
    let mut unmapped = BTreeSet::new();
    for path in paths.iter().map(|path| path.trim()) {
        if path.is_empty() {
            continue;
        }
        if is_workspace_input(path) {
            ripr_lib = true;
            contract = true;
            xtask = true;
            repo_policy = true;
            goldens = true;
        } else if let Some(rest) = path.strip_prefix(RIPR_TESTS) {
            let stem = match rest.split_once('/') {
                Some((directory, _)) => directory,
                None => rest.strip_suffix(".rs").unwrap_or(rest),
            };
            if integration_target(stem) {
                targets.insert(stem.to_string());
            } else {
                unmapped.insert(path.to_string());
            }
            // Library tests embed files from these directories too.
            ripr_lib |= matches!(stem, "fixtures" | "data" | "lsp_lifecycle");
        } else if path.starts_with("crates/ripr-contract/") {
            ripr_lib = true;
            contract = true;
            goldens = true;
        } else if path.starts_with("crates/ripr/") {
            // Sources, the manifest and the build script all rebuild the
            // library test. Benches and examples compile in the checks leg.
            ripr_lib = true;
            goldens = true;
        } else if path.starts_with("xtask/") {
            xtask = true;
            // Embedded by the library's schema tests.
            ripr_lib |= path == "xtask/src/tests/rust_corpus_projection.rs";
            // repo-policy compiles the shared matchers under this directory.
            repo_policy |= path.starts_with("xtask/src/policy/");
        } else if path.starts_with("tools/repo-policy/") {
            repo_policy = true;
        } else if path.starts_with(".github/")
            || path.starts_with("policy/")
            || path.starts_with(".config/")
            || path.starts_with("tools/")
        {
            // Workflow, policy, runner configuration and CI tool files are
            // pinned or executed by tests in both packages; the library
            // tests embed the published composite action.
            xtask = true;
            repo_policy = true;
            ripr_lib |= path.starts_with(".github/actions/");
        } else if path.starts_with("fixtures/") || path.starts_with("tests/fixtures/") {
            // Library tests read fixtures as well as the golden runner.
            ripr_lib = true;
            goldens = true;
        } else if path.starts_with("schemas/") || path == "ripr.toml.example" {
            // Embedded by the library's schema parity tests.
            ripr_lib = true;
        }
    }
    let mut lib = Vec::new();
    if ripr_lib {
        let contract = if contract {
            " --package ripr-contract"
        } else {
            ""
        };
        lib.push(format!("--package ripr{contract} --lib"));
    }
    let mut other = Vec::new();
    if !targets.is_empty() {
        let mut line = String::from("--package ripr");
        for target in &targets {
            line.push_str(" --test ");
            line.push_str(target);
        }
        other.push(line);
    }
    if xtask {
        other.push("--package xtask".into());
    }
    if repo_policy {
        other.push("--package repo-policy".into());
    }
    Selection {
        lib,
        other,
        goldens,
        unmapped: unmapped.into_iter().collect(),
    }
}

/// A target name is passed to a shell word list, so refuse anything outside
/// the Cargo target-name grammar instead of quoting it.
fn safe_target(stem: &str) -> bool {
    !stem.is_empty()
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Whether `stem` names a `ripr` integration test target under `tests`: a
/// `<stem>.rs` file or a `<stem>/main.rs` directory target.
fn is_ripr_target(tests: &Path, stem: &str) -> bool {
    safe_target(stem)
        && (tests.join(format!("{stem}.rs")).is_file()
            || tests.join(stem).join("main.rs").is_file())
}

/// The step-output lines the workflow appends to `GITHUB_OUTPUT`. Invocations
/// of one leg are joined with `;`, which no accepted argument can contain.
pub fn render(selection: &Selection) -> String {
    let mut text = format!(
        "lib={}\nother={}\ngoldens={}\n",
        selection.lib.join(";"),
        selection.other.join(";"),
        if selection.goldens { "yes" } else { "no" }
    );
    if !selection.unmapped.is_empty() {
        text.push_str(&format!(
            "unmapped={}\n",
            selection.unmapped.join(" ").replace(['\r', '\n'], " ")
        ));
    }
    text
}

/// `cargo policy focused-selection`: changed paths on standard input, one per
/// line; step-output lines on standard output.
pub fn command(args: &[String]) -> Result<(), String> {
    if !args.is_empty() {
        return Err(
            "usage: git diff --name-only <base> HEAD | cargo policy focused-selection".into(),
        );
    }
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| format!("focused-selection: could not read changed paths from standard input: {error}; pipe `git diff --name-only <base> HEAD` into the command"))?;
    let paths: Vec<String> = input.lines().map(str::to_string).collect();
    let tests = Path::new(RIPR_TESTS);
    let selection = select(&paths, &|stem| is_ripr_target(tests, stem));
    if !selection.unmapped.is_empty() {
        // Standard error keeps the annotation out of the step-output file.
        eprintln!(
            "::warning title=Focused selection::no test selected for changed test support: {}; run the tests that use it with an explicit filterset",
            selection
                .unmapped
                .join(" ")
                .replace(['\r', '\n'], " ")
                .replace('%', "%25")
        );
    }
    print!("{}", render(&selection));
    Ok(())
}

#[cfg(test)]
#[path = "focused_selection_tests.rs"]
mod tests;
