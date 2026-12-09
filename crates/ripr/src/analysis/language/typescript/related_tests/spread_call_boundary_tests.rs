#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::contains_call_name;

#[test]
fn spread_is_a_call_and_member_access_is_not() -> Result<(), String> {
    let cases = [
        ("[...steps(4)]", true),
        ("Array.from(steps(4))", true),
        ("steps(4)", true),
        ("obj.steps(4)", false),
        ("obj?.steps(4)", false),
        ("notsteps(4)", false),
        ("// steps(4)", false),
        ("const steps = 1; steps(4)", true),
    ];
    for (text, expected) in cases {
        let actual = contains_call_name(text, "steps");
        if actual != expected {
            return Err(format!("{text}: expected call={expected}, got {actual}"));
        }
    }
    Ok(())
}
