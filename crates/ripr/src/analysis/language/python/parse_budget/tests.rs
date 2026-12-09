#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::super::source_facts::extract_source_facts;
use super::{MAX_PYTHON_PARSE_NESTING_DEPTH, MAX_PYTHON_PARSE_TREE_DEPTH, nesting_budget_reason};
use std::path::Path;

/// 5,000 levels overflow a 2 MiB debug test thread in the source-fact
/// walker (measured overflow near 1,900) when the file reaches the parser.
const OVERFLOWING_CHAIN: usize = 5_000;

fn tree_reason() -> String {
    format!("parse_budget: syntax tree depth estimate exceeded {MAX_PYTHON_PARSE_TREE_DEPTH}")
}

fn binary_chain(terms: usize) -> String {
    format!("def f(x):\n    return x{}\n", " + 1".repeat(terms))
}

fn unary_chain(terms: usize) -> String {
    format!("def f(x):\n    return {}x\n", "not ".repeat(terms))
}

fn elif_chain(arms: usize) -> String {
    let mut source = String::from("def f(x):\n    if x == 0:\n        return 0\n");
    for arm in 1..arms {
        source.push_str(&format!("    elif x == {arm}:\n        return {arm}\n"));
    }
    source
}

fn assert_degrades(label: &str, source: &str) -> Result<(), String> {
    let facts = extract_source_facts(Path::new("deep.py"), source);
    let evidence: Vec<&str> = facts
        .limitations
        .iter()
        .map(|limitation| limitation.evidence.as_str())
        .collect();
    let expected = format!("source_fact_parse_error: {}", tree_reason());
    if evidence != [expected.as_str()] {
        return Err(format!(
            "{label}: expected exactly the tree-depth refusal, got {evidence:?}"
        ));
    }
    if !facts.facts.is_empty() || !facts.owners.is_empty() {
        return Err(format!("{label}: a refused file must not produce facts"));
    }
    Ok(())
}

fn assert_parses(label: &str, source: &str) -> Result<(), String> {
    if let Some(reason) = nesting_budget_reason(source) {
        return Err(format!("{label}: must stay under the budget, got {reason}"));
    }
    let facts = extract_source_facts(Path::new("ok.py"), source);
    if !facts.limitations.is_empty() {
        return Err(format!(
            "{label}: unexpected limitations {:?}",
            facts
                .limitations
                .iter()
                .map(|limitation| limitation.evidence.as_str())
                .collect::<Vec<_>>()
        ));
    }
    if facts.facts.is_empty() {
        return Err(format!("{label}: an admitted file must produce facts"));
    }
    Ok(())
}

#[test]
fn deep_operator_unary_and_elif_chains_degrade_instead_of_overflowing() -> Result<(), String> {
    assert_degrades("binary", &binary_chain(OVERFLOWING_CHAIN))?;
    assert_degrades("unary", &unary_chain(OVERFLOWING_CHAIN))?;
    assert_degrades("elif", &elif_chain(OVERFLOWING_CHAIN))?;
    assert_degrades(
        "attribute",
        &format!("x = y{}\n", ".a".repeat(OVERFLOWING_CHAIN)),
    )?;
    assert_degrades(
        "call",
        &format!("x = y{}\n", "()".repeat(OVERFLOWING_CHAIN)),
    )?;
    assert_degrades(
        "ternary",
        &format!("x = {}0\n", "1 if y else ".repeat(OVERFLOWING_CHAIN)),
    )?;
    assert_degrades(
        "lambda",
        &format!("x = {}0\n", "lambda: ".repeat(OVERFLOWING_CHAIN)),
    )?;
    assert_degrades(
        "continued lines",
        &format!("x = 1{}\n", " \\\n + 1".repeat(OVERFLOWING_CHAIN)),
    )?;
    Ok(())
}

#[test]
fn parameterized_lambda_chains_keep_their_depth_across_parameters() -> Result<(), String> {
    assert_degrades(
        "lambda with parameters",
        &format!("x = {}0\n", "lambda a, b: ".repeat(OVERFLOWING_CHAIN)),
    )?;
    assert_degrades(
        "lambda with defaults",
        &format!(
            "x = {}0\n",
            "lambda a=1, *b, c=d < e, **f: ".repeat(OVERFLOWING_CHAIN)
        ),
    )?;
    let under = format!("x = {}0\n", "lambda a, b=1: ".repeat(200));
    assert_parses("lambda chain under budget", &under)?;
    let sibling_lambdas = format!("fs = [{}]\n", "lambda a, b: a + b, ".repeat(5_000));
    assert_parses("sibling lambdas in a list", &sibling_lambdas)?;
    Ok(())
}

