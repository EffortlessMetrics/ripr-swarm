//! #20467: promoted `assert!(owner == literal)` must share RIPR-SPEC-0197
//! execution admission with its `assert_eq!` twin in conditional contexts.

use super::*;
use crate::analysis::syntax::parser_oracles_for_function;

const SCORE_LIB: &str = "pub fn score(n: u32) -> u32 {\n    if n > 0 { n - 10 } else { 0 }\n}\n";

fn module(test_body: &str) -> String {
    format!(
        "{SCORE_LIB}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn gated() {{\n        {test_body}\n    }}\n}}\n"
    )
}

fn admission_pair(source: &str, assert_line_prefix: &str) -> Result<(bool, bool), String> {
    let index = super::index(&[(super::LIB, source)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "gated")
        .ok_or("premise: `gated` is indexed")?;
    let owner = owner(&index, "score");
    let probe = return_probe(owner, "n - 10");
    let pin = OwnerReturnPin::establish(&probe, owner, &index)
        .ok_or("premise: `score` establishes a return pin")?;
    let syntax = OwnerPinSyntax::default();
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with(assert_line_prefix))
        .ok_or_else(|| format!("premise: oracle starting with `{assert_line_prefix}`"))?;
    let equality_admitted =
        syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index);
    let pin_admitted = pin.admits(test, &assertion, &index, &|_, _| false, &syntax);
    Ok((equality_admitted, pin_admitted))
}

#[test]
fn concrete_bang_conditional_admission_matches_assert_eq_twin() -> Result<(), String> {
    let env_if = "if std::env::var(\"NOPE_A\").is_ok() {";
    let bang = format!("{env_if} assert!(score(100) == 90); }}");
    let eq = format!("{env_if} assert_eq!(score(100), 90); }}");
    let match_arm = "match 1 { 2 => { assert!(score(100) == 90); } _ => {} }";
    let match_eq = "match 1 { 2 => { assert_eq!(score(100), 90); } _ => {} }";

    for (label, body, prefix) in [
        ("env_if_bang", bang.as_str(), "assert!(score(100) == 90)"),
        ("env_if_eq", eq.as_str(), "assert_eq!(score(100), 90)"),
        ("match_arm_bang", match_arm, "assert!(score(100) == 90)"),
        ("match_arm_eq", match_eq, "assert_eq!(score(100), 90)"),
    ] {
        let (equality, pin) = admission_pair(&module(body), prefix)?;
        assert!(
            !equality,
            "{label}: equality execution admission must refuse the conditional assertion"
        );
        assert!(
            !pin,
            "{label}: owner return pin must refuse when execution admission refuses"
        );
        assert_eq!(
            equality, pin,
            "{label}: pin admission must match equality admission"
        );
    }
    Ok(())
}
