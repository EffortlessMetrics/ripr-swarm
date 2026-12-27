#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{MAX_PYTHON_DECIMAL_INTEGER_DIGITS, decimal_integer_budget_reason};
use crate::analysis::language::python::module_parse::uncached_module_parses;
use crate::analysis::language::python::source_facts::{extract_source_facts, parse_module_result};
use std::path::Path;
use std::time::{Duration, Instant};

type Check = Result<(), String>;

fn expected_reason() -> String {
    format!(
        "parse_budget: decimal integer literal exceeded {MAX_PYTHON_DECIMAL_INTEGER_DIGITS} digits"
    )
}

fn assert_refused(label: &str, source: &str) -> Check {
    let reason = decimal_integer_budget_reason(source)
        .ok_or_else(|| format!("{label}: expected a decimal-integer budget refusal"))?;
    if reason != expected_reason() {
        return Err(format!("{label}: unexpected reason: {reason}"));
    }
    let facts = extract_source_facts(Path::new("huge.py"), source);
    let evidence = facts
        .limitations
        .first()
        .map(|limitation| limitation.evidence.as_str())
        .unwrap_or_default();
    let want = format!("source_fact_parse_error: {}", expected_reason());
    if evidence != want {
        return Err(format!(
            "{label}: unexpected limitation evidence: {evidence}"
        ));
    }
    if !facts.owners.is_empty() || !facts.facts.is_empty() {
        return Err(format!("{label}: refused file must not emit facts"));
    }
    Ok(())
}

fn assert_admitted(label: &str, source: &str) -> Check {
    if let Some(reason) = decimal_integer_budget_reason(source) {
        return Err(format!("{label}: must stay under the budget, got {reason}"));
    }
    let facts = extract_source_facts(Path::new("ok.py"), source);
    if !facts.limitations.is_empty() {
        return Err(format!(
            "{label}: unexpected limitations: {:?}",
            facts
                .limitations
                .iter()
                .map(|limitation| limitation.evidence.as_str())
                .collect::<Vec<_>>()
        ));
    }
    if facts.facts.is_empty() {
        return Err(format!("{label}: admitted file must produce facts"));
    }
    Ok(())
}

fn parses_during(run: impl FnOnce() -> Check) -> Result<usize, String> {
    let before = uncached_module_parses();
    run()?;
    Ok(uncached_module_parses() - before)
}

#[test]
fn plain_oversized_decimal_integer_literal_is_refused_before_the_parser() -> Check {
    let digits = MAX_PYTHON_DECIMAL_INTEGER_DIGITS + 1;
    let source = format!("BIG = {}\n", "9".repeat(digits));
    assert_refused("plain oversized literal", &source)?;
    let parses = parses_during(
        || match parse_module_result(Path::new("huge.py"), &source) {
            Ok(_) => Err("oversized literal parsed".to_string()),
            Err(reason) if reason == expected_reason() => Ok(()),
            Err(reason) => Err(format!("unexpected refusal: {reason}")),
        },
    )?;
    if parses != 0 {
        return Err(format!(
            "oversized literal must not reach rustpython_parser, saw {parses} parses"
        ));
    }
    Ok(())
}

#[test]
fn underscore_separated_oversized_decimal_integer_literal_is_refused() -> Check {
    let chunk = "9_".repeat(MAX_PYTHON_DECIMAL_INTEGER_DIGITS) + "9";
    let source = format!("BIG = {chunk}\n");
    assert_refused("underscored oversized literal", &source)
}

#[test]
fn a_half_million_digit_literal_is_refused_in_bounded_time() -> Check {
    let source = format!("BIG = {}\n", "9".repeat(500_000));
    let started = Instant::now();
    assert_refused("half-million digit literal", &source)?;
    if started.elapsed() > Duration::from_secs(1) {
        return Err(format!(
            "decimal integer scan took too long: {:?}",
            started.elapsed()
        ));
    }
    Ok(())
}

#[test]
fn long_decimal_digits_inside_strings_comments_and_floats_do_not_trip() -> Check {
    let digits = 10_000usize;
    let nines = "9".repeat(digits);
    assert_admitted(
        "normal int under limit",
        &format!("VALUE = {}\n", "9".repeat(1_200)),
    )?;
    assert_admitted(
        "string of digits",
        &format!("TEXT = \"{nines}\"\nVALUE = 1\n"),
    )?;
    assert_admitted("comment of digits", &format!("# {nines}\nVALUE = 1\n"))?;
    assert_admitted(
        "float literal",
        &format!("RATIO = 1.{nines}e-10\nVALUE = 1\n"),
    )?;
    let hex = format!("MASK = 0x{}\nVALUE = 1\n", "f".repeat(digits));
    assert_admitted("hex literal", &hex)?;
    Ok(())
}

#[test]
fn check_workspace_reports_the_decimal_integer_parse_budget() -> Check {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-py-decimal-budget-{stamp}"));
    let write = |rel: &str, text: &str| -> Result<(), String> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        }
        std::fs::write(path, text).map_err(|err| format!("write {rel}: {err}"))
    };
    write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
    let digits = MAX_PYTHON_DECIMAL_INTEGER_DIGITS + 50;
    let literal = "9".repeat(digits);
    let after = format!("def score(x):\n    return x >= 1\nBIG = {literal}\n");
    write("shop.py", &after)?;
    let diff = format!(
        "diff --git a/shop.py b/shop.py\n--- a/shop.py\n+++ b/shop.py\n@@ -1,2 +1,3 @@\n def score(x):\n     return x >= 1\n+BIG = {literal}\n"
    );
    write("diff.patch", &diff)?;
    let config = crate::config::tests_only_parse("[languages]\nenabled = [\"python\"]\n")?;
    let output = crate::app::check_workspace_with_config(
        crate::CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("diff.patch")),
            mode: crate::Mode::Draft,
            format: crate::OutputFormat::Json,
            include_unchanged_tests: true,
            ..crate::CheckInput::default()
        },
        &config,
    )?;
    let detail = expected_reason();
    let json = crate::app::render_check(&output, &crate::OutputFormat::Json)?;
    if !json.contains(&detail) {
        return Err(format!(
            "expected parse-budget detail in JSON check output: {json}"
        ));
    }
    if output
        .findings
        .iter()
        .any(|finding| finding.class == crate::domain::ExposureClass::Exposed)
    {
        return Err("oversized literal must not credit exposure".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
