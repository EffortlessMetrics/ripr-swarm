//! A diagnostic is bound to an invocation generation, never a cached fact.
use super::*;
use crate::analysis::facts::index::{FileData, IndexedFileFacts};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const FILE: &str = "tests/boundary.rs";
const NAME: &str = "proptest::proptest";
const SOURCE: &str = "pub fn placeholder() {}\n";

static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

/// A scratch workspace root outside the package. The index resolves every
/// path against its root, so a relative root would land the analysis's own
/// workspace files in the package directory the test runs from.
fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!(
        "ripr-proptest-unused-provider-unit-root-{}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn seeded_index() -> RustIndex {
    let mut index = RustIndex::default();
    index.files.insert(
        PathBuf::from(FILE),
        IndexedFileFacts {
            data: FileData {
                path: PathBuf::from(FILE),
                source: Arc::from(SOURCE),
                ..FileData::default()
            },
            ..IndexedFileFacts::default()
        },
    );
    index.proptest_metadata_failures.insert(
        (PathBuf::from(FILE), 3, NAME.to_string()),
        ProptestMetadataFailure {
            failure: MetadataProbeFailure::UnsuccessfulExit(Some(101)),
            source: Arc::from(SOURCE),
        },
    );
    index
}

#[test]
fn metadata_failure_requires_exact_invocation_and_current_source() -> Result<(), String> {
    let mut index = seeded_index();
    assert_eq!(
        index.proptest_metadata_failure(Path::new(FILE), 3, NAME),
        Some(MetadataProbeFailure::UnsuccessfulExit(Some(101)))
    );
    for (file, line, name) in [
        ("tests/other.rs", 3, NAME),
        (FILE, 4, NAME),
        (FILE, 3, "quickcheck::quickcheck"),
    ] {
        assert_eq!(
            index.proptest_metadata_failure(Path::new(file), line, name),
            None
        );
    }
    index
        .files
        .get_mut(Path::new(FILE))
        .ok_or("missing fixture file")?
        .data
        .source = Arc::from("pub fn changed() {}\n");
    assert_eq!(
        index.proptest_metadata_failure(Path::new(FILE), 3, NAME),
        None
    );
    Ok(())
}

#[test]
fn metadata_failure_is_not_serialized_as_index_or_parser_authority() -> Result<(), String> {
    let mut index = seeded_index();
    let with_failure = serde_json::to_value(&index).map_err(|error| error.to_string())?;
    index.proptest_metadata_failures.clear();
    let without_failure = serde_json::to_value(&index).map_err(|error| error.to_string())?;
    assert_eq!(with_failure, without_failure);
    assert!(
        index.tests().is_empty(),
        "diagnosis must not manufacture a test"
    );
    Ok(())
}

#[test]
fn removal_and_registration_rebuild_retire_previous_failure() -> Result<(), String> {
    let mut index = seeded_index();
    assert!(index.remove_file(Path::new(FILE)));
    assert!(index.proptest_metadata_failures.is_empty());
    assert_eq!(
        index.proptest_metadata_failure(Path::new(FILE), 3, NAME),
        None
    );

    // With no supported source in this generation, registration performs no
    // provider probe and must still clear the old context unconditionally.
    let mut index = seeded_index();
    register_proptest_tests(&mut index, Path::new("unused-root"))?;
    assert!(index.proptest_metadata_failures.is_empty());
    assert!(index.tests().is_empty());
    Ok(())
}

