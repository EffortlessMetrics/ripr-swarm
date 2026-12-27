//! Repo repair grading must pair a predicate's boundary input with its oracle.

use super::*;

#[test]
fn only_an_exact_boundary_result_closes_the_predicate_gap() -> Result<(), String> {
    let source = "pub fn discount(qty: u32) -> u32 { if qty >= 10 { 5 } else { 0 } }";
    let root = authority_fixture_root("predicate-boundary-pairing")?;
    let owner_file = PathBuf::from("src/lib.rs");
    let test_file = PathBuf::from("tests/pricing.rs");
    fs::create_dir(root.join("tests")).map_err(|error| error.to_string())?;
    fs::write(root.join(&owner_file), source).map_err(|error| error.to_string())?;
    for (body, expected) in [
        ("discount(10);", SeamGripClass::WeaklyGripped),
        (
            "check(discount(1), 0, discount(10));",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "check(discount(10), 5, discount(1));",
            SeamGripClass::StronglyGripped,
        ),
        (
            "check(fixture::discount(10), 5, discount(1));",
            SeamGripClass::StronglyGripped,
        ),
        (
            "check(discount(10), discount(10), 0);",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "let d = discount(10);\ncheck(d, 5, 0);",
            SeamGripClass::StronglyGripped,
        ),
        (
            "let d = discount(10);\ncheck(d, 5, 0);\nlet d = discount(1);",
            SeamGripClass::StronglyGripped,
        ),
        (
            "let d = discount(10);\ncheck(\n d,\n 5,\n 0,\n);",
            SeamGripClass::StronglyGripped,
        ),
        (
            "let mut d = discount(10);\nd = discount(1);\ncheck(\n d,\n 0,\n 0,\n);",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "let d = discount(10);\ncheck(d.clone(), 5, 0);",
            SeamGripClass::StronglyGripped,
        ),
        (
            "let d = discount(10); let d = discount(1);\ncheck(d, 0, 0);",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "let mut d = discount(10);\nd = discount(1);\ncheck(d, 0, 0);",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "let mut d = discount(10);\nd = discount(1); check(d, 0, 0);",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "let mut d = discount(10);\ncheck(d, 5, 0); d = discount(1);",
            SeamGripClass::StronglyGripped,
        ),
        (
            "let d = discount(1); discount(10);\ncheck(d, 0, 0);",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "let d = discount(10) * 0;\ncheck(d, 0, 0);",
            SeamGripClass::WeaklyGripped,
        ),
        ("assert!(discount(10) >= 0);", SeamGripClass::WeaklyGripped),
        (
            "assert!(discount(10).checked_add(1).is_some());",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "discount(10);\nassert_eq!(discount(11), 5);",
            SeamGripClass::WeaklyGripped,
        ),
        ("assert_eq!(discount(9), 0);", SeamGripClass::WeaklyGripped),
        ("assert_eq!(discount(11), 5);", SeamGripClass::WeaklyGripped),
        (
            "assert_eq!(discount(10), 5);",
            SeamGripClass::StronglyGripped,
        ),
        (
            "let d = discount(10);\nassert_eq!(d, 5);",
            SeamGripClass::StronglyGripped,
        ),
    ] {
        let tests = format!(
            "use fixture::discount;\nfn check(got: u32, want: u32, _unused: u32) {{\n    assert_eq!(got, want);\n}}\n#[test]\nfn low() {{ assert_eq!(discount(1), 0); }}\n\
             #[test]\nfn boundary() {{\n{body}\n}}\n"
        );
        fs::write(root.join(&test_file), tests).map_err(|error| error.to_string())?;
        // The full index transfers the test-local helper's assertion to its caller.
        let index = build_index(&root, &[owner_file.clone(), test_file.clone()])?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&owner_file), &index);
        let seam = seams
            .iter()
            .find(|seam| {
                seam.kind() == SeamKind::PredicateBoundary && seam.expression() == "qty >= 10"
            })
            .ok_or("missing discount boundary")?;
        let context = CompactGripContext::new(&index);
        for evidence in [
            evidence_for_seam(seam, &index),
            compact_evidence_for_seam(seam, &context),
        ] {
            assert_eq!(
                classify_seam(seam, &evidence),
                expected,
                "{body}: {evidence:?}"
            );
        }
    }
    Ok(())
}

/// #21847: a numeric `Err(404)` / `Err(9)` boundary test must pair like an enum
/// or string error and close the predicate gap that `ripr continue` grades.
#[test]
fn numeric_error_payload_pairs_on_the_boundary_guard() -> Result<(), String> {
    let owner = "pub fn next(x: u64) -> Result<u64, u16> {
    if x == 7 {
        return Err(404);
    }
    Ok(x * 2)
}";
    let root = authority_fixture_root("numeric-error-boundary-pairing")?;
    let owner_file = PathBuf::from("src/lib.rs");
    fs::write(root.join(&owner_file), owner).map_err(|error| error.to_string())?;
    for (boundary_body, expected) in [
        (
            "assert_eq!(next(7), Err(404));",
            SeamGripClass::StronglyGripped,
        ),
        (
            "assert_eq!(next(8), Err(404));",
            SeamGripClass::WeaklyGripped,
        ),
        (
            "assert_eq!(next(7), Err(405));",
            SeamGripClass::WeaklyGripped,
        ),
        ("assert!(next(7).is_err());", SeamGripClass::WeaklyGripped),
        ("assert_eq!(next(3), Ok(6));", SeamGripClass::WeaklyGripped),
    ] {
        let tests = format!(
            "use fixture::next;
#[test]
fn smoke() {{ assert_eq!(next(3), Ok(6)); }}
#[test]
fn boundary() {{
{boundary_body}
}}
"
        );
        fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        fs::write(root.join("tests/next.rs"), tests).map_err(|error| error.to_string())?;
        let test_file = PathBuf::from("tests/next.rs");
        let index = build_index(&root, &[owner_file.clone(), test_file])?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&owner_file), &index);
        let seam = seams
            .iter()
            .find(|seam| {
                seam.kind() == SeamKind::PredicateBoundary && seam.expression() == "x == 7"
            })
            .ok_or("missing boundary seam")?;
        let context = CompactGripContext::new(&index);
        for evidence in [
            evidence_for_seam(seam, &index),
            compact_evidence_for_seam(seam, &context),
        ] {
            assert_eq!(
                classify_seam(seam, &evidence),
                expected,
                "{boundary_body}: discriminate={} {}",
                evidence.discriminate.state.as_str(),
                evidence.discriminate.summary
            );
        }
    }
    Ok(())
}
