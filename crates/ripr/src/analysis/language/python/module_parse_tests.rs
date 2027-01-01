//! Scan-count oracle for the per-thread module parse memo (#17677).
//!
//! Each test drives the production wrapper
//! (`source_facts::parse_module_result`) and counts real parser runs, so a
//! wrapper that bypasses the memo goes red here even though its answers match.

use super::super::source_facts::parse_module_result;
use super::*;
use std::path::Path;

type Check = Result<(), String>;

const OWNER: &str = "def is_adult(age):\n    return age > 18\n\n\ndef clamp(v, lo, hi):\n    if v > hi:\n        return hi\n    return v\n";

fn parses_during(run: impl FnOnce() -> Check) -> Result<usize, String> {
    let before = uncached_module_parses();
    run()?;
    Ok(uncached_module_parses() - before)
}

#[test]
fn repeated_asks_of_one_module_text_parse_it_once() -> Check {
    let first = parse_module_result(Path::new("shop/pricing.py"), OWNER)?;
    let parses = parses_during(|| {
        for _ in 0..20 {
            let again = parse_module_result(Path::new("shop/pricing.py"), OWNER)?;
            if again != first {
                return Err("a memo hit returned a different tree".to_string());
            }
        }
        Ok(())
    })?;
    if parses != 0 {
        return Err(format!("20 repeated asks ran {parses} parses, expected 0"));
    }
    Ok(())
}

#[test]
fn the_path_does_not_split_the_memo() -> Check {
    let text = format!("{OWNER}\n# path-independent\n");
    let parses = parses_during(|| {
        parse_module_result(Path::new("a.py"), &text)?;
        parse_module_result(Path::new("<owner>"), &text)?;
        parse_module_result(Path::new("pkg/b.py"), &text)?;
        Ok(())
    })?;
    if parses != 1 {
        return Err(format!(
            "three paths for one text ran {parses} parses, expected 1"
        ));
    }
    Ok(())
}

#[test]
fn distinct_texts_each_parse_once() -> Check {
    let texts: Vec<String> = (0..5).map(|n| format!("VALUE_{n} = {n}\n")).collect();
    let parses = parses_during(|| {
        for _ in 0..3 {
            for text in &texts {
                parse_module_result(Path::new("m.py"), text)?;
            }
        }
        Ok(())
    })?;
    if parses != texts.len() {
        return Err(format!(
            "5 texts asked 3 times ran {parses} parses, expected 5"
        ));
    }
    Ok(())
}

#[test]
fn a_syntax_error_is_memoized_with_the_same_refusal() -> Check {
    let broken = "def broken(:\n    return 1\n";
    let mut refusals = Vec::new();
    let parses = parses_during(|| {
        for path in ["x.py", "y.py"] {
            match parse_module_result(Path::new(path), broken) {
                Ok(_) => return Err("a syntax error parsed".to_string()),
                Err(reason) => refusals.push(reason),
            }
        }
        Ok(())
    })?;
    if parses != 1 {
        return Err(format!(
            "a repeated syntax error ran {parses} parses, expected 1"
        ));
    }
    if refusals.first() != refusals.last() || !refusals[0].starts_with("parse_error: ") {
        return Err(format!(
            "refusals differ or lost their prefix: {refusals:?}"
        ));
    }
    Ok(())
}

#[test]
fn an_oversized_decimal_integer_refusal_never_reaches_the_parser() -> Check {
    use super::super::decimal_integer_budget::{
        MAX_PYTHON_DECIMAL_INTEGER_DIGITS, decimal_integer_budget_reason,
    };
    let huge = format!(
        "BIG = {}\n",
        "9".repeat(MAX_PYTHON_DECIMAL_INTEGER_DIGITS + 1)
    );
    let expected = decimal_integer_budget_reason(&huge)
        .ok_or_else(|| "fixture must exceed the decimal integer budget".to_string())?;
    let parses = parses_during(|| {
        for _ in 0..2 {
            match parse_module_result(Path::new("huge.py"), &huge) {
                Ok(_) => return Err("an oversized decimal literal parsed".to_string()),
                Err(reason) if reason == expected => {}
                Err(reason) => return Err(format!("unexpected refusal: {reason}")),
            }
        }
        Ok(())
    })?;
    if parses != 0 {
        return Err(format!(
            "an oversized decimal literal ran {parses} parses, expected 0"
        ));
    }
    Ok(())
}

#[test]
fn a_nesting_budget_refusal_never_reaches_the_parser() -> Check {
    let deep = format!("x = {}1{}\n", "(".repeat(200), ")".repeat(200));
    let parses = parses_during(|| {
        for _ in 0..2 {
            match parse_module_result(Path::new("deep.py"), &deep) {
                Ok(_) => return Err("an over-budget text parsed".to_string()),
                Err(reason) if reason.starts_with("parse_budget: ") => {}
                Err(reason) => return Err(format!("unexpected refusal: {reason}")),
            }
        }
        Ok(())
    })?;
    if parses != 0 {
        return Err(format!(
            "an over-budget text ran {parses} parses, expected 0"
        ));
    }
    Ok(())
}

#[test]
fn a_full_memo_is_cleared_and_reparses() -> Check {
    let first = "FIRST = 1\n";
    parse_module_result(Path::new("m.py"), first)?;
    // Fill the memo past its entry budget with other texts.
    for n in 0..MEMO_ENTRIES {
        parse_module_result(Path::new("m.py"), &format!("FILL_{n} = {n}\n"))?;
    }
    let parses = parses_during(|| parse_module_result(Path::new("m.py"), first).map(|_| ()))?;
    if parses != 1 {
        return Err(format!(
            "an evicted text ran {parses} parses on its next ask, expected 1"
        ));
    }
    Ok(())
}

/// A comment-only module of exactly `bytes` bytes: cheap to parse at any size.
fn comment_module(bytes: usize) -> String {
    let mut text = "#".repeat(bytes.saturating_sub(1));
    text.push('\n');
    text
}

#[test]
fn a_memo_over_its_byte_budget_is_cleared_and_reparses() -> Check {
    let first = "FIRST_BYTES = 1\n";
    parse_module_result(Path::new("m.py"), first)?;
    // Two texts that fit the per-text cap but together pass the byte budget.
    let big_a = comment_module(MEMO_TEXT_BYTES);
    let big_b = format!("{}#\n", comment_module(MEMO_TEXT_BYTES - 2));
    if big_a.len() + big_b.len() + first.len() <= MEMO_SOURCE_BYTES {
        return Err("the fill texts do not pass the byte budget".to_string());
    }
    parse_module_result(Path::new("a.py"), &big_a)?;
    parse_module_result(Path::new("b.py"), &big_b)?;
    let parses = parses_during(|| parse_module_result(Path::new("m.py"), first).map(|_| ()))?;
    if parses != 1 {
        return Err(format!(
            "a text cleared by the byte budget ran {parses} parses, expected 1"
        ));
    }
    Ok(())
}

#[test]
fn a_text_over_the_per_text_cap_bypasses_the_memo() -> Check {
    let huge = comment_module(MEMO_TEXT_BYTES + 1);
    let parses = parses_during(|| {
        parse_module_result(Path::new("huge.py"), &huge)?;
        parse_module_result(Path::new("huge.py"), &huge)?;
        Ok(())
    })?;
    if parses != 2 {
        return Err(format!(
            "an over-cap text asked twice ran {parses} parses, expected 2"
        ));
    }
    Ok(())
}
