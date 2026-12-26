#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::*;
use crate::analysis::language::python::{classify::classify_change, owners_tests::extract_owners};
use std::path::Path;

#[test]
fn different_evidence_blocks_an_equal_verdict() -> Result<(), String> {
    let path = Path::new("demo.py");
    let owners = extract_owners(path, "def choose(a):\n    return a\n");
    let owner = super::super::owner_for_changed_line(path, 2, &owners).ok_or("missing owner")?;
    let row = classify_change(path, 2, "    return a", &owners, &[]).ok_or("missing row")?;
    let same = evidence(&row, owner);
    let mut other = row.clone();
    other.evidence.push("extra test observation".into());
    assert_ne!(same, evidence(&other, owner));
    let mut other = row.clone();
    other.ripr.infect.summary = "specific activation witness".into();
    assert_ne!(same, evidence(&other, owner));
    let mut other = row.clone();
    other.ripr.propagate.state = crate::domain::StageState::Weak;
    assert_ne!(same, evidence(&other, owner));
    let mut other = row.clone();
    other.analysis_scope = crate::domain::AnalysisScope::Repo;
    assert_ne!(same, evidence(&other, owner));
    let mut other = row;
    other.probe.owner = None;
    assert_ne!(same, evidence(&other, owner));
    Ok(())
}
