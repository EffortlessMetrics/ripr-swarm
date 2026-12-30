#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::{
    AssertionContextRefusal, EscapeAllowances, OperandTry, TRUSTED_MACRO_NAMES, has_escape_among,
    macro_exit,
};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::{self, AstNode};

fn test_body_refusal(body: &str) -> Option<AssertionContextRefusal> {
    let source = format!(
        "macro_rules! five {{ () => {{ 5 }} }}\nmacro_rules! leave {{ () => {{ return }} }}\n#[test]\nfn pins() {{\n    {body}\n}}\n"
    );
    let parse = parse_clean_source_file(&source)?;
    let body_node = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body())
        .map(|block| block.syntax().clone())?;
    let exits = macro_exit::macros_defined_with_an_exit(parse.tree().syntax());
    has_escape_among(
        &body_node,
        TRUSTED_MACRO_NAMES,
        &std::collections::BTreeMap::new(),
        &[],
        &[],
        EscapeAllowances {
            matches: false,
            drop_ins: false,
            skip_closure_exits: false,
        },
        OperandTry::MayLeave,
        Some(&|name| exits.contains(name)),
    )
}

#[test]
fn a_later_exit_macro_overrides_an_earlier_unread_macro() {
    for stmt_body in [
        "let _x = five!();\n    leave!();\n    assert_eq!(f(5), 7);",
        "leave!();\n    let _x = five!();\n    assert_eq!(f(5), 7);",
    ] {
        assert_eq!(
            test_body_refusal(stmt_body),
            Some(AssertionContextRefusal::OpaqueMacro("leave".to_string())),
            "{stmt_body}"
        );
    }
}

#[test]
fn an_unread_macro_alone_still_refuses_as_unread() {
    assert_eq!(
        test_body_refusal("let _x = five!();\n    assert_eq!(f(5), 7);"),
        Some(AssertionContextRefusal::UnreadMacro("five".to_string()))
    );
}
