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
/// test whose one call sits off the boundary.
fn source(first_case: u32, cases: u32) -> String {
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
    fn off_boundary() {{
        assert!(!at_least(5, 7));
    }}
}}
"
    )
}

#[test]
fn case_by_table_past_its_budget_reads_unknown_not_a_missing_boundary() -> Result<(), String> {
    // (case, first #[case] value, #[case] count, expected class)
    // 64 x 64 = 4096 rows is the whole budget; 65 x 64 = 4160 is past it.
    // Cases from 100 put `amount == threshold == 100` in the product; cases
    // from 200 never meet the table's largest threshold.
    let cases = [
        ("at_budget_with_boundary_row", 100, 64, None),
        (
            "at_budget_without_boundary_row",
            200,
            64,
            Some(ExposureClass::WeaklyExposed),
        ),
        (
            "past_budget_with_boundary_row",
            100,
            65,
            Some(ExposureClass::InfectionUnknown),
        ),
    ];
    for (case, first_case, count, expected) in cases {
        let scratch = Scratch::create()?;
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            scratch.0.join("Cargo.toml"),
            "[package]\nname = \"case-table-budget\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n[dev-dependencies]\nrstest = \"0.23\"\n",
        )
        .map_err(|error| error.to_string())?;
        let library = source(first_case, count);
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
            names_budget,
            count * 64 > 4096,
            "{case}: only an exhausted budget is named: {finding:?}"
        );
    }
    Ok(())
}
