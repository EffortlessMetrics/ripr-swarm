#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::redefined_later;
use rustpython_parser::{Parse, ast};

fn suite(source: &str) -> Result<ast::Suite, String> {
    ast::Suite::parse(source, "test_big.py").map_err(|error| error.to_string())
}

#[test]
fn only_a_later_def_of_the_same_name_redefines() -> Result<(), String> {
    let rows = [
        ("def gate(): pass\n", true),
        ("async def gate(): pass\n", false),
        // A later class or assignment takes a name without a `def`.
        ("class gate: pass\n", false),
        ("def other(): pass\n", false),
        ("class Late: pass\n", true),
        ("other = 1\n", false),
        ("def Late(): pass\n", false),
        ("class other: pass\n", false),
    ];
    let source: String = rows.iter().map(|(line, _)| *line).collect();
    let expected: Vec<bool> = rows.iter().map(|(_, redefined)| *redefined).collect();
    assert_eq!(redefined_later(&suite(&source)?), expected);
    Ok(())
}

#[test]
fn redefinitions_stay_linear_on_a_large_test_file() -> Result<(), String> {
    // Each `def` looked ahead over the rest of the file, so the nightly
    // `python-test-lines` size cell grew with the square of the tests.
    let tests = |count: usize| -> Result<ast::Suite, String> {
        suite(
            &(0..count)
                .map(|index| format!("def test_{index}(): pass\n"))
                .collect::<String>(),
        )
    };
    let (small, large) = (tests(2_000)?, tests(4_000)?);
    crate::testing::scale::Retry::Paired.assert_growth_within(
        "python redefined defs",
        2_000,
        4_000,
        3,
        |count| {
            let suite = if count == 2_000 { &small } else { &large };
            assert!(!redefined_later(suite).contains(&true));
        },
    );
    Ok(())
}
