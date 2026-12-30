#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! One long changed Python line must stay linear in line length (#20753).
//!
//! SHAPE=fstr: `y = f"{x}{x}..."` (N replacement fields).
//! SHAPE=cmp: `y = x < x < x ...` (N comparison terms).
//!
//! The f-string quadratic was RIPR's own lexer: PrefixScan never settled the
//! opening quote (`LeansOnEnd` on an incomplete prefix), and TripleScan
//! re-walked the literal from the quote for every `{x}` offset. rustpython-
//! parser itself is linear on both shapes.

use super::related_tests::{
    PythonHiddenCode, python_text_hides_code, single_line_fstring_code_mask,
    single_line_fstring_len, single_line_fstring_offset_is_code,
};
use super::source_facts::extract_source_facts;
use super::term_activation::code_mention_count;
use super::{PrefixScan, python_prefix_hides_code};
use std::path::Path;

#[derive(Clone, Copy)]
enum Shape {
    Fstr,
    Cmp,
}

fn long_line(shape: Shape, n: usize) -> String {
    match shape {
        Shape::Fstr => {
            let mut line = String::from("    y = f\"");
            line.reserve(n * 3 + 2);
            for _ in 0..n {
                line.push_str("{x}");
            }
            line.push('"');
            line
        }
        Shape::Cmp => {
            let mut line = String::from("    y = ");
            line.reserve(n * 4);
            for index in 0..n {
                if index > 0 {
                    line.push_str(" < ");
                }
                line.push('x');
            }
            line
        }
    }
}

fn source_for(shape: Shape, n: usize) -> (String, String) {
    let line = long_line(shape, n);
    let source = format!("def g(x):\n{line}\n    return y\n");
    (source, line)
}

fn x_offsets(line: &str) -> Vec<usize> {
    line.match_indices('x')
        .map(|(idx, _)| idx)
        .filter(|&idx| {
            !line
                .as_bytes()
                .get(idx.wrapping_sub(1))
                .is_some_and(u8::is_ascii_alphabetic)
                && !line
                    .as_bytes()
                    .get(idx + 1)
                    .is_some_and(u8::is_ascii_alphabetic)
        })
        .collect()
}

fn extract_long_line(shape: Shape, n: usize) -> Result<(), String> {
    let (source, line) = source_for(shape, n);
    let facts = extract_source_facts(Path::new("src/mod.py"), &source);
    if !facts.limitations.is_empty() {
        return Err(format!("limitations: {:?}", facts.limitations));
    }
    let Some(owner) = facts
        .owners
        .iter()
        .find(|owner| owner.name == "g" && !owner.is_module_owner())
    else {
        return Err("missing owner g".to_string());
    };
    if owner.start_line != 1 {
        return Err(format!("owner start_line {}", owner.start_line));
    }
    let visible = code_mention_count(&line, "x");
    if visible != n {
        return Err(format!(
            "expected {n} visible `x` mentions on the changed line, found {visible}"
        ));
    }
    Ok(())
}

fn resumed_x_visibility(line: &str, n: usize) -> Result<(), String> {
    let offsets = x_offsets(line);
    if offsets.len() != n {
        return Err(format!("expected {n} `x` offsets, found {}", offsets.len()));
    }
    let mut scan = PythonHiddenCode::new(line);
    let mut visible = 0usize;
    for &idx in &offsets {
        if !scan.hides(idx) {
            visible += 1;
        }
    }
    if visible != n {
        return Err(format!("expected {n} visible `x` tokens, found {visible}"));
    }
    Ok(())
}

fn resumed_matches_fresh(line: &str, n: usize) -> Result<(), String> {
    resumed_x_visibility(line, n)?;
    let mut scan = PythonHiddenCode::new(line);
    for &idx in &x_offsets(line) {
        let resumed = scan.hides(idx);
        let fresh = python_text_hides_code(line, idx);
        if resumed != fresh {
            return Err(format!(
                "resumed/fresh hide mismatch at {idx}: {resumed} vs {fresh}"
            ));
        }
    }
    Ok(())
}

