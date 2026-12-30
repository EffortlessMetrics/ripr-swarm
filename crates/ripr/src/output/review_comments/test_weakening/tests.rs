#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use std::path::PathBuf;

fn test(name: &str, lost_assertions: usize) -> WeakenedTest {
    WeakenedTest {
        file: PathBuf::from("tests/pricing.rs"),
        name: name.to_string(),
        lost_assertions,
    }
}

#[test]
fn the_warning_names_the_tests_and_counts_the_rest() -> Result<(), String> {
    assert_eq!(warning(&[]), None);
    let one = warning(&[test("far", 1), test("near", 2)]).ok_or("no warning")?;
    assert!(is_weakened_tests_warning(&one), "{one}");
    assert!(
        one.contains(
            "in `far` in tests/pricing.rs (1 assertion), `near` in tests/pricing.rs (2 assertions). "
        ),
        "{one}"
    );
    let many = (0..7)
        .map(|at| test(&format!("t{at}"), 1))
        .collect::<Vec<_>>();
    let many = warning(&many).ok_or("no warning")?;
    assert!(
        many.contains("`t4`") && !many.contains("`t5`") && many.contains(", and 2 more."),
        "{many}"
    );
    Ok(())
}
