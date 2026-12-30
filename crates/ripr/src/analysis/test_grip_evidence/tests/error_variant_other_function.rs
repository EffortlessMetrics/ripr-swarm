//! #20497: a test that pins another function lends an error-variant seam no
//! oracle. `Err(E::Empty)` in `b` is the variant `c` also returns, so
//! `assert_eq!(c(&[]), Err(E::Empty))` says nothing about `b` once a test
//! that runs `b` is related. A test that asserts on `b` itself keeps its
//! credit. With no test tied to `b` by a relation that establishes reach the
//! lent oracle stays, as for the other kinds (#12434): refusing it would
//! claim a test runs code nothing is seen calling. The full and the compact
//! entry points must agree.

use super::*;

fn published_for(extra_tests: &str) -> Result<(Vec<OracleStrength>, bool), String> {
    let prod = format!(
        "#[derive(Debug, PartialEq)]\npub enum E {{ Empty, Odd }}\n\
         pub fn c(x: &[u8]) -> Result<(), E> {{\n    if x.is_empty() {{\n        return Err(E::Empty);\n    }}\n    Ok(())\n}}\n\
         pub fn b(x: &[u8]) -> Result<(), E> {{\n    if x.is_empty() {{\n        return Err(E::Empty);\n    }}\n    if x.len() % 2 != 0 {{\n        return Err(E::Odd);\n    }}\n    Ok(())\n}}\n\
         #[cfg(test)]\nmod tests {{\n    use super::*;\n    {extra_tests}\n}}\n"
    );
    let files: Vec<(PathBuf, &str)> = vec![(PathBuf::from("src/lib.rs"), prod.as_str())];
    let index = index_from_files(&files)?;
    let seams = inventory_seams_from_index(&[PathBuf::from("src/lib.rs")], &index);
    let variant = seams
        .iter()
        .find(|s| {
            s.kind() == SeamKind::ErrorVariant
                && s.owner().ends_with("::b")
                && s.expression().contains("E::Empty")
        })
        .ok_or_else(|| "error-variant seam for Err(E::Empty) in b present".to_string())?;
    let full = evidence_for_seam(variant, &index);
    let context = CompactGripContext::new(&index);
    let compact = compact_evidence_for_seam(variant, &context);
    let published = full
        .related_tests
        .iter()
        .map(|grip| grip.oracle_strength.clone())
        .collect();
    let agree = full.observe.state == compact.observe.state
        && full.discriminate.state == compact.discriminate.state;
    Ok((published, agree))
}

const OTHER: &str = "#[test] fn c_rejects_empty() { assert_eq!(c(&[]), Err(E::Empty)); }";

#[test]
fn a_test_pinning_another_function_lends_an_error_variant_no_oracle() -> Result<(), String> {
    let (with_runner, agree) = published_for(&format!(
        "{OTHER} #[test] fn b_accepts_a_pair() {{ assert_eq!(b(&[1, 2]), Ok(())); }}"
    ))?;
    assert!(agree, "full and compact agree");
    assert!(
        !with_runner.contains(&OracleStrength::Strong),
        "a pin of c lends b's variant no strong oracle: {with_runner:?}"
    );
    Ok(())
}

#[test]
fn a_test_asserting_the_owner_error_variant_keeps_its_credit() -> Result<(), String> {
    let (own, agree) = published_for(&format!(
        "{OTHER} #[test] fn b_rejects_empty() {{ assert_eq!(b(&[]), Err(E::Empty)); }}"
    ))?;
    assert!(agree, "full and compact agree");
    assert!(
        own.contains(&OracleStrength::Strong),
        "the owner's own exact pin stays strong: {own:?}"
    );
    Ok(())
}

#[test]
fn with_no_test_reaching_the_owner_the_lent_oracle_stays() -> Result<(), String> {
    let (alone, agree) = published_for(OTHER)?;
    assert!(agree, "full and compact agree");
    assert_eq!(
        alone,
        vec![OracleStrength::Strong],
        "no runner keeps credit"
    );
    Ok(())
}
