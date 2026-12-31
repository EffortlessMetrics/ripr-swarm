//! The analyzer-to-public-human-report contract for the helper-reach label.
#![cfg(feature = "lang-rust")]

use std::path::Path;

use ripr::domain::{ExposureClass, RelationReason, StageState, StaticLimitKind};
use ripr::output::human::render;
use ripr::{CheckInput, Mode, check_workspace};

#[test]
fn infection_unknown_digest_labels_only_the_witnessed_helper_limit() -> Result<(), String> {
    let cases = [
        (
            "module_reach_super_import_in_file_wrong_module",
            "probe:src_lib.rs:predicate:41e056ec",
            StageState::Weak,
            Some(StaticLimitKind::RustTransitiveReachUnresolved),
            "  Analyzer limit: A test may reach this change through an internal helper-call chain",
        ),
        (
            "assertion_shaped_oracle_test_file",
            "probe:src_fragment_checks.rs:predicate:41d9e03a",
            StageState::Yes,
            None,
            "  Missing check",
        ),
        (
            "rust_into_from_doctest_own_types",
            "probe:src_lib.rs:return_value:a379808a",
            StageState::Weak,
            None,
            "  Missing check",
        ),
    ];
    for (fixture, id, reach, limit, expected_line) in cases {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(fixture);
        let mut output = check_workspace(CheckInput {
            root: path.join("input"),
            diff_file: Some(path.join("diff.patch")),
            mode: Mode::Fast,
            include_unchanged_tests: true,
            ..Default::default()
        })?;
        let finding = output
            .findings
            .iter()
            .find(|f| f.id == id)
            .ok_or_else(|| format!("{fixture} produced no {id}"))?;
        assert_eq!(finding.class, ExposureClass::InfectionUnknown, "{fixture}");
        assert_eq!(finding.ripr.reach.state, reach, "{fixture}");
        assert_eq!(finding.static_limit_kind, limit, "{fixture}");
        if reach == StageState::Yes {
            assert!(
                finding
                    .related_tests
                    .iter()
                    .any(|test| { test.relation_reason == Some(RelationReason::DirectOwnerCall) }),
                "{fixture}"
            );
        }
        assert!(finding.is_candidate_actionable(), "{fixture}: {id}");
        // Pin the report to this real finding so fixture ordering cannot select
        // a different digest. Keep the analysis evidence itself unchanged.
        output.findings.retain(|finding| finding.id == id);
        let report = render(&output);
        assert!(
            report.lines().any(|line| line.starts_with(expected_line)),
            "{fixture}: {report}"
        );
    }
    Ok(())
}
