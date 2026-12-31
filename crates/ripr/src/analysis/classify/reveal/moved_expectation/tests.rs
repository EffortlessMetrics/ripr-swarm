#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]

use super::{
    Mention, bare_err_const_name, declared_constant, expected_depends_only_on_item, mentions,
    owner_call_expression, use_renames,
};

fn mention(qualifier: Option<&str>, name: &str, called: bool, is_macro: bool) -> Mention {
    Mention {
        qualifier: qualifier.map(str::to_string),
        name: name.to_string(),
        called,
        is_macro,
    }
}

#[test]
fn mentions_leave_out_members_qualifiers_and_literals() {
    let found = mentions("a::want(LIMIT, 10).max(b.size) + Quota::E != two!() // OTHER\n");
    let expected = [
        mention(Some("a"), "want", true, false),
        mention(None, "LIMIT", false, false),
        mention(None, "b", false, false),
        mention(Some("Quota"), "E", false, false),
        mention(None, "two", false, true),
    ];
    assert_eq!(found, expected.into_iter().collect());
}

#[test]
fn renames_are_read_from_use_statements_only() {
    let source =
        "use s::want::OVER as WANT;\nuse s::{a::E as F, G};\nfn t() { let x = 1 as u8; }\n";
    let renames = use_renames(source);
    assert_eq!(
        renames.get("WANT").map(String::as_str),
        Some("s::want::OVER")
    );
    assert_eq!(renames.get("F").map(String::as_str), Some("a::E"));
    assert_eq!(renames.len(), 2);
}

#[test]
fn bare_err_const_name_reads_a_single_constant() {
    assert_eq!(bare_err_const_name("Err(MSG)").as_deref(), Some("MSG"));
    assert_eq!(
        bare_err_const_name("Err::<i32, &'static str>(MSG)").as_deref(),
        Some("MSG")
    );
    assert_eq!(bare_err_const_name("Err(Error::Big)"), None);
}

#[test]
fn expected_depends_only_on_item_ignores_other_names() {
    assert!(expected_depends_only_on_item("MSG", "Err(MSG)"));
    assert!(!expected_depends_only_on_item("MSG", "Err(Error::Big)"));
}

#[test]
fn owner_call_expression_finds_the_call() {
    assert_eq!(
        owner_call_expression("parse(10)", "parse").as_deref(),
        Some("parse(10)")
    );
    assert_eq!(owner_call_expression("parse(10) + 1", "parse"), None);
}

#[test]
fn a_constant_declaration_is_told_from_a_mention() {
    let source = "fn t() { f(WANT); }\nconst WANTED: u8 = 1;\nstatic WANT: u8 = LIMIT + 2;\n";
    assert_eq!(
        declared_constant(source, "WANT").as_deref(),
        Some("LIMIT + 2")
    );
    assert_eq!(declared_constant("f(WANT); g(&WANT);", "WANT"), None);
}