#[test]
fn fstring_replacement_fields_are_estimated_as_code() -> Result<(), String> {
    assert_degrades(
        "f-string binary field",
        &format!("s = f\"{{x{}}}\"\n", " + 1".repeat(OVERFLOWING_CHAIN)),
    )?;
    assert_degrades(
        "raw f-string unary field",
        &format!("s = rf'{{{}x}}'\n", "not ".repeat(OVERFLOWING_CHAIN)),
    )?;
    assert_degrades(
        "triple-quoted f-string field after an escape",
        &format!(
            "s = f\"\"\"\\{{x{}}}\"\"\"\n",
            " - 1".repeat(OVERFLOWING_CHAIN)
        ),
    )?;
    let flat = format!("s = f\"{}\"\n", "{a + b:>10} {{c + d}} ".repeat(5_000));
    assert_parses("many shallow fields and literal braces", &flat)?;
    let literal = format!("s = \"{{x{}}}\"\n", " + 1".repeat(5_000));
    assert_parses("braces in a plain string are not fields", &literal)?;
    Ok(())
}

#[test]
fn carriage_return_only_line_ends_end_logical_lines() -> Result<(), String> {
    let cr_elif = elif_chain(OVERFLOWING_CHAIN).replace('\n', "\r");
    assert_degrades("CR elif chain", &cr_elif)?;
    let cr_comment = format!("# header\rx = 1{}\r", " + 1".repeat(OVERFLOWING_CHAIN));
    assert_degrades("chain after a CR-terminated comment", &cr_comment)?;
    let cr_lines = "x = y + 1 - 2 * 3 / 4 % 5 @ z | w & v ^ u << 1 >> 2\r".repeat(2_000);
    assert_parses("CR sequential statements", &cr_lines)?;
    let crlf_lines = "# note\r\nx = a + b\r\n".repeat(2_000);
    assert_parses("CRLF statements and comments", &crlf_lines)?;
    Ok(())
}

#[test]
fn tree_budget_boundary_is_exact_for_a_top_level_chain() -> Result<(), String> {
    // Module statement level (1) plus one level per `+`.
    let at_budget = format!("x = 1{}\n", " + 1".repeat(MAX_PYTHON_PARSE_TREE_DEPTH - 1));
    assert_parses("at budget", &at_budget)?;
    let over = format!("x = 1{}\n", " + 1".repeat(MAX_PYTHON_PARSE_TREE_DEPTH));
    if nesting_budget_reason(&over) != Some(tree_reason()) {
        return Err("one level past the budget must trip the tree estimate".to_string());
    }
    Ok(())
}

#[test]
fn wide_but_shallow_code_stays_under_the_tree_budget() -> Result<(), String> {
    let long_list = format!("data = [{}]\n", "1 + 1, ".repeat(20_000));
    assert_parses("flat list", &long_list)?;
    let many_lines = "x = y + 1 - 2 * 3 / 4 % 5 @ z | w & v ^ u << 1 >> 2\n".repeat(2_000);
    assert_parses("sequential statements", &many_lines)?;
    let comparisons = format!("ok = a{}\n", " < b".repeat(2_000));
    assert_parses("chained comparison", &comparisons)?;
    let boolean = format!("ok = a{}\n", " and b or c".repeat(2_000));
    assert_parses("boolean chain", &boolean)?;
    let mut chains = String::from("def f(x):\n");
    for chain in 0..200 {
        chains.push_str(&format!("    if x == {chain}:\n        pass\n"));
        for arm in 0..10 {
            chains.push_str(&format!("    elif x == {arm}:\n        pass\n"));
        }
        chains.push_str("    else:\n        pass\n");
    }
    assert_parses("many short elif chains", &chains)?;
    assert_parses("elif chain under budget", &elif_chain(200))?;
    // idna's generated `uts46data.py` shape: a sum of calls is one BinOp
    // level per `+`, not two.
    let calls: Vec<String> = (0..200).map(|index| format!("_seg_{index}()")).collect();
    let sum_of_calls = format!("data = tuple({})\n", calls.join(" + "));
    assert_parses("sum of calls", &sum_of_calls)?;
    let string_operators = format!("s = \"{}\"\n", "-+.".repeat(5_000));
    assert_parses("operators inside a string", &string_operators)?;
    let comment_operators = format!("# {}\nx = 1\n", "-+.".repeat(5_000));
    assert_parses("operators inside a comment", &comment_operators)?;
    Ok(())
}