/// Extraction of one long f-string line must stay linear in the field count.
/// Before the lexer settled the opening quote and reused a field mask, 400 vs
/// 800 fields grew about 3.2x on extract and 3.9x on `code_mention_count`.
#[test]
fn long_fstring_line_extraction_stays_linear() {
    crate::testing::scale::Retry::Paired.assert_growth_within(
        "python long f-string line",
        400,
        800,
        3,
        |fields| {
            assert_eq!(extract_long_line(Shape::Fstr, fields), Ok(()));
        },
    );
}

/// A comparison chain on one line was already linear on `analyze_diff` /
/// extract; keep a matched-size guard so a later O(N²) walk cannot return.
#[test]
fn long_comparison_chain_extraction_stays_linear() {
    crate::testing::scale::Retry::Paired.assert_growth_within(
        "python long comparison chain",
        800,
        1_600,
        3,
        |terms| {
            assert_eq!(extract_long_line(Shape::Cmp, terms), Ok(()));
        },
    );
}

/// The resumed hidden-code lexer (the `code_mention_count` owner) must stay
/// linear on both issue shapes, with every `{x}` / comparison `x` visible.
#[test]
fn resumed_hidden_code_scan_stays_linear_on_issue_shapes() {
    crate::testing::scale::Retry::Paired.assert_growth_within(
        "python long-line hidden-code scan",
        800,
        1_600,
        3,
        |n| {
            for shape in [Shape::Fstr, Shape::Cmp] {
                let line = long_line(shape, n);
                assert_eq!(resumed_x_visibility(&line, n), Ok(()));
            }
        },
    );
}

/// Field expressions stay visible; format-spec text, escaped braces, and a
/// 3.12 same-quote nest that the pairing cannot follow stay hidden.
#[test]
fn long_fstring_and_comparison_line_semantics() -> Result<(), String> {
    let fstr = long_line(Shape::Fstr, 40);
    resumed_matches_fresh(&fstr, 40)?;
    extract_long_line(Shape::Fstr, 40)?;

    let cmp = long_line(Shape::Cmp, 40);
    resumed_matches_fresh(&cmp, 40)?;
    extract_long_line(Shape::Cmp, 40)?;

    let spec = r#"    y = f"{x:y}""#;
    if code_mention_count(spec, "x") != 1 {
        return Err(format!(
            "format-spec field `x` should be visible, got {}",
            code_mention_count(spec, "x")
        ));
    }
    if code_mention_count(spec, "y") != 1 {
        return Err(format!(
            "assignment `y` is code and spec `y` is hidden; expected 1, got {}",
            code_mention_count(spec, "y")
        ));
    }

    let escaped = r#"    y = f"{x}{{x}}""#;
    if code_mention_count(escaped, "x") != 1 {
        return Err(format!(
            "escaped `{{x}}` should stay hidden, got {}",
            code_mention_count(escaped, "x")
        ));
    }

    // TripleScan cannot follow the same-quote nest, so the whole literal
    // hides: a miss, never an invented call (#9230).
    let nested = r#"    y = f"{x}{"z"}""#;
    if code_mention_count(nested, "x") != 0 {
        return Err(format!(
            "same-quote nest should hide field `x`, got {}",
            code_mention_count(nested, "x")
        ));
    }
    if code_mention_count(nested, "z") != 0 {
        return Err(format!(
            "same-quote nest should hide nested `z`, got {}",
            code_mention_count(nested, "z")
        ));
    }
    Ok(())
}

/// The linear field mask agrees with the per-offset parser on the issue
/// shape and on the nested/spec cases the offset parser already owns.
#[test]
fn fstring_code_mask_matches_per_offset_scan() -> Result<(), String> {
    let mut long = String::from('"');
    for _ in 0..80 {
        long.push_str("{x}");
    }
    long.push('"');
    let literals = [
        long.as_str(),
        r#""{x}{x}""#,
        r#""{x:y}""#,
        r#""{x:>{w}}""#,
        r#"'go(1) {go(2)}'"#,
        r#""{d['k']}""#,
        r#""{{x}}""#,
        r#""{x} {{x}}""#,
        r#""{x:'>{w}}""#,
        r#""{data[1:helper(1)]}""#,
    ];
    for literal in literals {
        let Some(len) = single_line_fstring_len(literal) else {
            return Err(format!("expected a well-formed f-string, got {literal:?}"));
        };
        let mask = single_line_fstring_code_mask(literal, len);
        if mask.len() != len {
            return Err(format!(
                "mask len {} != literal len {len} for {literal:?}",
                mask.len()
            ));
        }
        for offset in 0..len {
            let expected = single_line_fstring_offset_is_code(literal, offset);
            let got = mask.get(offset).copied().unwrap_or(false);
            if got != expected {
                return Err(format!(
                    "offset {offset} of {literal:?}: mask={got} offset_is_code={expected}"
                ));
            }
        }
    }
    Ok(())
}

