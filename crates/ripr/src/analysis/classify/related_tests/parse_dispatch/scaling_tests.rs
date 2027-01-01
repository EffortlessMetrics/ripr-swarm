#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
//! Parse-result assertion admission stays correct and scales linearly (#22234).

use super::super::RustIndex;
use crate::analysis::classify::assertion_misses_parse_result;
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::rust_index::summarize_file;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn library_source(assertions: usize) -> String {
    let mut source = String::from(
        "use std::str::FromStr;\n\
         #[derive(Debug, PartialEq)]\n",
    );
    source.push_str("pub enum U {");
    for i in 0..assertions {
        if i > 0 {
            source.push_str(", ");
        }
        source.push_str(&format!("V{i}"));
    }
    source.push_str("}\n#[derive(Debug, PartialEq)] pub struct Bad;\n");
    source.push_str("impl FromStr for U {\n    type Err = Bad;\n    fn from_str(s: &str) -> Result<Self, Bad> {\n        match s {\n");
    for i in 0..assertions {
        source.push_str(&format!("            \"w{i}\" => Ok(Self::V{i}),\n"));
    }
    source.push_str("            _ => Err(Bad),\n        }\n    }\n}\n");
    source
}

fn integration_test_source(assertions: usize) -> (String, usize) {
    let mut source = String::from("use demo::U;\n#[test]\nfn t() {\n");
    let first_assertion_line = 3;
    for i in 0..assertions {
        source.push_str(&format!(
            "    assert_eq!(\"w{i}\".parse::<U>().unwrap(), U::V{i});\n"
        ));
    }
    source.push('}');
    source.push('\n');
    (source, first_assertion_line)
}

fn index_for_fixture(assertions: usize) -> Result<(RustIndex, FunctionSummary), String> {
    let lib_path = PathBuf::from("src/lib.rs");
    let test_path = PathBuf::from("tests/t.rs");
    let lib_facts = summarize_file(lib_path.clone(), library_source(assertions));
    let test_facts = summarize_file(test_path.clone(), integration_test_source(assertions).0);
    let owner = lib_facts
        .functions
        .iter()
        .find(|function| function.name == "from_str")
        .cloned()
        .ok_or("fixture must index `from_str`")?;
    if !matches!(owner.item.container, FunctionContainer::TraitImpl { .. }) {
        return Err("owner must be a trait impl method".to_string());
    }
    let mut index = RustIndex::default();
    index.insert_file_only(lib_path, lib_facts);
    let tests = test_facts.tests.clone();
    index.insert_file_only(test_path, test_facts);
    if tests.is_empty() {
        return Err("fixture must parse at least one test".to_string());
    }
    index.extend_tests(tests);
    Ok((index, owner))
}

/// Each `assert_eq!(\"wN\".parse::<U>().unwrap(), U::VN)` observes its parse.
#[test]
fn assert_eq_on_parse_result_is_not_withheld() -> Result<(), String> {
    let (index, owner) = index_for_fixture(3)?;
    let first_line = 3;
    let misses = assertion_misses_parse_result(
        &index,
        &owner,
        &index.tests()[0],
        first_line,
        "assert_eq!(\"w0\".parse::<U>().unwrap(), U::V0);",
        "\"w7\" => Ok(Self::V1),",
    );
    if misses {
        return Err("assert_eq on the parse result must observe the owner".to_string());
    }
    Ok(())
}

/// One related test with many parse assertions must build parse prep once.
#[test]
fn many_parse_assertions_reuse_one_prep_table() -> Result<(), String> {
    const ASSERTIONS: usize = 150;
    const REPEATS: usize = 4;
    let (index, owner) = index_for_fixture(ASSERTIONS)?;
    let first_line = 3;
    let test = index.tests().first().ok_or("fixture must index one test")?;
    let changed = "\"w7\" => Ok(Self::V7),";
    let started = Instant::now();
    for repeat in 0..REPEATS {
        for i in 0..ASSERTIONS {
            let line = first_line + i;
            let text = format!("assert_eq!(\"w{i}\".parse::<U>().unwrap(), U::V{i});");
            if assertion_misses_parse_result(&index, &owner, test, line, &text, changed) {
                return Err(format!(
                    "repeat {repeat} assertion {i}: parse result must be observed"
                ));
            }
        }
    }
    let elapsed = started.elapsed();
    let builds = index.call_identity_memos.parse_assertion_prep_build_count();
    if builds != 1 {
        return Err(format!(
            "expected one prep build for {ASSERTIONS} assertions x {REPEATS} passes, saw {builds}; elapsed {elapsed:?}"
        ));
    }

    // Quadratic rescans of a 150-line test body were multi-second; linear
    // reuse should stay well under one second on ordinary CI hosts.
    if elapsed > Duration::from_secs(3) {
        return Err(format!(
            "{ASSERTIONS} assertions x {REPEATS} admission passes took {elapsed:?}"
        ));
    }
    Ok(())
}

