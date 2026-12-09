#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::helper_transfer"))]
use super::{invocations_naming, may_hand_name_to_macro};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::AstNode;

fn names(body: &str, owner: &str) -> Vec<String> {
    let Some(parse) = parse_clean_source_file(body) else {
        return vec!["<parse failed>".to_string()];
    };
    invocations_naming(parse.tree().syntax(), owner)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn owner_identifier_token_in_any_delimiter_names_the_macro() {
    for body in [
        "fn doubled_rate() -> u32 { twice!(base_rate) }",
        "fn doubled_rate() -> u32 { twice![base_rate] }",
        "fn doubled_rate() -> u32 { twice! { base_rate } }",
        "fn doubled_rate() -> u32 { let x = 1; twice!(x, base_rate) }",
    ] {
        assert_eq!(names(body, "base_rate"), ["twice"], "{body}");
    }
}

#[test]
fn prefilter_keeps_every_naming_body_and_skips_macro_free_or_partial_words() {
    for body in [
        "fn doubled_rate() -> u32 { twice!(base_rate) }",
        "fn doubled_rate() -> u32 { twice![base_rate] }",
        "fn doubled_rate() -> u32 { twice!(x,base_rate) }",
    ] {
        assert!(may_hand_name_to_macro(body, "base_rate"), "{body}");
    }
    for body in [
        "fn doubled_rate() -> u32 { base_rate() + 1 }",
        "fn doubled_rate() -> u32 { twice!(base_rates) }",
        "fn doubled_rate() -> u32 { twice!(my_base_rate) }",
    ] {
        assert!(!may_hand_name_to_macro(body, "base_rate"), "{body}");
    }
}

#[test]
fn string_comment_field_path_and_macro_name_tokens_never_match() {
    for body in [
        "fn doubled_rate() -> u32 { twice!(\"base_rate\") }",
        "fn doubled_rate() -> u32 { twice!(other /* base_rate */) }",
        "fn doubled_rate() -> u32 { twice!(self.base_rate) }",
        "fn doubled_rate() -> u32 { twice!(rates::base_rate) }",
        "fn doubled_rate() -> u32 { twice!(base_rate!()) }",
        "fn doubled_rate() -> u32 { twice!(other_rate) }",
        "fn doubled_rate() -> u32 { twice!(base_rates) }",
        "fn doubled_rate() -> u32 { base_rate + 1 }",
    ] {
        assert!(names(body, "base_rate").is_empty(), "{body}");
    }
}

#[test]
fn qualified_macro_path_yields_an_unresolvable_name() {
    assert_eq!(
        names(
            "fn doubled_rate() -> u32 { m::twice!(base_rate) }",
            "base_rate"
        ),
        [""]
    );
}

fn chain_for(source: &str) -> Result<super::super::HelperChain, String> {
    let path = std::path::PathBuf::from("src/lib.rs");
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
    let index =
        crate::analysis::facts::RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: [(path, facts)].into_iter().collect(),
            ..Default::default()
        });
    Ok(super::super::resolve_chain("base_rate", &index, true, &[]))
}

const RULE: &str = "macro_rules! twice { ($f:ident) => { $f() * 2 }; }\n";
const OWNER: &str = "pub fn base_rate() -> u32 { 7 }\n";

#[test]
fn local_macro_identifier_argument_is_a_non_forwarding_hop() -> Result<(), String> {
    let chain = chain_for(&format!(
        "{RULE}{OWNER}pub fn doubled_rate() -> u32 {{ twice!(base_rate) }}\n"
    ))?;
    assert_eq!(chain.hops.len(), 1, "{chain:?}");
    assert_eq!(chain.hops[0].caller.name, "doubled_rate");
    assert!(chain.hops[0].through_macro);
    assert!(chain.hops[0].arguments.is_empty());
    assert!(!super::super::chain_forwards_owner_result(
        "base_rate",
        &chain
    ));
    Ok(())
}

#[test]
fn unresolvable_or_ambiguous_macro_edges_stay_unrelated() -> Result<(), String> {
    for source in [
        // No local definition: the macro is not known to call anything.
        format!("{OWNER}pub fn doubled_rate() -> u32 {{ twice!(base_rate) }}\n"),
        // Two definitions of the same macro name.
        format!(
            "{RULE}mod m {{ macro_rules! twice {{ ($f:ident) => {{ 0 }}; }} }}\n{OWNER}pub fn doubled_rate() -> u32 {{ twice!(base_rate) }}\n"
        ),
        // Two functions hand the owner to the macro.
        format!(
            "{RULE}{OWNER}pub fn doubled_rate() -> u32 {{ twice!(base_rate) }}\npub fn again() -> u32 {{ twice!(base_rate) }}\n"
        ),
        // The owner name is only a string literal argument.
        format!("{RULE}{OWNER}pub fn doubled_rate() -> u32 {{ twice!(\"base_rate\") }}\n"),
        // A local or parameter of the owner's name is what the macro gets.
        format!(
            "{RULE}{OWNER}pub fn doubled_rate() -> u32 {{ let base_rate = || 3; twice!(base_rate) }}\n"
        ),
        format!(
            "{RULE}{OWNER}pub fn doubled_rate(base_rate: fn() -> u32) -> u32 {{ twice!(base_rate) }}\n"
        ),
    ] {
        let chain = chain_for(&source)?;
        assert!(chain.hops.is_empty(), "{source}: {chain:?}");
    }
    Ok(())
}
