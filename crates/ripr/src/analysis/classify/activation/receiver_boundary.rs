#![cfg(not(ripr_lib_test_skip = "analysis::classify::activation"))]
//! A receiver constructor that stores the boundary reaches the owner (#17810,
//! RIPR-SPEC-0158).

use super::*;
use crate::analysis::facts::OwnedRustIndex;
use crate::analysis::rust_index::RustIndex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn facts_for(ctor_body: &str, test_body: &str) -> Result<Vec<ValueFact>, String> {
    facts_with_owner(
        ctor_body,
        "pub const fn is_zero(&self) -> bool { self.0 == 0 }",
        test_body,
    )
}

fn facts_with_owner(
    ctor_body: &str,
    owner_source: &str,
    test_body: &str,
) -> Result<Vec<ValueFact>, String> {
    let source = format!(
        "pub struct ByteSize(pub u64);\n\
impl ByteSize {{\n\
    pub const fn b(b: u64) -> Self {{ {ctor_body} }}\n\
    pub const fn kib(size: u64) -> Self {{ Self(size * 1024) }}\n\
    {owner_source}\n\
}}\n\
#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n{test_body}\n    }}\n}}\n"
    );
    let parsed =
        crate::analysis::syntax::ra::summarize_file_with_parser(Path::new("src/lib.rs"), &source)?;
    let mut by_file = BTreeMap::new();
    by_file.insert(PathBuf::from("src/lib.rs"), parsed.clone());
    let index = RustIndex::from_owned(OwnedRustIndex {
        functions: parsed.functions.clone(),
        tests: parsed.tests.clone(),
        files: by_file,
        ..Default::default()
    });
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "is_zero")
        .ok_or("missing owner")?;
    let tests: Vec<&TestSummary> = index.tests().iter().collect();
    Ok(receiver_constructor_boundary_facts(
        owner, "self.0", "0", &tests, &index,
    ))
}

#[test]
fn a_constructor_that_stores_zero_unchanged_reaches_the_boundary() -> Result<(), String> {
    let facts = facts_for("Self(b)", "        assert!(ByteSize::b(0).is_zero());")?;
    assert_eq!(facts.len(), 1);
    assert!(facts[0].text.contains("receiver constructor stores 0"));
    Ok(())
}

#[test]
fn a_tuple_struct_literal_receiver_reaches_the_boundary() -> Result<(), String> {
    let facts = facts_for("Self(b)", "        assert!(ByteSize(0).is_zero());")?;
    assert_eq!(facts.len(), 1);
    Ok(())
}

#[test]
fn nonzero_receivers_never_credit_the_zero_boundary() -> Result<(), String> {
    let facts = facts_for(
        "Self(b)",
        "        assert!(!ByteSize::b(1).is_zero());\n        assert!(!ByteSize::kib(1).is_zero());",
    )?;
    assert!(facts.is_empty());
    Ok(())
}

#[test]
fn a_constructor_that_transforms_the_argument_credits_the_stored_value_only() -> Result<(), String>
{
    // `b(1)` stores 1024, not 0: the argument literal is not the boundary.
    let facts = facts_for(
        "Self(b * 1024)",
        "        assert!(!ByteSize::b(1).is_zero());",
    )?;
    assert!(facts.is_empty());
    Ok(())
}

#[test]
fn an_unreadable_receiver_on_the_line_refuses_the_whole_line() -> Result<(), String> {
    let facts = facts_for(
        "Self(b)",
        "        let size = make();\n        assert!(ByteSize::b(0).is_zero() && size.is_zero());",
    )?;
    assert!(facts.is_empty());
    Ok(())
}

#[test]
fn an_owner_with_a_decision_before_the_comparison_reads_nothing() -> Result<(), String> {
    let facts = facts_with_owner(
        "Self(b)",
        "pub const fn is_zero(&self) -> bool { if self.0 > 9 { return false; } self.0 == 0 }",
        "        assert!(ByteSize::b(0).is_zero());",
    )?;
    assert!(facts.is_empty());
    Ok(())
}

#[test]
fn a_transforming_constructor_credits_a_zero_argument_that_stores_zero() -> Result<(), String> {
    // Paired positive: `b(0)` stores `0 * 1024` = 0, so the reader does credit.
    let facts = facts_for(
        "Self(b * 1024)",
        "        assert!(ByteSize::b(0).is_zero());",
    )?;
    assert_eq!(facts.len(), 1);
    Ok(())
}

#[test]
fn a_mutated_receiver_is_not_credited_but_the_plain_one_is() -> Result<(), String> {
    let plain = facts_for("Self(b)", "        assert!(ByteSize::b(0).is_zero());")?;
    assert_eq!(plain.len(), 1);
    let mutated = facts_for(
        "Self(b)",
        "        let mut s = ByteSize::b(0);\n        s.0 = 5;\n        assert!(s.is_zero());",
    )?;
    assert!(mutated.is_empty());
    Ok(())
}

#[test]
fn a_different_type_constructor_is_not_credited_but_the_owner_type_is() -> Result<(), String> {
    let own = facts_for("Self(b)", "        assert!(ByteSize::b(0).is_zero());")?;
    assert_eq!(own.len(), 1);
    let other = facts_for("Self(b)", "        assert!(Other::b(0).is_zero());")?;
    assert!(other.is_empty());
    Ok(())
}

#[test]
fn a_clamping_constructor_is_not_credited() -> Result<(), String> {
    let plain = facts_for("Self(b)", "        assert!(ByteSize::b(0).is_zero());")?;
    assert_eq!(plain.len(), 1);
    let clamped = facts_for(
        "Self(if b == 0 { 1 } else { b })",
        "        assert!(ByteSize::b(0).is_zero());",
    )?;
    assert!(clamped.is_empty());
    Ok(())
}

#[test]
fn a_cloned_receiver_is_not_credited() -> Result<(), String> {
    let plain = facts_for("Self(b)", "        assert!(ByteSize::b(0).is_zero());")?;
    assert_eq!(plain.len(), 1);
    let cloned = facts_for(
        "Self(b)",
        "        assert!(ByteSize::b(0).clone().is_zero());",
    )?;
    assert!(cloned.is_empty());
    Ok(())
}

#[test]
fn two_owner_calls_on_one_line_are_not_credited() -> Result<(), String> {
    let single = facts_for("Self(b)", "        assert!(ByteSize::b(0).is_zero());")?;
    assert_eq!(single.len(), 1);
    let doubled = facts_for(
        "Self(b)",
        "        assert!(ByteSize::b(0).is_zero()); assert!(!ByteSize::b(1).is_zero());",
    )?;
    assert!(doubled.is_empty());
    Ok(())
}
