//! Packages whose integration tests run the package's built program.
//!
//! Such a test names no function of the package: it starts the program and
//! compares what it prints. ripr does not follow a test into a program it
//! starts, so for code of that package "no test is seen calling this" is a
//! limit of ripr and not a gap. This module only finds the place where the
//! tests name the program; it credits no test and changes no class
//! (RIPR-SPEC-0166).

use super::oracles::PropertyMacroMentionIndex;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{self, RustIndex};
use crate::domain::{Finding, StaticLimitKind};
use std::path::{Path, PathBuf};

/// The first place in a package's integration tests that names its program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProgramRun {
    pub(super) file: PathBuf,
    pub(super) line: usize,
}

/// Where the integration tests of `owner_file`'s own package name a program
/// Cargo built for them, when `owner_file` is in that package's `src/`.
///
/// Both files must have one known manifest in common. A test of another
/// package, or one whose package is not known, gives nothing.
pub(super) fn program_run_by_package_tests(
    index: &RustIndex,
    owner_file: &Path,
    packages: &PropertyMacroMentionIndex<'_>,
) -> Option<ProgramRun> {
    if !is_library_or_program_source(owner_file) {
        return None;
    }
    index
        .files()
        .iter()
        .filter(|(file, _)| {
            rust_index::is_test_file(file) && packages.same_known_package(owner_file, file)
        })
        .filter_map(|(file, facts)| {
            Some(ProgramRun {
                file: file.clone(),
                line: program_name_line(&facts.source)?,
            })
        })
        .min_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)))
}

/// Whether the changed text is a `const` or `static` item.
pub(super) fn declares_a_value(changed: &str) -> bool {
    let mut words = changed.split_whitespace().peekable();
    if words.peek().is_some_and(|word| word.starts_with("pub")) {
        words.next();
    }
    match words.next() {
        Some("static") => true,
        Some("const") => words.next().is_some_and(|word| word != "fn"),
        _ => false,
    }
}

/// Names the limit on a finding whose tests ripr links by proximity only, or
/// not at all. The finding's own next step, written for a
/// gap, is replaced.
pub(super) fn apply_limit(finding: &mut Finding, changed: &str, run: &ProgramRun) {
    let place = format!(
        "{}:{}",
        run.file.display().to_string().replace('\\', "/"),
        run.line
    );
    finding.static_limit_kind = Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved);
    finding.evidence.push(format!(
        "The integration tests of this package run its built program ({place}). ripr does not follow a test into a program it starts, so it can't tell whether one of them reaches {changed}."
    ));
    super::replace_unresolved_reach_advice(
        finding,
        format!(
            "Check whether a test that runs the program ({place}) checks the changed behavior; ripr does not follow a test into a program it starts, so this limitation does not establish a missing test."
        ),
    );
}

/// Whether `file` is under a `src/` directory that no `tests/`, `examples/` or
/// `benches/` directory holds.
fn is_library_or_program_source(file: &Path) -> bool {
    file.components()
        .rev()
        .filter_map(|component| component.as_os_str().to_str())
        .find(|part| matches!(*part, "src" | "tests" | "examples" | "benches"))
        == Some("src")
}

/// The line of the first code in `source` that names a program Cargo built:
/// `env!("CARGO_BIN_EXE_name")`, or `cargo_bin` of `assert_cmd` and
/// `escargot`-style helpers called with the program's name.
fn program_name_line(source: &str) -> Option<usize> {
    const NAMES: [(&str, &str); 4] = [
        ("env!", "\"CARGO_BIN_EXE_"),
        ("cargo_bin", "\""),
        ("cargo_bin!", ""),
        ("cargo_bin_cmd!", ""),
    ];
    if !source.contains("CARGO_BIN_EXE_") && !source.contains("cargo_bin") {
        return None;
    }
    // Same byte offsets as `source`, with comments and texts blanked.
    let code = mask_comments_and_strings(source);
    NAMES
        .iter()
        .flat_map(|(name, argument)| {
            code.match_indices(name)
                .map(move |(at, _)| (at, name.len(), *argument))
        })
        .filter(|(at, len, argument)| {
            let before = code.get(..*at).and_then(|text| text.chars().next_back());
            !before.is_some_and(|c| c == '_' || c.is_alphanumeric())
                && code
                    .get(at + len..)
                    .is_some_and(|rest| rest.trim_start().starts_with('('))
                && source
                    .get(at + len..)
                    .and_then(|rest| rest.trim_start().strip_prefix('('))
                    .is_some_and(|rest| rest.trim_start().starts_with(argument))
        })
        .map(|(at, _, _)| at)
        .min()
        .and_then(|at| source.get(..at))
        .map(|before| before.matches('\n').count() + 1)
}