#[test]
fn repository_provider_failure_uses_the_same_source_bound_diagnosis() -> Result<(), String> {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
    use crate::analysis::test_grip_evidence::{self, CompactGripContext};
    use crate::domain::StageState;
    const PROD: &str = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\n";
    const PROPERTY: &str = "proptest::proptest! { #[test] fn exact_boundary(amount in proptest::strategy::Just(100i32)) { proptest::prop_assert_eq!(lib_proptest::discounted_total(amount, 100), 90); } }\n";
    for ordinary in [false, true] {
        let production = if ordinary {
            format!(
                "{PROD}#[test] fn independent_ordinary() {{ assert_eq!(discounted_total(100, 100), 90); }}\n"
            )
        } else {
            PROD.to_string()
        };
        let files = vec![
            (PathBuf::from("src/lib.rs"), production.as_bytes().to_vec()),
            (PathBuf::from(FILE), PROPERTY.as_bytes().to_vec()),
        ];
        let root = tempfile::tempdir().map_err(|error| error.to_string())?;
        let mut index = crate::analysis::facts::build::build_fixture_index(root.path(), &files)?;
        let witness = index
            .files()
            .get(Path::new(FILE))
            .ok_or("property file")?
            .data()
            .unresolved_property_macros
            .first()
            .ok_or("property witness")?
            .clone();
        index.proptest_metadata_failures.insert(
            (PathBuf::from(FILE), witness.line, witness.name.clone()),
            ProptestMetadataFailure {
                failure: MetadataProbeFailure::UnsuccessfulExit(Some(101)),
                source: Arc::from(PROPERTY),
            },
        );
        let seam = RepoSeam::new(
            "src/lib.rs",
            "src/lib.rs::discounted_total",
            SeamKind::PredicateBoundary,
            70,
            1,
            "amount >= threshold",
            RequiredDiscriminator::BoundaryValue {
                description: "amount == threshold".into(),
            },
            ExpectedSink::ReturnValue,
        );
        let context = CompactGripContext::new(&index);
        for evidence in [
            test_grip_evidence::evidence_for_seam(&seam, &index),
            test_grip_evidence::compact_evidence_for_seam(&seam, &context),
        ] {
            if ordinary {
                assert_eq!(
                    evidence.reach.state,
                    StageState::Yes,
                    "independent ordinary test remains authoritative"
                );
                assert!(
                    !evidence
                        .reach
                        .summary
                        .contains("offline provider verification")
                );
                continue;
            }
            assert_eq!(evidence.reach.state, StageState::Opaque);
            assert!(
                evidence
                    .reach
                    .summary
                    .contains("rust_macro_reach_unresolved")
            );
            assert!(evidence.reach.summary.contains("status 101"));
            assert!(evidence.reach.summary.contains(
                "cargo metadata --offline --locked --format-version 1 --manifest-path Cargo.toml"
            ));
            assert!(
                evidence.related_tests.is_empty()
                    && evidence.observed_values.is_empty()
                    && evidence.missing_discriminators.is_empty()
            );
            assert!(evidence.new_test_target.is_none());
            for stage in [
                &evidence.activate,
                &evidence.propagate,
                &evidence.observe,
                &evidence.discriminate,
            ] {
                assert_eq!(stage.state, StageState::Unknown);
            }
            // The rendered record for this evidence is pinned in
            // output::evidence_record (analysis must not import output).
            assert!(
                evidence
                    .reach
                    .summary
                    .contains("same analysis root and environment")
            );
        }
        // The authority is the exact invocation's current source, not a stale failure.
        index
            .files
            .get_mut(Path::new(FILE))
            .ok_or("fixture")?
            .data
            .source = Arc::from("// changed generation\n");
        let context = CompactGripContext::new(&index);
        let evidence = test_grip_evidence::compact_evidence_for_seam(&seam, &context);
        assert!(
            !evidence
                .reach
                .summary
                .contains("offline provider verification")
        );
    }
    Ok(())
}

/// Seeds one source-bound failure on the property invocation in [`FILE`].
fn index_with_failed_property(files: &[(&str, &str)]) -> Result<RustIndex, String> {
    let loaded: Vec<_> = files
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
        .collect();
    let root = tempfile::tempdir().map_err(|error| error.to_string())?;
    let mut index = crate::analysis::facts::build::build_fixture_index(root.path(), &loaded)?;
    let property = files
        .iter()
        .find(|(path, _)| *path == FILE)
        .ok_or("property source")?
        .1;
    let witness = index
        .files()
        .get(Path::new(FILE))
        .ok_or("property file")?
        .data()
        .unresolved_property_macros
        .first()
        .ok_or("property witness")?
        .clone();
    index.proptest_metadata_failures.insert(
        (PathBuf::from(FILE), witness.line, witness.name.clone()),
        ProptestMetadataFailure {
            failure: MetadataProbeFailure::UnsuccessfulExit(Some(101)),
            source: Arc::from(property),
        },
    );
    Ok(index)
}

