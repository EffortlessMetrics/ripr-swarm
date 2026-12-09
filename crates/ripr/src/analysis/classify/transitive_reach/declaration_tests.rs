#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::transitive_reach"))]
use super::*;

fn call(line: usize, name: &str, text: &str) -> CallFact {
    CallFact {
        line,
        name: name.to_string(),
        text: text.to_string().into(),
    }
}

#[test]
fn a_declaration_is_not_a_call_but_a_one_line_self_call_is() {
    let calls = [
        call(1, "parse", "fn parse() -> u32 {"),
        call(2, "parse", "parse(1)"),
    ];
    let kept: Vec<_> = calls_after_definition("parse", &calls)
        .map(|c| c.line)
        .collect();
    assert_eq!(kept, vec![2]);
    let one_line = [call(
        1,
        "parse",
        "#[test] fn parse() { assert!(parse(\"1\").is_ok()); }",
    )];
    assert_eq!(calls_after_definition("parse", &one_line).count(), 1);
    let delegating = [call(
        1,
        "build",
        "fn build(&self) -> X { self.inner.build() }",
    )];
    assert_eq!(calls_after_definition("build", &delegating).count(), 1);
    // `fn build_all(` is not `fn build(`.
    let other = [call(1, "build", "fn build_all() { build() }")];
    assert_eq!(calls_after_definition("build", &other).count(), 1);
    // The declaration fact can sit below an attribute line.
    let attributed = [call(2, "build", "fn build(&self) -> X {")];
    assert_eq!(calls_after_definition("build", &attributed).count(), 0);
}