fn nested(depth: usize) -> String {
    let mut source = String::from("x = ");
    source.push_str(&"(".repeat(depth));
    source.push('1');
    source.push_str(&")".repeat(depth));
    source.push('\n');
    source
}

#[test]
fn budget_allows_depth_128_and_refuses_129() -> Result<(), String> {
    if nesting_budget_reason(&nested(MAX_PYTHON_PARSE_NESTING_DEPTH)).is_some() {
        return Err("depth 128 is under the abort threshold and must stay parseable".to_string());
    }
    let reason = nesting_budget_reason(&nested(MAX_PYTHON_PARSE_NESTING_DEPTH + 1))
        .ok_or_else(|| "depth 129 must trip the parse budget".to_string())?;
    if reason != format!("parse_budget: nesting depth exceeded {MAX_PYTHON_PARSE_NESTING_DEPTH}") {
        return Err(format!("unexpected budget reason: {reason}"));
    }
    Ok(())
}

#[test]
fn flat_calls_and_comment_nesting_do_not_trip() -> Result<(), String> {
    let flat = format!("x = {}\n", "()".repeat(200));
    if nesting_budget_reason(&flat).is_some() {
        return Err("sequential calls are depth 1 and must not trip".to_string());
    }
    let comment = format!("# {}\nx = 1\n", "(".repeat(400));
    if nesting_budget_reason(&comment).is_some() {
        return Err("brackets inside a comment are not parser nesting".to_string());
    }
    Ok(())
}

#[test]
fn string_hash_does_not_hide_following_code() -> Result<(), String> {
    let mut source = String::from("x = \"foo # \" + ");
    source.push_str(&nested(MAX_PYTHON_PARSE_NESTING_DEPTH + 1));
    if nesting_budget_reason(&source).is_none() {
        return Err("a # inside a string must not comment out the following call".to_string());
    }
    let mut raw = String::from("x = r\"foo \\\" # \" + ");
    raw.push_str(&nested(MAX_PYTHON_PARSE_NESTING_DEPTH + 1));
    if nesting_budget_reason(&raw).is_none() {
        return Err("a raw string must not swallow the following call".to_string());
    }
    Ok(())
}

#[test]
fn unbalanced_brackets_in_separate_strings_do_not_accumulate() -> Result<(), String> {
    let rows = "    (\"\\x1b[1mx\", \"\\x1b[0m\"),\n".repeat(MAX_PYTHON_PARSE_NESTING_DEPTH);
    let table = format!("TABLE = [\n{rows}]\n");
    if let Some(reason) = nesting_budget_reason(&table) {
        return Err(format!(
            "string literals must not leave brackets open for the file: {reason}"
        ));
    }
    let tripled = format!("TABLE = [\n{}]\n", "    \"\"\"[[[\"\"\",\n".repeat(200));
    if let Some(reason) = nesting_budget_reason(&tripled) {
        return Err(format!("triple-quoted brackets accumulated: {reason}"));
    }
    let mut real = format!("TABLE = [\n{rows}]\nx = ");
    real.push_str(&nested(MAX_PYTHON_PARSE_NESTING_DEPTH + 1));
    if nesting_budget_reason(&real).is_none() {
        return Err("real nesting after string literals must still decline".to_string());
    }
    Ok(())
}

#[test]
fn string_literals_fail_closed_when_they_themselves_are_deep() -> Result<(), String> {
    let literal = format!(
        "x = \"{}\"\n",
        "(".repeat(MAX_PYTHON_PARSE_NESTING_DEPTH + 1)
    );
    if nesting_budget_reason(&literal).is_none() {
        return Err(
            "deep brackets inside a string are declined rather than handed to the parser"
                .to_string(),
        );
    }
    Ok(())
}