fn every_offset_resumed_matches_fresh(line: &str) -> Result<(), String> {
    let mut scan = PythonHiddenCode::new(line);
    for (idx, _) in line.char_indices() {
        let resumed = scan.hides(idx);
        let fresh = python_text_hides_code(line, idx);
        if resumed != fresh {
            return Err(format!(
                "resumed/fresh hide mismatch at {idx} in {line:?}: {resumed} vs {fresh}"
            ));
        }
    }
    let resumed_end = scan.hides(line.len());
    let fresh_end = python_text_hides_code(line, line.len());
    if resumed_end != fresh_end {
        return Err(format!(
            "resumed/fresh hide mismatch at end of {line:?}: {resumed_end} vs {fresh_end}"
        ));
    }
    Ok(())
}

fn growing_prefix_matches_fresh(line: &str) -> Result<(), String> {
    let mut scan = PrefixScan::default();
    for (idx, _) in line.char_indices() {
        let prefix = &line[..idx];
        let resumed = scan.hides(prefix);
        let fresh = python_prefix_hides_code(prefix);
        if resumed != fresh {
            return Err(format!(
                "PrefixScan resumed/fresh mismatch at {idx} of {line:?}: {resumed} vs {fresh}"
            ));
        }
    }
    let resumed_end = scan.hides(line);
    let fresh_end = python_prefix_hides_code(line);
    if resumed_end != fresh_end {
        return Err(format!(
            "PrefixScan resumed/fresh mismatch at end of {line:?}: {resumed_end} vs {fresh_end}"
        ));
    }
    Ok(())
}

/// A format-spec fill quote is not a nested string; the later tuple item
/// `xs.append(9)` stays code. Gating same-quote `HidesRest` on the opening
/// pairing rule keeps this visible instead of hiding from the later `"` in
/// `"'\"` (#20753 review).
#[test]
fn format_spec_fill_quote_does_not_hide_later_append() -> Result<(), String> {
    let line = r#"    audit = f"{0:'>2}", "'\"", xs.append(9)"#;
    every_offset_resumed_matches_fresh(line)?;
    growing_prefix_matches_fresh(line)?;
    let mentions = code_mention_count(line, "append");
    if mentions != 1 {
        return Err(format!(
            "append after a format-spec fill quote should stay visible, got {mentions}"
        ));
    }
    Ok(())
}

/// `is_ambiguous` counts `{` inside `'{'`, so a fresh opening-quote query of
/// `f"{'{'}{x}"` hides. Re-running that rule when the f-string closes keeps
/// the resumed scan on the same answer, including the trailing `, x` (#14195).
#[test]
fn brace_inside_nested_field_string_resumed_matches_fresh() -> Result<(), String> {
    let line = r#"    return f"{'{'}{x}", x"#;
    every_offset_resumed_matches_fresh(line)?;
    growing_prefix_matches_fresh(line)?;
    Ok(())
}

/// The outer f-string's own quote can sit inside a nested string; a fresh
/// opening-quote query hides, so the resumed scan must hide at that quote
/// too (`f'{ff"{'x'}"`, #14195).
#[test]
fn outer_fstring_quote_inside_nested_string_resumed_matches_fresh() -> Result<(), String> {
    let line = r#"f'{ff"{'x'}"aaaaaaa"#;
    every_offset_resumed_matches_fresh(line)?;
    growing_prefix_matches_fresh(line)?;
    Ok(())
}
