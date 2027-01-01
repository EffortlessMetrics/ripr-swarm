//! Write the repair and limitation guidance carried by review cards.

use crate::agent::loop_commands::display_path;
use crate::analysis::ClassifiedSeam;
use crate::output::agent_seam_packets;
use crate::output::evidence_record::{
    CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE, EvidenceRecordStaticLimitation,
};
use crate::output::gap_decision_ledger::{GapRecord, GapRepairRoute};
use crate::output::markdown::code_span;
use std::path::Path;

use super::LLM_PROMPT_VERIFY_SENTENCE;

pub(super) fn repair_text(route: &GapRepairRoute) -> String {
    route
        .assertion_shape
        .clone()
        .or_else(|| route.changed_behavior.clone())
        .unwrap_or_else(|| format!("Follow repair route `{}`.", route.route_kind))
}

pub(super) fn repair_why(record: &GapRecord, route: &GapRepairRoute) -> String {
    if let Some(changed) = route.changed_behavior.as_deref() {
        return format!(
            "Changed behavior {} has a repairable {} gap.",
            code_span(changed),
            record.kind
        );
    }
    if let Some(assertion) = route.assertion_shape.as_deref() {
        return format!(
            "This PR-local {} gap needs a focused repair: {assertion}.",
            record.kind
        );
    }
    format!(
        "This PR-local {} gap has a bounded repair route.",
        record.kind
    )
}

pub(super) fn repair_intent(route_kind: &str) -> &'static str {
    match route_kind {
        "AddBoundaryAssertion" => "Add a boundary assertion.",
        "AddErrorAssertion" => "Add an error-path assertion.",
        "AddValueAssertion" => "Add an exact value assertion.",
        "AddSideEffectObserver" => "Add a side-effect observer.",
        "AddOutputGolden" => "Add or update output-contract golden evidence.",
        _ => "Add the focused proof named by the repair route.",
    }
}

pub(super) fn repair_prompt(route: &GapRepairRoute, verify_command: &str) -> String {
    let repair = repair_text(route);
    format!(
        "{repair} Do not change production behavior unless the existing tests prove it is necessary. Verify with {}.",
        code_span(verify_command)
    )
}

/// `recheck` is the command that verifies the test when it is not
/// `ripr agent verify` (#20561).
pub(super) fn llm_prompt(
    recommended_file: &str,
    near_test: Option<&str>,
    missing: Option<&str>,
    recheck: Option<&str>,
) -> String {
    let target = missing.unwrap_or("the missing discriminator named by the seam packet");
    let near = near_test
        .map(|test| format!(" near {test}"))
        .unwrap_or_default();
    let verify = recheck.map_or_else(
        || LLM_PROMPT_VERIFY_SENTENCE.to_string(),
        |command| format!("Verify with `{command}`."),
    );
    format!(
        "Write one focused Rust test for {target}. Place it in {recommended_file}{near}. Do not change production code. Preserve existing fixture style. {verify}"
    )
}

pub(super) fn limitation_prompt(
    navigation_target: Option<&agent_seam_packets::NavigationOnlyExternalTarget>,
) -> String {
    let target = navigation_target
        .map(|target| {
            format!(
                " Navigation-only external observer target: {}:{}.",
                target.file, target.line
            )
        })
        .unwrap_or_default();
    format!(
        "Inspect the cross-language target limitation before repair. Do not write a Rust test, do not infer an edit surface, and route through `{CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE}`.{target}"
    )
}

pub(super) fn limitation_prompt_for(limitation: Option<&EvidenceRecordStaticLimitation>) -> String {
    match limitation {
        Some(limitation) => format!(
            "Do not write a repair test or infer an edit surface from this finding. Inspect static limitation {}: {}. Route investigation through {}.",
            code_span(&limitation.category),
            limitation.reason,
            code_span(&limitation.repair_route)
        ),
        None => "Do not write a repair test or infer an edit surface from this finding. The producer-owned repair route is incomplete; inspect the evidence before taking action.".to_string(),
    }
}

/// Plain wording for a changed owner no existing test reaches (#4216 row 2):
/// a test gap in the change, not an analyzer limitation. It names no repair
/// target; the producer-owned route stays incomplete and fail-closed.
pub(super) fn no_test_reaches_owner_prompt(root: &Path, entry: &ClassifiedSeam) -> String {
    let seam = &entry.seam;
    let placement = match integration_test_files_for(root, seam.file()).as_slice() {
        [only] => format!(
            " A new test for it would usually go in {}, the crate's integration test file.",
            code_span(only)
        ),
        [] => String::new(),
        _ => " A new test for it would usually go in one of the crate's integration test files under `tests/`.".to_string(),
    };
    format!(
        "No existing test reaches {owner}: static evidence finds no test path to this changed owner (`no_static_path`), so static evidence shows no current test checking the changed behavior {expression}. This is a test gap in the change, not a RIPR analysis limitation. RIPR does not propose a target for a first test, so no repair route, verify command, or receipt is offered.{placement}",
        owner = code_span(seam.owner()),
        expression = code_span(seam.expression()),
    )
}

/// Top-level `tests/*.rs` files of the Cargo package owning `source_file`
/// (workspace-relative, sorted). Navigation text only, never a repair target.
fn integration_test_files_for(root: &Path, source_file: &Path) -> Vec<String> {
    let mut package_dir = source_file.parent();
    while let Some(dir) = package_dir {
        if root.join(dir).join("Cargo.toml").is_file() {
            break;
        }
        package_dir = dir.parent();
    }
    let Some(package_dir) = package_dir else {
        return Vec::new();
    };
    let tests_dir = package_dir.join("tests");
    let Ok(read_dir) = std::fs::read_dir(root.join(&tests_dir)) else {
        return Vec::new();
    };
    let mut files = read_dir
        .filter_map(Result::ok)
        .filter(|item| item.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|item| item.file_name().to_string_lossy().to_string())
        .filter(|name| name.ends_with(".rs"))
        .map(|name| display_path(&tests_dir.join(name)))
        .collect::<Vec<_>>();
    files.sort();
    files
}
