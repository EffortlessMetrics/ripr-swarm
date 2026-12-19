#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::*;
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::facts::build_index;
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation};
use std::path::{Path, PathBuf};

fn fixture_probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:fixture".to_string()),
        location: SourceLocation::new("src/lib.rs", 3, 1),
        owner: None,
        family,
        delta: DeltaKind::Effect,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

#[test]
fn non_reflexive_push_fixture_establishes_side_effect_only() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/self_comparison_float_nan_stays_weak/input");
    let index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "add")
        .ok_or("add owner")?;
    let side_effect = fixture_probe(ProbeFamily::SideEffect, "v.push(x / x)");
    let call_deletion = fixture_probe(ProbeFamily::CallDeletion, "v.push(x / x)");
    assert!(SelfCopyComparisonAuthority::establish(&side_effect, owner, &index).is_some());
    assert!(SelfCopyComparisonAuthority::establish(&call_deletion, owner, &index).is_none());
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "records_into_the_bag")
        .ok_or("test")?;
    let assertion = test
        .assertions
        .iter()
        .find(|row| row.text.contains("b.0.clone"))
        .ok_or("assertion")?;
    let authority =
        SelfCopyComparisonAuthority::establish(&side_effect, owner, &index).ok_or("authority")?;
    let syntax = OwnerPinSyntax::default();
    assert!(authority.admits(test, assertion, owner, &index, &syntax, &|_, _, _| false));
    Ok(())
}
