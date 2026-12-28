#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::*;
use crate::analysis::seam_classification::classify_seam;
use crate::analysis::seams::SeamGripClass;
use std::path::PathBuf;

const CONFIG_LIB: &str = r#"#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub retries: u32,
    pub name: String,
}

pub fn build(n: u32) -> Config {
    Config {
        retries: 1 + n,
        name: "x".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_config() {
        let c = build(3);
        let e = Config { retries: 4, name: "x".into() };
        assert_eq!(c, e);
    }
}
"#;

fn retries_seam(index: &FixtureIndex) -> Result<RepoSeam, String> {
    let file = PathBuf::from("src/lib.rs");
    let owner = index
        .functions()
        .iter()
        .find(|owner| owner.file == file && owner.name == "build")
        .ok_or("missing build owner")?;
    let owner_id = owner.id.0.replace('\\', "/");
    let mut seams = inventory_seams_from_index(std::slice::from_ref(&file), index)
        .into_iter()
        .filter(|seam| {
            seam.kind() == SeamKind::FieldConstruction
                && seam.owner() == owner_id
                && seam.expression().contains("retries:")
        })
        .collect::<Vec<_>>();
    if seams.len() != 1 {
        return Err(format!("expected one retries field seam, got {seams:?}"));
    }
    Ok(seams.pop().ok_or("missing seam")?)
}

fn grip_for_test_body(body: &str) -> Result<SeamGripClass, String> {
    let lib = CONFIG_LIB.replace(
        r#"    #[test]
    fn builds_config() {
        let c = build(3);
        let e = Config { retries: 4, name: "x".into() };
        assert_eq!(c, e);
    }"#,
        &format!("    #[test]\n    fn builds_config() {{\n        {body}\n    }}"),
    );
    let file = PathBuf::from("src/lib.rs");
    let index = index_from_files(&[(file, &lib)])?;
    let seam = retries_seam(&index)?;
    let full = evidence_for_seam(&seam, &index);
    Ok(classify_seam(&seam, &full))
}

#[test]
fn direct_field_literal_wrong_value_is_not_strongly_gripped() -> Result<(), String> {
    for body in [
        "assert_eq!(build(3).retries, 99);",
        "assert_eq!(99, build(3).retries);",
        "let c = build(3);\nassert_eq!(c.retries, 99);",
    ] {
        assert_ne!(
            grip_for_test_body(body)?,
            SeamGripClass::StronglyGripped,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn direct_field_literal_matching_values_keep_strong_grip() -> Result<(), String> {
    assert_eq!(
        grip_for_test_body("assert_eq!(build(3).retries, 4);")?,
        SeamGripClass::StronglyGripped
    );
    assert_ne!(
        grip_for_test_body("assert_eq!(build(3).retries, 3);")?,
        SeamGripClass::StronglyGripped
    );
    assert_eq!(
        grip_for_test_body("assert_eq!(build(n).retries, 4);")?,
        SeamGripClass::StronglyGripped
    );
    Ok(())
}