fn boundary_seam(file: &str, owner: &str) -> crate::analysis::seams::RepoSeam {
    use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
    RepoSeam::new(
        file,
        format!("{file}::{owner}"),
        SeamKind::PredicateBoundary,
        70,
        1,
        "amount >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount == threshold".into(),
        },
        ExpectedSink::ReturnValue,
    )
}

fn full_and_compact_reach(
    index: &RustIndex,
    seam: &crate::analysis::seams::RepoSeam,
) -> Vec<crate::analysis::test_grip_evidence::TestGripEvidence> {
    use crate::analysis::test_grip_evidence::{self, CompactGripContext};
    let context = CompactGripContext::new(index);
    vec![
        test_grip_evidence::evidence_for_seam(seam, index),
        test_grip_evidence::compact_evidence_for_seam(seam, &context),
    ]
}

#[test]
fn provider_failure_ignores_property_and_parameter_declaration_names() -> Result<(), String> {
    const PROD: &str = "pub fn discounted_total(amount: i32, threshold: i32) -> i32 { if amount >= threshold { amount - 10 } else { amount } }\npub fn final_price(amount: i32) -> i32 { amount }\n";
    // The owner's name only declares the property (or its input), while the
    // body calls an unrelated function; the last case is the positive control.
    for (property, withheld) in [
        (
            "proptest::proptest! { #[test] fn discounted_total(amount in proptest::strategy::Just(100i32)) { proptest::prop_assert_eq!(lib_proptest::final_price(amount), 100); } }\n",
            false,
        ),
        (
            "proptest::proptest! { #[test] fn prices(discounted_total in proptest::strategy::Just(100i32)) { proptest::prop_assert_eq!(lib_proptest::final_price(100), 100); } }\n",
            false,
        ),
        (
            "proptest::proptest! { #[test] fn discounted_total(amount in proptest::strategy::Just(100i32)) { proptest::prop_assert_eq!(lib_proptest::discounted_total(amount, 100), 90); } }\n",
            true,
        ),
    ] {
        let index = index_with_failed_property(&[("src/lib.rs", PROD), (FILE, property)])?;
        let seam = boundary_seam("src/lib.rs", "discounted_total");
        for evidence in full_and_compact_reach(&index, &seam) {
            assert_eq!(
                evidence
                    .reach
                    .summary
                    .contains("offline provider verification"),
                withheld,
                "{property}: {}",
                evidence.reach.summary
            );
            assert_eq!(
                evidence
                    .activate
                    .summary
                    .contains("after offline provider verification"),
                withheld
            );
        }
    }
    Ok(())
}

#[test]
fn provider_failure_keeps_unlinked_module_wiring_guidance() -> Result<(), String> {
    use crate::domain::StageState;
    const OWNER: &str = "pub fn shipping_fee(amount: i32, threshold: i32) -> i32 { if amount >= threshold { 0 } else { 5 } }\n";
    const PROPERTY: &str = "proptest::proptest! { #[test] fn free_shipping(amount in proptest::strategy::Just(100i32)) { proptest::prop_assert_eq!(lib_proptest::shipping_fee(amount, 100), 0); } }\n";
    for orphan in [true, false] {
        let mut index = index_with_failed_property(&[
            ("src/lib.rs", OWNER),
            ("src/orphan.rs", OWNER),
            (FILE, PROPERTY),
        ])?;
        // Set the established #7426 fact directly; its producer needs a manifest.
        index
            .files
            .get_mut(Path::new("src/orphan.rs"))
            .ok_or("orphan file")?
            .data
            .role_provenance
            .outside_module_tree = orphan;
        let seam = boundary_seam("src/orphan.rs", "shipping_fee");
        for evidence in full_and_compact_reach(&index, &seam) {
            assert_eq!(evidence.reach.state, StageState::Opaque);
            let summary = &evidence.reach.summary;
            assert_eq!(
                summary.contains("not part of any crate's module tree"),
                orphan,
                "{summary}"
            );
            assert_eq!(
                summary.contains("offline provider verification"),
                !orphan,
                "{summary}"
            );
        }
    }
    Ok(())
}
