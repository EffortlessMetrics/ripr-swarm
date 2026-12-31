//! End-to-end witness for the emptiness-guard rule (RIPR-SPEC-0158, #9619) and
//! the remainder guard that shares it (#12771): a
//! `text.len() == 0` guard has no literal boundary operand, so its infection
//! is read from the empty and non-empty rows the related tests feed it,
//! whether the rows are direct calls or a literal table loop. Rows on one side
//! only, other literals and unreadable rows keep the unknown reading. The
//! length may be that of a byte view of the caller's string literal
//! (`AsRef<[u8]>` behind `let data = data.as_ref();`).

use ripr::domain::StageState;
use ripr::{CheckInput, CheckOutput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    /// `lib` is the new `src/lib.rs` and `files` the other sources by path;
    /// `diff` changes one line of one of them.
    fn create(lib: &str, files: &[(&str, &str)], test: &str, diff: &str) -> Result<Self, String> {
        // A process-wide sequence, not the clock: parallel tests share one
        // `SystemTime` on some platforms.
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-empty-guard-{}-{sequence}",
            std::process::id()
        ));
        // Exclusive create, so `Drop` never removes a directory this run did
        // not make; the guard owns the root before any other write.
        std::fs::create_dir(&root)
            .map_err(|error| format!("create root directory failed: {error}"))?;
        let repo = Self { root };
        let root = &repo.root;
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create test directory failed: {error}"))?;
        let write = |path: &str, text: &str| {
            if let Some(parent) = root.join(path).parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {path} directory failed: {error}"))?;
            }
            std::fs::write(root.join(path), text)
                .map_err(|error| format!("write {path} failed: {error}"))
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"empty_guard\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write("src/lib.rs", lib)?;
        for (path, text) in files {
            write(path, text)?;
        }
        write("tests/it.rs", test)?;
        write("diff.patch", diff)?;
        Ok(repo)
    }

    fn check(&self) -> Result<CheckOutput, String> {
        check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn diff_at(path: &str, text: &str, new: &str, old: &str) -> Result<(String, usize), String> {
    let lines = text.lines().collect::<Vec<_>>();
    let mut matches = lines.iter().enumerate().filter(|(_, line)| **line == new);
    let (index, _) = matches
        .next()
        .ok_or_else(|| format!("{path} has no line {new:?}"))?;
    if matches.next().is_some() || index < 3 || index + 3 > lines.len() {
        return Err(format!(
            "{path} needs one {new:?} with three lines before and two after"
        ));
    }
    let context = |range: std::ops::Range<usize>| {
        lines[range]
            .iter()
            .map(|line| format!(" {line}\n"))
            .collect::<String>()
    };
    let start = index - 2;
    Ok((
        format!(
            "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n+++ b/{path}\n@@ -{start},6 +{start},6 @@\n{}-{old}\n+{new}\n{}",
            context(index - 3..index),
            context(index + 1..index + 3)
        ),
        index + 1,
    ))
}

/// The findings on the changed line of `src/lib.rs` after applying `old` -> `new`.
fn findings_on_changed_line(
    lib: &str,
    new: &str,
    old: &str,
    test: &str,
) -> Result<Vec<Finding>, String> {
    let (diff, line) = diff_at("src/lib.rs", lib, new, old)?;
    let repo = TempRepo::create(lib, &[], test, &diff)?;
    let output = repo.check()?;
    Ok(output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect())
}

fn lib_with(guard: &str) -> String {
    format!(
        "/// First letter.\n///\n/// Question mark for no name.\npub fn initial(name: &str) -> char {{\n{guard}        return '?';\n    }}\n    name.chars().next().unwrap_or('?').to_ascii_uppercase()\n}}\n\npub fn tail() {{}}\n"
    )
}

const OLD: &str = "    if name.is_empty() {";
const NEW: &str = "    if name.len() == 0 {";

fn guard_findings(new: &str, test: &str) -> Result<Vec<Finding>, String> {
    let findings = findings_on_changed_line(&lib_with(&format!("{new}\n")), new, OLD, test)?;
    let predicates = findings
        .into_iter()
        .filter(|finding| finding.probe.family.as_str() == "predicate")
        .collect::<Vec<_>>();
    assert!(!predicates.is_empty(), "no predicate finding");
    Ok(predicates)
}

fn infection_credited(findings: &[Finding]) -> bool {
    findings
        .iter()
        .any(|finding| finding.ripr.infect.state == StageState::Yes)
}

fn direct(calls: &[(&str, char)]) -> String {
    let body = calls
        .iter()
        .map(|(name, want)| format!("    assert_eq!(initial({name}), {want:?});\n"))
        .collect::<String>();
    format!("use empty_guard::initial;\n\n#[test]\nfn initials() {{\n{body}}}\n")
}

fn table(rows: &[(&str, char)], body: &str) -> String {
    let rows = rows
        .iter()
        .map(|(name, want)| format!("({name}, {want:?})"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "use empty_guard::initial;\n\n#[test]\nfn initials() {{\n    let cases = [{rows}];\n    for (name, want) in cases {{\n{body}    }}\n}}\n"
    )
}

const ASSERT_ROW: &str = "        assert_eq!(initial(name), want, \"{name:?}\");\n";
const BOTH_SIDES: &[(&str, char)] = &[("\"\"", '?'), ("\"ada\"", 'A'), ("\"Bob\"", 'B')];

#[test]
fn a_table_loop_with_an_empty_and_a_non_empty_row_credits_infection() -> Result<(), String> {
    let findings = guard_findings(NEW, &table(BOTH_SIDES, ASSERT_ROW))?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn direct_calls_with_an_empty_and_a_non_empty_input_credit_infection() -> Result<(), String> {
    let findings = guard_findings(NEW, &direct(&[("\"\"", '?'), ("\"ada\"", 'A')]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_not_empty_guard_with_both_kinds_of_row_credits_infection() -> Result<(), String> {
    let findings = guard_findings("    if name.len() != 0 {", &table(BOTH_SIDES, ASSERT_ROW))?;
    // `!= 0` with the same rows: the empty row and a non-empty row both sit on
    // the guard's two sides.
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn rows_that_are_all_empty_stay_unknown() -> Result<(), String> {
    let findings = guard_findings(NEW, &table(&[("\"\"", '?'), ("\"\"", '?')], ASSERT_ROW))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn rows_that_are_all_non_empty_stay_unknown() -> Result<(), String> {
    let findings = guard_findings(
        NEW,
        &table(&[("\"ada\"", 'A'), ("\"Bob\"", 'B')], ASSERT_ROW),
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_computed_cell_hides_the_rows_and_stays_unknown() -> Result<(), String> {
    let findings = guard_findings(
        NEW,
        &table(
            &[("String::new().as_str()", '?'), ("\"ada\"", 'A')],
            ASSERT_ROW,
        ),
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_char_cell_is_no_text_row_and_stays_unknown() -> Result<(), String> {
    let findings = guard_findings(NEW, &table(&[("'a'", 'A'), ("\"ada\"", 'A')], ASSERT_ROW))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_loop_that_skips_rows_stays_unknown() -> Result<(), String> {
    let body = "        if want == 'B' {\n            continue;\n        }\n        assert_eq!(initial(name), want, \"{name:?}\");\n";
    let findings = guard_findings(NEW, &table(BOTH_SIDES, body))?;
    // A loop that can leave a row early does not run every row, so the table
    // is unreadable and the guard keeps its unknown reading.
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_length_other_than_zero_stays_unknown() -> Result<(), String> {
    let findings = guard_findings("    if name.len() == 1 {", &table(BOTH_SIDES, ASSERT_ROW))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_weakly_asserted_call_of_the_owner_stays_unknown() -> Result<(), String> {
    // A weakly asserted call of the owner is not read as pinning the guard
    // (`idiom-result-empty-guard`), even when the table rows are strong.
    let test = format!(
        "{}\n#[test]\nfn one_letter() {{\n    assert!(initial(\"a\") == 'A' || true);\n    let _ = initial(\"b\");\n}}\n",
        table(BOTH_SIDES, ASSERT_ROW)
    );
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_compound_condition_stays_unknown() -> Result<(), String> {
    let findings = guard_findings(
        "    if name.len() == 0 || name == \"x\" {",
        &table(BOTH_SIDES, ASSERT_ROW),
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn one_unreadable_row_among_readable_ones_stays_unknown() -> Result<(), String> {
    let findings = guard_findings(
        NEW,
        &direct(&[("\"\"", '?'), ("\"ada\"", 'A'), ("unknown_name", 'X')]),
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_table_beside_an_unread_direct_call_stays_unknown() -> Result<(), String> {
    let test = format!(
        "{}\n#[test]\nfn other() {{\n    assert_eq!(initial(unknown_name), 'X');\n}}\n",
        table(BOTH_SIDES, ASSERT_ROW)
    );
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

/// The two-row table of `BOTH_SIDES` plus one extra line after the loop, in the
/// SAME test: two table rows and two owner calls would pass a bare count check.
fn two_row_table_then(extra: &str) -> String {
    let mut test = table(&BOTH_SIDES[..2], ASSERT_ROW);
    let end = test.rfind("}\n").unwrap_or(test.len());
    test.insert_str(end, extra);
    test
}

#[test]
fn a_table_and_an_unread_direct_call_in_the_same_test_stay_unknown() -> Result<(), String> {
    let test = two_row_table_then("    assert_eq!(initial(&make_name()), 'B');\n");
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_table_and_a_call_chain_holding_a_literal_stay_unknown() -> Result<(), String> {
    // `std::env::var("WHO")` is a runtime input; the cell reader takes the
    // literal inside it for the argument (#10484), so the row must not count.
    let test = two_row_table_then(
        "    assert_eq!(initial(&std::env::var(\"WHO\").unwrap_or_default()), 'B');\n",
    );
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_call_chain_holding_a_literal_stays_unknown_when_spaced_before_its_parentheses()
-> Result<(), String> {
    let test = two_row_table_then(
        "    assert_eq!(initial(&std::env::var (\"WHO\").unwrap_or_default ()), 'B');\n",
    );
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_table_in_one_test_and_a_call_chain_in_another_stay_unknown() -> Result<(), String> {
    let mut test = table(&BOTH_SIDES[..2], ASSERT_ROW);
    test.push_str(
        "\n#[test]\nfn from_env() {\n    assert_eq!(initial(&std::env::var(\"WHO\").unwrap_or_default()), 'B');\n}\n",
    );
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_table_and_a_converted_literal_call_still_credit() -> Result<(), String> {
    let test = two_row_table_then("    assert_eq!(initial(&\"Bob\".to_string()), 'B');\n");
    let findings = guard_findings(NEW, &test)?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_table_and_a_read_direct_call_in_the_same_test_still_credit() -> Result<(), String> {
    let test = two_row_table_then("    assert_eq!(initial(\"Bob\"), 'B');\n");
    let findings = guard_findings(NEW, &test)?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn an_unasserted_empty_call_is_no_input_row() -> Result<(), String> {
    let test = "use empty_guard::initial;\n\n#[test]\nfn initials() {\n    let _ = initial(\"\");\n    assert_eq!(initial(\"ada\"), 'A');\n    assert_eq!(initial(\"Bob\"), 'B');\n}\n";
    let findings = guard_findings(NEW, test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_grouped_callee_holding_a_literal_stays_unknown() -> Result<(), String> {
    let test = two_row_table_then("    assert_eq!(initial(&(make_name)(\"Bob\")), 'B');\n");
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_turbofish_call_holding_a_literal_stays_unknown() -> Result<(), String> {
    let test = two_row_table_then("    assert_eq!(initial(&make_name::<u8>(\"Bob\")), 'B');\n");
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_macro_call_holding_a_literal_stays_unknown() -> Result<(), String> {
    let test = two_row_table_then("    assert_eq!(initial(&format!(\"{}\", \"Bob\")), 'B');\n");
    let findings = guard_findings(NEW, &test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_discarded_empty_call_on_the_assertion_line_is_no_input_row() -> Result<(), String> {
    let test = "use empty_guard::initial;\n\n#[test]\nfn initials() {\n    let _ = initial(\"\"); assert_eq!(initial(\"ada\"), 'A');\n    assert_eq!(initial(\"Bob\"), 'B');\n}\n";
    let findings = guard_findings(NEW, test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_loop_that_breaks_returns_or_propagates_stays_unknown() -> Result<(), String> {
    for exit in ["break;", "return;"] {
        let body = format!(
            "        if want == 'B' {{\n            {exit}\n        }}\n        assert_eq!(initial(name), want, \"{{name:?}}\");\n"
        );
        let findings = guard_findings(NEW, &table(BOTH_SIDES, &body))?;
        assert!(!infection_credited(&findings), "{exit}: {findings:?}");
    }
    Ok(())
}

#[test]
fn a_weak_assertion_alone_is_no_input_row() -> Result<(), String> {
    // No discarded call: only the weak `|| true` assertion separates the rows.
    let test = "use empty_guard::initial;\n\n#[test]\nfn initials() {\n    assert!(initial(\"\") == ' ' || true);\n    assert_eq!(initial(\"Bob\"), 'B');\n}\n";
    let findings = guard_findings(NEW, test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_table_loop_that_propagates_an_error_stays_unknown() -> Result<(), String> {
    // `?` can leave the test before later rows run, like `return`.
    let fallible = "use empty_guard::initial;\n\n#[test]\nfn initials() -> Result<(), ()> {\n    let cases = [(\"\", '?'), (\"ada\", 'A'), (\"Bob\", 'B')];\n    for (name, want) in cases {\n        might_fail()?;\n        assert_eq!(initial(name), want);\n    }\n    Ok(())\n}\n\nfn might_fail() -> Result<(), ()> {\n    Ok(())\n}\n";
    let findings = guard_findings(NEW, fallible)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    // The same fallible table without the `?` statement still credits.
    let plain = fallible.replace("        might_fail()?;\n", "");
    let findings = guard_findings(NEW, &plain)?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

// Remainder guards (#12771): `text.len() % K == R` reads its rows on the same
// terms as the emptiness guard.

const EVEN: &str = "    if name.len() % 2 == 0 {";

#[test]
fn a_remainder_guard_with_a_row_on_each_side_credits_infection() -> Result<(), String> {
    // "ab" has remainder 0 and "ada" remainder 1.
    let findings = guard_findings(EVEN, &direct(&[("\"ab\"", '?'), ("\"ada\"", 'A')]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    let findings = guard_findings(
        "    if name.len() % 2 != 0 {",
        &direct(&[("\"ab\"", 'A'), ("\"ada\"", '?')]),
    )?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_remainder_guard_with_rows_on_one_side_stays_unknown() -> Result<(), String> {
    let odd = [("\"ada\"", 'A'), ("\"b\"", 'B')];
    let findings = guard_findings(EVEN, &direct(&odd))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    // `is_empty()` was false for both even rows, so each tells the versions
    // apart by itself (#21321).
    let even = [("\"ab\"", '?'), ("\"abcd\"", '?')];
    let findings = guard_findings(EVEN, &direct(&even))?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_remainder_guard_no_row_lands_on_stays_unknown() -> Result<(), String> {
    // Lengths 2 and 3 are both off `% 4 == 0`, and no length gives `% 2 == 2`.
    for guard in [
        "    if name.len() % 4 == 0 {",
        "    if name.len() % 2 == 2 {",
    ] {
        let findings = guard_findings(guard, &direct(&[("\"ab\"", 'A'), ("\"ada\"", 'A')]))?;
        assert!(!infection_credited(&findings), "{guard}: {findings:?}");
    }
    Ok(())
}

#[test]
fn a_remainder_of_anything_but_one_plain_length_stays_unknown() -> Result<(), String> {
    // A length in a sum is evaluated at each call instead (#21321).
    let sum = "    if (name.len() + 1) % 2 == 0 {";
    let findings = guard_findings(sum, &direct(&[("\"ab\"", 'A'), ("\"ada\"", '?')]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    let findings = guard_findings(sum, &direct(&[("\"ab\"", 'A'), ("\"cdef\"", 'C')]))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    // Every length is a multiple of one, where `is_empty()` was false.
    let always = "    if name.len() % 1 == 0 {";
    let findings = guard_findings(always, &direct(&[("\"ab\"", '?')]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    // The trimmed text is evaluated at each call: `"ab"` was not empty, and
    // its length is even.
    let trimmed = "    if name.trim().len() % 2 == 0 {";
    let findings = guard_findings(trimmed, &direct(&[("\"ab\"", '?'), ("\"ada\"", 'A')]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    let findings = guard_findings(trimmed, &direct(&[("\"ada\"", 'A')]))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    let joined = "    if name.len() % 2 == 0 && name != \"x\" {";
    let findings = guard_findings(joined, &direct(&[("\"ab\"", '?'), ("\"ada\"", 'A')]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    let findings = guard_findings(joined, &direct(&[("\"ada\"", 'A')]))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_remainder_guard_with_an_unasserted_row_stays_unknown() -> Result<(), String> {
    let test = "use empty_guard::initial;\n\n#[test]\nfn initials() {\n    let _ = initial(\"ab\");\n    assert_eq!(initial(\"ada\"), 'A');\n}\n";
    let findings = guard_findings(EVEN, test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_raw_string_row_is_not_read_as_its_cooked_text() -> Result<(), String> {
    // `r"\n"` is two bytes, so both rows are even, where the odd guard answers
    // as `is_empty()` did. Read from its first quote it would be the one-byte
    // `"\n"` and look odd.
    let findings = guard_findings(
        "    if name.len() % 2 != 0 {",
        &direct(&[("r\"\\n\"", '\\'), ("\"ab\"", 'A')]),
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    // A raw string that spells the same value cooked is still a row.
    let findings = guard_findings(EVEN, &direct(&[("r\"ab\"", '?'), ("\"ada\"", 'A')]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_raw_string_row_is_not_on_an_ordering_boundary_its_cooked_text_would_be() -> Result<(), String>
{
    // `r"\n"` has length 2, off the `< 1` boundary; the cooked `"\n"` has
    // length 1 and would sit on it.
    let findings = guard_findings(
        "    if name.len() < 1 {",
        &direct(&[("r\"\\n\"", '\\'), ("\"ada\"", 'A')]),
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

/// A `Result` owner, so the assertion's expected side spells `Ok(..)` and
/// `Err(..)` after the owner call.
fn checked_findings(test: &str) -> Result<Vec<Finding>, String> {
    let new = "    if name.len() % 2 != 0 {";
    let lib = format!(
        "/// Half the length.\n///\n/// Odd lengths are refused.\npub fn checked(name: &str) -> Result<usize, usize> {{\n{new}\n        return Err(1);\n    }}\n    Ok(name.len() / 2)\n}}\n\npub fn tail() {{}}\n"
    );
    let findings = findings_on_changed_line(&lib, new, "    if name.len() % 2 == 1 {", test)?;
    let predicates = findings
        .into_iter()
        .filter(|finding| finding.probe.family.as_str() == "predicate")
        .collect::<Vec<_>>();
    assert!(!predicates.is_empty(), "no predicate finding");
    Ok(predicates)
}

#[test]
fn an_expected_value_spelled_as_a_call_is_not_an_owner_argument() -> Result<(), String> {
    // `Ok(1)` and `Err(1)` follow the owner call's closing parenthesis: they
    // are the assertion's expected side, not an argument that runs a call.
    let test = "use empty_guard::checked;\n\n#[test]\nfn halves() {\n    assert_eq!(checked(\"ab\"), Ok(1));\n    assert_eq!(checked(\"ada\"), Err(1));\n}\n";
    let findings = checked_findings(test)?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_call_inside_the_owner_argument_still_stays_unknown() -> Result<(), String> {
    let test = "use empty_guard::checked;\n\n#[test]\nfn halves() {\n    assert_eq!(checked(\"ab\"), Ok(1));\n    assert_eq!(checked(&std::env::var(\"WHO\").unwrap_or_default()), Err(1));\n}\n";
    let findings = checked_findings(test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

fn direct_text(calls: &[(&str, &str)]) -> String {
    let body = calls
        .iter()
        .map(|(name, want)| format!("    assert_eq!(initial({name}), {want});\n"))
        .collect::<String>();
    format!("use empty_guard::initial;\n\n#[test]\nfn initials() {{\n{body}}}\n")
}

fn table_text(rows: &[(&str, &str)]) -> String {
    let rows = rows
        .iter()
        .map(|(name, want)| format!("({name}, {want})"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "use empty_guard::initial;\n\n#[test]\nfn initials() {{\n    let cases = [{rows}];\n    for (name, want) in cases {{\n{ASSERT_ROW}    }}\n}}\n"
    )
}

fn test_with(body: &str) -> String {
    format!("use empty_guard::initial;\n\n#[test]\nfn initials() {{\n{body}}}\n")
}

fn assert_withheld(test: &str, label: &str) -> Result<(), String> {
    for guard in [NEW, "    if name.len() != 0 {"] {
        let findings = guard_findings(guard, test)?;
        assert!(
            !infection_credited(&findings),
            "{label} ({guard}): {findings:?}"
        );
    }
    Ok(())
}

fn assert_credited(test: &str, label: &str) -> Result<(), String> {
    let findings = guard_findings(NEW, test)?;
    assert!(infection_credited(&findings), "{label}: {findings:?}");
    Ok(())
}

#[test]
fn direct_calls_asserted_at_one_value_on_both_sides_stay_unknown() -> Result<(), String> {
    // #19477: both rows expect `'?'`, so the guard negated, forced either way
    // or untouched passes this test at runtime.
    assert_withheld(&direct(&[("\"\"", '?'), ("\"?a\"", '?')]), "direct")
}

#[test]
fn a_table_asserted_at_one_value_on_both_sides_stays_unknown() -> Result<(), String> {
    assert_withheld(
        &table(&[("\"\"", '?'), ("\"?a\"", '?')], ASSERT_ROW),
        "table",
    )
}

#[test]
fn one_differing_pair_among_agreeing_rows_still_credits() -> Result<(), String> {
    let rows = [("\"\"", '?'), ("\"?a\"", '?'), ("\"ada\"", 'A')];
    assert_credited(&direct(&rows), "direct")?;
    assert_credited(&table(&rows, ASSERT_ROW), "table")
}

#[test]
fn an_expected_value_on_the_left_of_the_assertion_still_credits() -> Result<(), String> {
    let test = "use empty_guard::initial;\n\n#[test]\nfn initials() {\n    assert_eq!('?', initial(\"\"));\n    assert_eq!('A', initial(\"ada\"));\n}\n";
    assert_credited(test, "left")
}

#[test]
fn spellings_of_one_value_are_shown_equal_and_stay_unknown() -> Result<(), String> {
    // `'?'` is `'\u{3f}'`; `1` is `1u8` is `0x1`; `"a"` is `r"a"` and
    // `r#"a"#`; `"don't"` holds the other quote kind, as `'"'` does: each
    // pair is one value in two spellings, so the rows are shown to agree.
    for (empty_want, other_want) in [
        ("'?'", "'\\u{3f}'"),
        ("\"a\"", "r\"a\""),
        ("\"a\"", "r#\"a\"#"),
        ("\"don't\"", "\"don\\'t\""),
        ("'\"'", "'\\x22'"),
        ("\"a\"", "\"\\u{61}\""),
        ("1", "0x1"),
        ("1", "1u8"),
        ("('?')", "'?'"),
    ] {
        let label = format!("{empty_want}/{other_want}");
        assert_withheld(
            &direct_text(&[("\"\"", empty_want), ("\"ada\"", other_want)]),
            &label,
        )?;
        assert_withheld(
            &table_text(&[("\"\"", empty_want), ("\"ada\"", other_want)]),
            &format!("table {label}"),
        )?;
    }
    Ok(())
}

#[test]
fn one_spelling_that_is_no_literal_is_not_shown_equal() -> Result<(), String> {
    // One spelling can hold two values: a `let` evaluated on each loop turn
    // and a string whose inner spaces differ are both real discriminators.
    let looped = test_with(
        "    for (input, expected) in [(\"\", '?'), (\"ada\", 'A')] {\n        let want = expected;\n        assert_eq!(initial(input), want);\n    }\n",
    );
    assert_credited(&looped, "let in a loop body")?;
    for (empty_want, other_want) in [("\"  \"", "\" \""), ("r\"a  b\"", "r\"a b\"")] {
        let label = format!("{empty_want}/{other_want}");
        assert_credited(
            &direct_text(&[("\"\"", empty_want), ("\"ada\"", other_want)]),
            &label,
        )?;
        assert_credited(
            &table_text(&[("\"\"", empty_want), ("\"ada\"", other_want)]),
            &format!("table {label}"),
        )?;
    }
    Ok(())
}

#[test]
fn a_debug_assert_eq_row_asserted_at_one_value_stays_unknown() -> Result<(), String> {
    let test = test_with(
        "    debug_assert_eq!(initial(\"\"), '?');\n    debug_assert_eq!(initial(\"ada\"), '?');\n",
    );
    assert_withheld(&test, "debug_assert_eq")
}

#[test]
fn an_identifier_rebound_between_the_asserts_still_credits() -> Result<(), String> {
    let rebound = test_with(
        "    let want = '?';\n    assert_eq!(initial(\"\"), want);\n    let want = 'A';\n    assert_eq!(initial(\"ada\"), want);\n",
    );
    assert_credited(&rebound, "shadowed let")?;
    let mutated = test_with(
        "    let mut want = '?';\n    assert_eq!(initial(\"\"), want);\n    want = 'A';\n    assert_eq!(initial(\"ada\"), want);\n",
    );
    assert_credited(&mutated, "mut")?;
    let looped = test_with(
        "    for want in ['?', 'A'] {\n        assert_eq!(initial(\"\"), want);\n        assert_eq!(initial(\"ada\"), want);\n    }\n",
    );
    assert_credited(&looped, "loop variable")
}

#[test]
fn expected_values_that_differ_or_are_not_shown_equal_still_credit() -> Result<(), String> {
    // A call or a variable on the expected side may be one value on both
    // sides, but nothing shows it, so the main reading credits.
    for (empty_want, other_want) in [
        ("'?'", "other"),
        ("a", "b"),
        ("Kind::Empty", "Kind::Full"),
        ("1.0", "1.5"),
        ("(0, false)", "(1, true)"),
        ("String::from(\"\")", "String::from(\"ada\")"),
        ("\"\".to_string()", "\"A\".to_string()"),
        ("u8::MAX", "0"),
        ("NONE", "1"),
        ("vec![]", "vec![1]"),
        ("'?'", "'\\u{41}'"),
        ("1", "0x2"),
        ("','", "')'"),
        ("'\\''", "'?'"),
        ("'\\n'", "'?'"),
        ("&'?'", "&'A'"),
        ("('?')", "('A')"),
    ] {
        let label = format!("{empty_want}/{other_want}");
        assert_credited(
            &direct_text(&[("\"\"", empty_want), ("\"ada\"", other_want)]),
            &label,
        )?;
        // A table cell that is not a plain literal makes the table unread,
        // which main never credited either.
        let unread = |want: &str| {
            !want
                .starts_with(|ch: char| ch.is_ascii_digit() || matches!(ch, '\'' | '"' | '(' | '&'))
                || want.contains("::")
                || want.contains(".to_")
        };
        if unread(empty_want) || unread(other_want) {
            continue;
        }
        assert_credited(
            &table_text(&[("\"\"", empty_want), ("\"ada\"", other_want)]),
            &format!("table {label}"),
        )?;
    }
    Ok(())
}

#[test]
fn different_let_bound_values_still_credit() -> Result<(), String> {
    let test = test_with(
        "    let none = '?';\n    let some = 'A';\n    assert_eq!(initial(\"\"), none);\n    assert_eq!(initial(\"ada\"), some);\n",
    );
    assert_credited(&test, "two lets")
}

#[test]
fn different_plain_literals_of_each_kind_still_credit() -> Result<(), String> {
    for (empty_want, other_want) in [
        ("'?'", "'A'"),
        ("\"none\"", "\"some\""),
        ("0", "1"),
        ("0", "-1i32"),
        ("false", "true"),
    ] {
        let label = format!("{empty_want}/{other_want}");
        assert_credited(
            &direct_text(&[("\"\"", empty_want), ("\"ada\"", other_want)]),
            &label,
        )?;
    }
    Ok(())
}

#[test]
fn a_remainder_guard_with_one_expected_value_on_both_sides_is_withheld() -> Result<(), String> {
    // "??" has remainder 0 and "?ad" remainder 1, and both rows expect '?':
    // the guard negated, forced either way or left alone passes the test.
    let test = direct_text(&[("\"??\"", "'?'"), ("\"?ad\"", "'?'")]);
    for guard in [EVEN, "    if name.len() % 2 != 0 {"] {
        let findings = guard_findings(guard, &test)?;
        assert!(!infection_credited(&findings), "{guard}: {findings:?}");
    }
    let findings = guard_findings(
        EVEN,
        &table_text(&[("\"??\"", "'?'"), ("\"?ad\"", "'\\u{3f}'")]),
    )?;
    assert!(!infection_credited(&findings), "table: {findings:?}");
    Ok(())
}

#[test]
fn a_remainder_guard_with_differing_expected_values_keeps_the_credit() -> Result<(), String> {
    let findings = guard_findings(EVEN, &direct_text(&[("\"ab\"", "'?'"), ("\"ada\"", "'A'")]))?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn agreeing_rows_name_the_agreement_instead_of_asking_for_inputs() -> Result<(), String> {
    // The tests already pass inputs on both sides; the unknown says the
    // expected values agree rather than asking for literal inputs.
    let findings = guard_findings(NEW, &direct_text(&[("\"\"", "'?'"), ("\"?a\"", "'?'")]))?;
    assert!(!infection_credited(&findings), "{findings:?}");
    let summary = &findings[0].ripr.infect.summary;
    assert!(
        summary.contains("every one asserts the same expected value"),
        "{summary}"
    );
    assert!(!summary.contains("passes literal inputs"), "{summary}");
    // Rows on one side only keep the request for an input on the other.
    let findings = guard_findings(NEW, &direct_text(&[("\"ab\"", "'A'"), ("\"cd\"", "'C'")]))?;
    let summary = &findings[0].ripr.infect.summary;
    assert!(!summary.contains("same expected value"), "{summary}");
    Ok(())
}

const ODD: &str = "    if data.len() % 2 != 0 {";

/// A `Result` owner over bytes. `signature` and `prelude` spell how the
/// owner comes to hold `data`; `test` is the integration test file.
fn byte_findings(signature: &str, prelude: &str, test: &str) -> Result<Vec<Finding>, String> {
    let lib = format!(
        "/// Half the length.\n///\n/// Odd lengths are refused.\n{signature} {{\n{prelude}{ODD}\n        return Err(1);\n    }}\n    Ok(data.len() / 2)\n}}\n\npub fn tail() {{}}\n"
    );
    let findings = findings_on_changed_line(&lib, ODD, "    if data.len() % 2 == 1 {", test)?;
    let predicates = findings
        .into_iter()
        .filter(|finding| finding.probe.family.as_str() == "predicate")
        .collect::<Vec<_>>();
    assert!(!predicates.is_empty(), "no predicate finding");
    Ok(predicates)
}

const AS_REF: &str = "pub fn decode<T: AsRef<[u8]>>(data: T) -> Result<usize, u8>";
const SHADOW: &str = "    let data = data.as_ref();\n";
const BYTE_ROWS: &str = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    assert_eq!(decode(\"6b\"), Ok(1));\n    assert_eq!(decode(\"6\"), Err(1));\n}\n";

#[test]
fn a_byte_view_of_the_callers_literal_credits_infection() -> Result<(), String> {
    // `T: AsRef<[u8]>` behind `let data = data.as_ref();` has the byte length
    // of the string literal the test passes.
    let findings = byte_findings(AS_REF, SHADOW, BYTE_ROWS)?;
    assert!(infection_credited(&findings), "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|finding| finding.ripr.reveal.discriminate.state == StageState::Yes),
        "the string rows pair with their assertions: {findings:?}"
    );
    Ok(())
}

#[test]
fn byte_string_rows_pair_like_string_rows_when_both_sides_are_asserted() -> Result<(), String> {
    // `AsRef<[u8]>` views read byte-string arguments like string literals (#19887).
    let rows = BYTE_ROWS.replace("decode(\"6\")", "decode(b\"6\")");
    let findings = byte_findings(AS_REF, SHADOW, &rows)?;
    assert!(infection_credited(&findings), "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|finding| finding.ripr.reveal.discriminate.state == StageState::Yes),
        "byte-string rows pair with their assertions: {findings:?}"
    );
    // A mixed spelling on the two rows still credits when both sides assert.
    let rows = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    assert_eq!(decode(b\"6b\"), Ok(1));\n    assert_eq!(decode(\"6\"), Err(1));\n}\n";
    let findings = byte_findings(AS_REF, SHADOW, rows)?;
    assert!(infection_credited(&findings), "{findings:?}");
    // A byte string the assertion expects is not an owner argument.
    let rows = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    assert_eq!(decode(\"6b\").map(|_| b\"k\"), Ok(b\"k\"));\n    assert_eq!(decode(\"6\"), Err(1));\n}\n";
    let findings = byte_findings(AS_REF, SHADOW, rows)?;
    assert!(infection_credited(&findings), "{findings:?}");
    // A plain byte slice takes only byte rows, so it is not read.
    let slice = "pub fn decode(data: &[u8]) -> Result<usize, u8>";
    let rows = BYTE_ROWS.replace("decode(\"", "decode(b\"");
    let findings = byte_findings(slice, "", &rows)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_byte_view_ripr_cannot_follow_stays_unknown() -> Result<(), String> {
    for (signature, prelude) in [
        // A second statement moves the view before the guard reads it.
        (
            AS_REF,
            "    let data = data.as_ref();\n    let data = &data[1..];\n",
        ),
        // A second bound is not the one shape read here.
        (
            "pub fn decode<T: AsRef<[u8]> + Copy>(data: T) -> Result<usize, u8>",
            SHADOW,
        ),
        // Another conversion is not the caller's bytes.
        (
            "pub fn decode<T: Into<Vec<u8>>>(data: T) -> Result<usize, u8>",
            "    let data: Vec<u8> = data.into();\n",
        ),
        // A `where` clause may bound the parameter further.
        (
            "pub fn decode<T: AsRef<[u8]>>(data: T) -> Result<usize, u8>\nwhere\n    T: Copy,",
            SHADOW,
        ),
    ] {
        let findings = byte_findings(signature, prelude, BYTE_ROWS)?;
        assert!(
            !infection_credited(&findings),
            "{signature} {prelude}: {findings:?}"
        );
    }
    Ok(())
}

#[test]
fn a_byte_view_row_that_is_not_one_literal_stays_unknown() -> Result<(), String> {
    for odd in ["[1, 2, 3]", "&\"6b6\"[..]", "\"6\".to_uppercase()"] {
        let rows = BYTE_ROWS.replace("\"6\"", odd);
        let findings = byte_findings(AS_REF, SHADOW, &rows)?;
        assert!(!infection_credited(&findings), "{odd}: {findings:?}");
    }
    Ok(())
}

#[test]
fn an_argument_that_selects_part_of_a_literal_is_no_row() -> Result<(), String> {
    // Each second argument is empty at run time, so both rows sit on the
    // empty side; read as the first literal written it would look non-empty.
    for part in [
        "&\"a\"[1..]",
        "if true { \"\" } else { \"a\" }",
        "(\"a\", \"\").1",
    ] {
        let test = format!(
            "use empty_guard::initial;\n\n#[test]\nfn initials() {{\n    assert_eq!(initial(\"\"), '?');\n    assert_eq!(initial({part}), '?');\n}}\n"
        );
        let findings = guard_findings(NEW, &test)?;
        assert!(!infection_credited(&findings), "{part}: {findings:?}");
    }
    Ok(())
}

#[test]
fn a_smoke_row_beside_asserted_rows_on_both_sides_still_credits() -> Result<(), String> {
    // `decode("6b6b").unwrap();` pins no value. It is read, and it takes
    // nothing from the two asserted rows.
    let test = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    decode(\"6b6b\").unwrap();\n    assert_eq!(decode(\"6b\"), Ok(1));\n    assert_eq!(decode(\"6\"), Err(1));\n}\n";
    let findings = byte_findings(AS_REF, SHADOW, test)?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_smoke_row_is_no_side_of_the_guard() -> Result<(), String> {
    // The only even row is the smoke one, so no asserted row sits there.
    let test = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    decode(\"6b\").unwrap();\n    assert_eq!(decode(\"6\"), Err(1));\n}\n";
    let findings = byte_findings(AS_REF, SHADOW, test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    // A smoke row ripr cannot read still withholds the credit.
    let test = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    decode(std::env::var(\"WHO\").unwrap_or_default()).unwrap();\n    assert_eq!(decode(\"6b\"), Ok(1));\n    assert_eq!(decode(\"6\"), Err(1));\n}\n";
    let findings = byte_findings(AS_REF, SHADOW, test)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn two_arg_owner_wrapped_odd_length_pairs_in_inline_tests() -> Result<(), String> {
    let guard = "    if data.len() % 2 != 0 {";
    let lib = format!(
        "pub fn decode_to_slice(data: &[u8], out: &mut [u8]) -> Result<(), u8> {{\n    if data.len() / 2 > out.len() {{\n        return Err(2);\n    }}\n{guard}\n        return Err(1);\n    }}\n    Ok(())\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn halves() {{\n        let mut even = [0u8; 4];\n        decode_to_slice(b\"6b6b6b6b\", &mut even).unwrap();\n        let mut odd = [0u8; 4];\n        assert_eq!(\n            decode_to_slice(b\"6\", &mut odd),\n            Err(1)\n        );\n    }}\n}}\n"
    );
    let findings = findings_on_changed_line(&lib, guard, "    if data.len() % 2 == 1 {", "")?;
    assert!(
        findings.iter().any(|finding| {
            finding.probe.family.as_str() == "predicate"
                && finding.ripr.reveal.discriminate.state == StageState::Yes
        }),
        "two-arg wrapped odd row must pair: {findings:?}"
    );
    Ok(())
}

#[test]
fn inline_cfg_test_module_wrapped_assertion_pairs() -> Result<(), String> {
    let lib = format!(
        "/// Half the length.\npub fn decode<T: AsRef<[u8]>>(data: T) -> Result<usize, u8> {{\n{SHADOW}{ODD}\n        return Err(1);\n    }}\n    Ok(data.len() / 2)\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn halves() {{\n        assert_eq!(decode(b\"6b\"), Ok(1));\n        assert_eq!(\n            decode(b\"6\"),\n            Err(1)\n        );\n    }}\n}}\n"
    );
    let findings = findings_on_changed_line(&lib, ODD, "    if data.len() % 2 == 1 {", "")?;
    let predicates: Vec<_> = findings
        .iter()
        .filter(|f| f.probe.family.as_str() == "predicate")
        .collect();
    assert!(
        predicates
            .iter()
            .any(|f| f.ripr.reveal.discriminate.state == StageState::Yes),
        "inline #[cfg(test)] wrapped rows must pair: {findings:?}"
    );
    Ok(())
}

#[test]
fn materialized_rust_hex_decode_to_slice_odd_credits() -> Result<(), String> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/ripr/verdict-corpus/rust/hex-decode-slice-odd");
    let diff = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rust-verdict-corpus/cases/hex-decode-slice-odd.diff");
    if !root.is_dir() {
        return Ok(());
    }
    let output = check_workspace(CheckInput {
        root,
        diff_file: Some(diff),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let predicate = output
        .findings
        .into_iter()
        .find(|finding| {
            finding.probe.family.as_str() == "predicate" && finding.probe.location.line == 324
        })
        .ok_or_else(|| "missing changed predicate on decode_to_slice guard".to_string())?;
    assert_eq!(
        predicate.ripr.reveal.discriminate.state,
        StageState::Yes,
        "{predicate:?}"
    );
    Ok(())
}

#[test]
fn smoke_rows_beside_wrapped_byte_assertion_still_pair() -> Result<(), String> {
    let test = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    decode(b\"6b6b6b6b\").unwrap();\n    assert_eq!(decode(b\"6b\"), Ok(1));\n    assert_eq!(\n        decode(b\"6\"),\n        Err(1)\n    );\n}\n";
    let findings = byte_findings(AS_REF, SHADOW, test)?;
    assert!(
        findings
            .iter()
            .any(|finding| finding.ripr.reveal.discriminate.state == StageState::Yes),
        "smoke rows beside a wrapped odd row must still pair: {findings:?}"
    );
    Ok(())
}

#[test]
fn a_row_inside_a_wrapped_assertion_counts_with_its_assertion() -> Result<(), String> {
    let test = "use empty_guard::decode;\n\n#[test]\nfn halves() {\n    assert_eq!(decode(\"6b\"), Ok(1));\n    assert_eq!(\n        decode(\"6\"),\n        Err(1)\n    );\n}\n";
    let findings = byte_findings(AS_REF, SHADOW, test)?;
    assert!(infection_credited(&findings), "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|finding| finding.ripr.reveal.discriminate.state == StageState::Yes),
        "wrapped assertion must pair with boundary input: {findings:?}"
    );
    Ok(())
}

/// A trait method on `Vec<u8>` beside the same method on arrays, with the
/// tests inline so the type names are the file's own.
fn associated_findings(rows: &str) -> Result<Vec<Finding>, String> {
    associated_findings_with("", rows)
}

/// [`associated_findings`] with further items in the library file.
fn associated_findings_with(items: &str, rows: &str) -> Result<Vec<Finding>, String> {
    let new = "        if name.len() % 2 != 0 {";
    let lib = format!(
        "pub trait Half: Sized {{\n    fn half(name: &str) -> Result<usize, u8>;\n}}\n\nimpl Half for Vec<u8> {{\n    fn half(name: &str) -> Result<usize, u8> {{\n{new}\n            return Err(1);\n        }}\n        Ok(name.len() / 2)\n    }}\n}}\n\nimpl<const N: usize> Half for [u8; N] {{\n    fn half(_name: &str) -> Result<usize, u8> {{\n        Ok(N)\n    }}\n}}\n\n{items}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    type Bytes = Vec<u8>;\n\n    #[test]\n    fn halves() {{\n{rows}    }}\n}}\n"
    );
    let findings = findings_on_changed_line(&lib, new, "        if name.len() % 2 == 1 {", "")?;
    let predicates = findings
        .into_iter()
        .filter(|finding| finding.probe.family.as_str() == "predicate")
        .collect::<Vec<_>>();
    assert!(!predicates.is_empty(), "no predicate finding");
    Ok(predicates)
}

#[test]
fn an_associated_owner_reads_only_rows_spelled_on_its_own_type() -> Result<(), String> {
    // Both sides come from `Vec::half`; the array row is another method.
    let findings = associated_findings(
        "        assert_eq!(Vec::half(\"ab\"), Ok(1));\n        assert_eq!(Vec::half(\"ada\"), Err(1));\n        assert_eq!(<[u8; 2] as Half>::half(\"ada\"), Ok(2));\n",
    )?;
    assert!(infection_credited(&findings), "{findings:?}");
    // The even row is the array method's, so `Vec::half` has one side only.
    let findings = associated_findings(
        "        assert_eq!(<[u8; 1] as Half>::half(\"ab\"), Ok(1));\n        assert_eq!(Vec::half(\"ada\"), Err(1));\n",
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    // An alias may or may not be the owner's type: not read.
    let findings = associated_findings(
        "        assert_eq!(Bytes::half(\"ab\"), Ok(1));\n        assert_eq!(Vec::half(\"ada\"), Err(1));\n",
    )?;
    assert!(!infection_credited(&findings), "{findings:?}");
    Ok(())
}

#[test]
fn a_blanket_impl_of_the_method_keeps_an_associated_owner_unknown() -> Result<(), String> {
    // `Vec::half` may be `Halve::half` through the blanket impl, depending on
    // which trait the test imports.
    let blanket = "pub trait Halve {\n    fn half(name: &str) -> Result<usize, u8>;\n}\n\nimpl<T: Default> Halve for T {\n    fn half(_name: &str) -> Result<usize, u8> {\n        Ok(0)\n    }\n}\n\n";
    let rows = "        assert_eq!(Vec::half(\"ab\"), Ok(1));\n        assert_eq!(Vec::half(\"ada\"), Err(1));\n";
    let findings = associated_findings_with(blanket, rows)?;
    assert!(!infection_credited(&findings), "{findings:?}");
    // The same method on another named type is no rival.
    let named = "pub struct Other;\n\nimpl Half for Other {\n    fn half(_name: &str) -> Result<usize, u8> {\n        Ok(0)\n    }\n}\n\n";
    let findings = associated_findings_with(named, rows)?;
    assert!(infection_credited(&findings), "{findings:?}");
    Ok(())
}
