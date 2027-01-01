#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{MAX_PYTHON_DECIMAL_INTEGER_DIGITS, decimal_integer_budget_reason};
use crate::analysis::language::python::module_parse::uncached_module_parses;
use crate::analysis::language::python::rustpython_substrate::{
    reset_substrate_lex_invocations, substrate_lex_invocations,
};
use crate::analysis::language::python::source_facts::{
    extract_source_facts, extract_workspace_source_facts, parse_module_result,
};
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
fn oversized_decimal_integer_inside_an_fstring_field_is_refused() -> Check {
    let digits = MAX_PYTHON_DECIMAL_INTEGER_DIGITS + 1;
    let source = format!("TEXT = f\"{{{} }}\"\n", "9".repeat(digits));
    assert_refused("f-string field oversized literal", &source)
}

#[test]
fn long_decimal_digits_in_fstring_literal_text_are_not_integer_literals() -> Check {
    let nines = "9".repeat(10_000);
    assert_admitted(
        "f-string literal text",
        &format!("TEXT = f\"prefix {nines} suffix\"\nVALUE = 1\n"),
    )
}

#[test]
fn a_keyword_right_after_the_digits_is_no_exponent() -> Check {
    let nines = "9".repeat(MAX_PYTHON_DECIMAL_INTEGER_DIGITS + 1);
    assert_refused(
        "integer in front of else",
        &format!("VALUE = 1 if {nines}else 2\n"),
    )?;
    assert_admitted("exponent", &format!("VALUE = {nines}e4\n"))?;
    assert_admitted("signed exponent", &format!("VALUE = {nines}E-4300\n"))
}

#[test]
fn trailing_dot_float_imaginary_forms_do_not_trip_the_integer_budget() -> Check {
    let digits = MAX_PYTHON_DECIMAL_INTEGER_DIGITS + 500;
    let nines = "9".repeat(digits);
    assert_admitted(
        "trailing dot float",
        &format!("RATIO = {nines}.\nVALUE = 1\n"),
    )?;
    assert_admitted(
        "dot exponent float",
        &format!("RATIO = {nines}.e-4300\nVALUE = 1\n"),
    )?;
    assert_admitted("imaginary suffix", &format!("UNIT = {nines}j\nVALUE = 1\n"))?;
    assert_admitted(
        "imaginary uppercase suffix",
        &format!("UNIT = {nines}J\nVALUE = 1\n"),
    )?;
    Ok(())
}

#[test]
fn workspace_source_facts_withhold_foreign_lexes_without_lexing() -> Check {
    reset_substrate_lex_invocations();
    let source = format!(
        "BIG = {}\n",
        "9".repeat(MAX_PYTHON_DECIMAL_INTEGER_DIGITS + 1)
    );
    let facts = extract_workspace_source_facts(Path::new("shop.py"), &source);
    if facts.foreign_lexes.is_some() {
        return Err("foreign lexes must stay unavailable when the substrate refuses".to_string());
    }
    if substrate_lex_invocations() != 0 {
        return Err(format!(
            "rustpython lexer must not run, saw {} invocations",
            substrate_lex_invocations()
        ));
    }
    assert_refused("workspace facts path", &source)?;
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

/// The shared entry points answer an over-long number with an error and never
/// start the library's lexer on it (#20754).
#[test]
fn the_shared_lexer_and_parser_refuse_an_oversized_literal() -> Check {
    use crate::analysis::language::python::rustpython_substrate::{
        Mode, Parse, ast, lexer::lex, parse,
    };
    let long = format!("total = 1 + {}\n", "9".repeat(200_000));
    let tokens: Vec<_> = lex(&long, Mode::Module).collect();
    if !matches!(tokens.as_slice(), [Err(_)]) {
        return Err(format!("expected one error, got {} items", tokens.len()));
    }
    let digits = "9".repeat(200_000);
    if parse(&long, Mode::Module, "<test>").is_ok()
        || <ast::Expr as Parse>::parse(&digits, "<test>").is_ok()
        || <ast::Suite as Parse>::parse(&long, "<test>").is_ok()
    {
        return Err("an oversized literal reached the parser".to_string());
    }
    let short = "total = 1 + 2\n";
    let same = lex(short, Mode::Module).eq(rustpython_parser::lexer::lex(short, Mode::Module));
    if !same || parse(short, Mode::Module, "<test>").is_err() {
        return Err("an ordinary source must read as before".to_string());
    }
    Ok(())
}

/// Readers that still name the library's own lexer. They read single
/// expressions and lines of a file that the budget already admitted, or ask the
/// budget themselves. Take a line out when its file moves to
/// `rustpython_substrate`; a reader that is gone is no failure.
const DIRECT_READERS: &[&str] = &[
    "boundary/identity_swap.rs",
    "boundary/length_boundary.rs",
    "call_chain.rs",
    "call_variant/changed_key.rs",
    "cast_only.rs",
    "coarse_projection/element_edit.rs",
    "coarse_projection/template_case.rs",
    "collection_item_keywords.rs",
    "distinct_text.rs",
    "guard_activation.rs",
    "message_call.rs",
    "no_behavior.rs",
    "property_read.rs",
    "range_activation.rs",
    "sink_alignment/returned_inputs.rs",
    "version_run/equal_answers.rs",
    "version_run/telling_input.rs",
];

/// Every other reader of the adapter goes through `rustpython_substrate`, so a
/// new one cannot bring the stall back.
#[test]
fn no_python_reader_calls_the_library_lexer_or_parser_directly() -> Check {
    fn visit(directory: &Path, direct: &mut Vec<String>) -> Check {
        let entries = std::fs::read_dir(directory)
            .map_err(|error| format!("{}: {error}", directory.display()))?;
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            if path.is_dir() {
                visit(&path, direct)?;
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !name.ends_with(".rs")
                || name.ends_with("tests.rs")
                || path.components().any(|part| part.as_os_str() == "tests")
                || ["rustpython_substrate.rs", "module_parse.rs"].contains(&name.as_ref())
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
            let code: String = text
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            let uses = code.split("rustpython_parser::").skip(1).any(|rest| {
                let named = rest.split(';').next().unwrap_or_default();
                let named = if rest.starts_with('{') {
                    named
                } else {
                    named.split('(').next().unwrap_or_default()
                };
                named
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .any(|word| ["lexer", "lex", "parse", "Parse"].contains(&word))
            });
            if uses {
                direct.push(path.display().to_string());
            }
        }
        Ok(())
    }
    let language = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/analysis/language");
    let mut direct = Vec::new();
    visit(&language.join("python"), &mut direct)?;
    let python = language.join("python");
    direct.retain(|path| {
        !DIRECT_READERS
            .iter()
            .any(|known| Path::new(path) == python.join(known))
    });
    if !direct.is_empty() {
        return Err(format!(
            "use rustpython_substrate::{{lexer::lex, parse, Parse}} instead of rustpython_parser in {direct:?}, or add the file to DIRECT_READERS when it only reads text of an admitted file"
        ));
    }
    Ok(())
}
