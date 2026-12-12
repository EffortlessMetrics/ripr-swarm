//! Public-API controls for the rstest case-by-table expansion budget (#18002).
//!
//! Each rstest `#[case]` runs every row of a constant-row `for` table, so the
//! owner call reads their product. Past 4096 rows the call contributes no
//! rows; the boundary must then read `infection_unknown` with the budget named,
//! never a `weakly_exposed` missing-boundary gap built from the other calls'
//! rows while the dropped rows held the boundary input.

use super::Scratch;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn at_least(amount: u32, threshold: u32) -> bool {
-    amount > threshold
+    amount >= threshold
 }
";

/// A library whose rstest test crosses `cases` `#[case]` rows (starting at
/// `first_case`) with a 64-row threshold table `37..=100`, beside a plain
/// test whose one call is `plain_call`.
fn source(first_case: u32, cases: u32, plain_call: &str) -> String {
    let attrs = (first_case..first_case + cases)
        .map(|case| format!("    #[case({case})]\n"))
        .collect::<String>();
    let table = (37..=100)
        .map(|row: u32| row.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "pub fn at_least(amount: u32, threshold: u32) -> bool {{
    amount >= threshold
}}
#[cfg(test)]
mod tests {{
    use super::*;
    use rstest::rstest;
    #[rstest]
{attrs}    fn case_by_table(#[case] amount: u32) {{
        for threshold in [{table}] {{
            assert_eq!(at_least(amount, threshold), amount >= threshold);
        }}
    }}
    #[test]
    fn plain() {{
        {plain_call}
    }}
}}
"
    )
}

#[test]
fn case_by_table_past_its_budget_reads_unknown_not_a_missing_boundary() -> Result<(), String> {
    // (case, first #[case] value, #[case] count, plain call, expected class)
    // 64 x 64 = 4096 rows is the whole budget; 65 x 64 = 4160 is past it.
    // Cases from 100 put `amount == threshold == 100` in the product; cases
    // from 200 never meet the table's largest threshold.
    const OFF: &str = "assert!(!at_least(5, 7));";
    // A boundary row another call reads is real evidence, so it still
    // credits the boundary past the budget.
    const ON: &str = "assert!(at_least(7, 7));";
    let cases = [
        ("at_budget_with_boundary_row", 100, 64, OFF, None),
        (
            "at_budget_without_boundary_row",
            200,
            64,
            OFF,
            Some(ExposureClass::WeaklyExposed),
        ),
        (
            "past_budget_with_boundary_row",
            100,
            65,
            OFF,
            Some(ExposureClass::InfectionUnknown),
        ),
        ("past_budget_beside_a_read_boundary_row", 200, 65, ON, None),
    ];
    for (case, first_case, count, plain_call, expected) in cases {
        let scratch = Scratch::create()?;
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            scratch.0.join("Cargo.toml"),
            "[package]\nname = \"case-table-budget\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dev-dependencies]\nrstest = \"0.23\"\n",
        )
        .map_err(|error| error.to_string())?;
        let library = source(first_case, count, plain_call);
        assert_eq!(
            library.matches("#[case(").count(),
            usize::try_from(count).map_err(|error| error.to_string())?,
            "{case}: case rows"
        );
        std::fs::write(scratch.0.join("src/lib.rs"), &library)
            .map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join("change.diff"), DIFF).map_err(|error| error.to_string())?;
        let report = check_workspace(CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let changed: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| {
                finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == 2
            })
            .collect();
        assert_eq!(changed.len(), 1, "{case}: one changed predicate");
        let finding = changed[0];
        let expects_unknown = expected == Some(ExposureClass::InfectionUnknown);
        match expected {
            Some(class) => assert_eq!(finding.class, class, "{case}: {finding:?}"),
            None => assert!(
                !matches!(
                    finding.class,
                    ExposureClass::WeaklyExposed | ExposureClass::InfectionUnknown
                ),
                "{case}: the boundary row is read, so no gap and no unknown: {finding:?}"
            ),
        }
        let names_budget = format!("{finding:?}").contains("more than 4096 input rows");
        assert_eq!(
            names_budget, expects_unknown,
            "{case}: only an unknown from an exhausted budget names it: {finding:?}"
        );
    }
    Ok(())
}

/// A helper whose test calls cross `cases` rstest rows with a 64-row table,
/// and whose one hop hands the changed owner a computed argument, beside
/// `direct` (another test body, empty for none).
fn chain_source(cases: u32, direct: &str) -> String {
    let attrs = (0..cases)
        .map(|case| format!("    #[case({case})]\n"))
        .collect::<String>();
    let table = (0..64)
        .map(|row: u32| row.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "pub fn inner(x: u32) -> u32 {{
    x + 2
}}
pub fn outer(a: u32, b: u32) -> u32 {{
    inner(a + b)
}}
#[cfg(test)]
mod tests {{
    use super::*;
    use rstest::rstest;
    #[rstest]
{attrs}    fn through_helper(#[case] a: u32) {{
        for b in [{table}] {{
            assert_eq!(outer(a, b), a + b + 2);
        }}
    }}
    #[test]
    fn direct() {{
        {direct}
    }}
}}
"
    )
}

const CHAIN_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn inner(x: u32) -> u32 {
-    x + 1
+    x + 2
 }
";

/// Reached only through a helper, a non-predicate change is credited at the
/// budget, where the chain guards read the entry rows and find nothing to
/// abstain on. Past the budget those rows are unread, so whether a guard
/// would abstain is unknown: infection reads unknown with the budget named.
/// A test that calls the owner directly is not helper-only reach, so the
/// budget guard stays quiet and that test's exact assertion credits it.
#[test]
fn helper_entry_past_its_budget_keeps_infection_unknown() -> Result<(), String> {
    const DIRECT: &str = "assert_eq!(inner(3), 5);";
    for (case, count, direct, class, names_budget) in [
        ("at_budget", 64, "", ExposureClass::Exposed, false),
        ("past_budget", 65, "", ExposureClass::InfectionUnknown, true),
        (
            "past_budget_beside_a_direct_call",
            65,
            DIRECT,
            ExposureClass::Exposed,
            false,
        ),
    ] {
        let scratch = Scratch::create()?;
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            scratch.0.join("Cargo.toml"),
            "[package]\nname = \"case-table-chain\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dev-dependencies]\nrstest = \"0.23\"\n",
        )
        .map_err(|error| error.to_string())?;
        let library = chain_source(count, direct);
        assert_eq!(
            library.matches("#[case(").count(),
            usize::try_from(count).map_err(|error| error.to_string())?,
            "{case}: case rows"
        );
        std::fs::write(scratch.0.join("src/lib.rs"), &library)
            .map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join("change.diff"), CHAIN_DIFF)
            .map_err(|error| error.to_string())?;
        let report = check_workspace(CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let changed: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.probe.location.line == 2)
            .collect();
        assert!(!changed.is_empty(), "{case}: a finding on the changed line");
        for finding in changed {
            assert_eq!(finding.class, class, "{case}: {finding:?}");
            assert_eq!(
                format!("{finding:?}").contains("more than 4096 input rows"),
                names_budget,
                "{case}: {finding:?}"
            );
        }
    }
    Ok(())
}