fn index_with_two_parse_tests(assertions: usize) -> Result<(RustIndex, FunctionSummary), String> {
    let lib_path = PathBuf::from("src/lib.rs");
    let test_path = PathBuf::from("tests/t.rs");
    let lib_facts = summarize_file(lib_path.clone(), library_source(assertions));
    let mut test_source = String::from("use demo::U;\n#[test]\nfn t_a() {\n");
    for i in 0..assertions {
        test_source.push_str(&format!(
            "    assert_eq!(\"w{i}\".parse::<U>().unwrap(), U::V{i});\n"
        ));
    }
    test_source.push_str("}\n#[test]\nfn t_b() {\n");
    test_source.push_str("    assert_eq!(\"w1\".parse::<U>().unwrap(), U::V1);\n}\n");
    let test_facts = summarize_file(test_path.clone(), test_source);
    let owner = lib_facts
        .functions
        .iter()
        .find(|function| function.name == "from_str")
        .cloned()
        .ok_or("fixture must index `from_str`")?;
    let mut index = RustIndex::default();
    index.insert_file_only(lib_path, lib_facts);
    let tests = test_facts.tests.clone();
    index.insert_file_only(test_path, test_facts);
    if tests.len() < 2 {
        return Err("fixture must index two tests".to_string());
    }
    index.extend_tests(tests);
    Ok((index, owner))
}

/// Distinct related tests that share a start line must not share one prep table (#9567).
#[test]
fn same_start_line_tests_keep_separate_prep() -> Result<(), String> {
    let (index, owner) = index_with_two_parse_tests(1)?;
    let test_a = index
        .tests()
        .iter()
        .find(|test| test.name == "t_a")
        .ok_or("missing t_a")?
        .clone();
    let mut test_b = index
        .tests()
        .iter()
        .find(|test| test.name == "t_b")
        .ok_or("missing t_b")?
        .clone();
    // Extraction can record different start lines; force the shared-line collision
    // that related-test dedup still keeps as two tests (#9567).
    test_b.start_line = test_a.start_line;
    let changed = "\"w0\" => Ok(Self::V0),";
    let line_a = test_a.start_line + 1;
    let line_b = test_b.start_line + 1;
    if assertion_misses_parse_result(
        &index,
        &owner,
        &test_a,
        line_a,
        "assert_eq!(\"w0\".parse::<U>().unwrap(), U::V0);",
        changed,
    ) {
        return Err("test_a must observe its parse result".to_string());
    }
    if assertion_misses_parse_result(
        &index,
        &owner,
        &test_b,
        line_b,
        "assert_eq!(\"w1\".parse::<U>().unwrap(), U::V1);",
        changed,
    ) {
        return Err("test_b must observe its parse result".to_string());
    }
    let builds = index.call_identity_memos.parse_assertion_prep_build_count();
    if builds != 2 {
        return Err(format!(
            "expected two prep builds for distinct same-line tests, saw {builds}"
        ));
    }
    Ok(())
}

/// Growing assertion count should scale roughly linearly, not quadratically.
///
/// A busy runner takes the processor away after a few milliseconds, which hits
/// one long batch and spares a short one. So several small batches, together
/// about as long as the large one, are timed against it, and each side keeps
/// its fastest of several rounds. Every batch has a new index: a reused one
/// would answer from the prep table of the batch before.
#[test]
fn parse_assertion_admission_scales_linearly() -> Result<(), String> {
    const ROUNDS: usize = 10;
    const SMALL_BATCHES: usize = 5;
    let changed = "\"w1\" => Ok(Self::V1),";
    let first_line = 3;
    let time_batches = |batches: usize, count: usize| -> Result<Duration, String> {
        let indexes = (0..batches)
            .map(|_| index_for_fixture(count))
            .collect::<Result<Vec<_>, _>>()?;
        let started = Instant::now();
        for (index, owner) in &indexes {
            let test = index.tests().first().ok_or("fixture must index one test")?;
            for i in 0..count {
                let line = first_line + i;
                let text = format!("assert_eq!(\"w{i}\".parse::<U>().unwrap(), U::V{i});");
                let _ = assertion_misses_parse_result(index, owner, test, line, &text, changed);
            }
        }
        Ok(started.elapsed())
    };

    let mut small_elapsed = Duration::MAX;
    let mut large_elapsed = Duration::MAX;
    for _ in 0..ROUNDS {
        small_elapsed = small_elapsed.min(time_batches(SMALL_BATCHES, 40)?);
        large_elapsed = large_elapsed.min(time_batches(1, 120)?);
    }
    let small_elapsed = small_elapsed / SMALL_BATCHES as u32;
    // 3x more assertions: allow generous overhead, refuse ~9x quadratic growth.
    let ratio = large_elapsed.as_secs_f64() / small_elapsed.as_secs_f64().max(1e-9);
    if ratio > 8.0 {
        return Err(format!(
            "120 assertions took {ratio:.1}x longer than 40 ({large_elapsed:?} vs {small_elapsed:?})"
        ));
    }
    Ok(())
}
