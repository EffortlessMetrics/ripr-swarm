#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use crate::app::Mode;
use std::path::PathBuf;

fn sample_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/sample")
}

fn sample_diff_input() -> CheckInput {
    let root = sample_root();
    CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("example.diff")),
        mode: Mode::Draft,
        ..CheckInput::default()
    }
}

#[test]
fn collect_context_with_input_renders_selected_finding_packet() -> Result<(), String> {
    let rendered = collect_context_with_input(
        sample_diff_input(),
        "probe:crates_ripr_examples_sample_src_lib.rs:error_path:a776c683",
        2,
    )?;

    assert!(rendered.contains("\"tool\": \"ripr\""));
    assert!(rendered.contains("\"family\": \"error_path\""));
    assert!(rendered.contains("\"missing_discriminators\""));
    assert!(rendered.contains("InvoiceError::InvalidCurrency"));
    Ok(())
}

/// #3952: the witness's explain command replays the input identity that
/// produced the finding. Without it, `ripr explain` re-analyzes the
/// default branch instead of the `--diff` (or `--base`) the user chose.
#[test]
fn context_explain_command_carries_the_input_diff() -> Result<(), String> {
    let input = sample_diff_input();
    let diff = input
        .diff_file
        .as_ref()
        .map(|path| {
            // The drill-in binds a relative --diff to the producing
            // directory (#3948), rendered with the shared root rule.
            crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
                &path.display().to_string(),
            ))
        })
        .ok_or("sample input must carry a diff file")?;
    let selector = "probe:crates_ripr_examples_sample_src_lib.rs:error_path:a776c683";
    let rendered = collect_context_with_input(input, selector, 2)?;
    let packet: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse packet: {err}"))?;
    let command = packet
        .pointer("/witness/explain_command")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("fixture must render a witness: {rendered}"))?;
    if !command.starts_with("ripr explain --root ")
        || !command.contains(&format!("--diff {diff}"))
        || !command.ends_with(selector)
    {
        return Err(format!("explain command must replay --diff: {command}"));
    }
    Ok(())
}

fn fixture_diff_input(name: &str) -> CheckInput {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("fixtures")
        .join(name);
    CheckInput {
        root: fixture.join("input"),
        diff_file: Some(fixture.join("diff.patch")),
        mode: Mode::Draft,
        ..CheckInput::default()
    }
}

fn context_fixture(name: &str, selector: &str) -> Result<String, String> {
    let mut input = fixture_diff_input(name);
    let config = crate::config::load_for_root(&input.root)?;
    crate::config::apply_to_check_input(
        &mut input,
        &config,
        crate::config::CheckInputExplicit::default(),
    );
    collect_context_with_config(input, selector, 2, &config)
}

/// #8166 Slice B: the shared-location selector that `explain` refuses
/// must refuse identically here, as the usage-class selector miss
/// (prose-only, exit 2 at the CLI), naming both candidates.
#[test]
fn context_shared_location_refuses_as_ambiguous_naming_candidates() {
    let result = context_fixture("collection_argument_plain", "src/lib.rs:3");
    let message = result
        .err()
        .unwrap_or_else(|| "ambiguous location must refuse, not render".to_string());
    assert!(
        message.contains("matched 2 findings"),
        "ambiguous refusal must name the match count: {message}"
    );
    assert!(
        message.contains("probe:src_lib.rs:call_deletion:1f64eda5"),
        "ambiguous refusal must name the first candidate: {message}"
    );
    assert!(
        message.contains("probe:src_lib.rs:side_effect:3ceb2918"),
        "ambiguous refusal must name the second candidate: {message}"
    );
}

/// #8166 Slice B: ambiguity stays in the selector-miss family so the
/// CLI keeps it prose-only instead of writing a refusal envelope.
#[test]
fn context_ambiguous_selector_is_typed_as_selector_miss() -> Result<(), String> {
    let mut input = fixture_diff_input("collection_argument_plain");
    let config = crate::config::load_for_root(&input.root)?;
    crate::config::apply_to_check_input(
        &mut input,
        &config,
        crate::config::CheckInputExplicit::default(),
    );
    let error =
        collect_context_with_config_and_worktree(input, "src/lib.rs:3", 2, &config, false, false)
            .err()
            .ok_or_else(|| "ambiguous location must refuse, not render".to_string())?;
    if error.is_selector_miss() {
        Ok(())
    } else {
        Err(format!(
            "ambiguous selector must stay usage-class selector-miss: {error}"
        ))
    }
}

/// #8166 Slice B: a unique canonical gap identity resolves exactly the
/// finding that carries it.
#[test]
fn context_gap_identity_resolves_its_unique_finding() -> Result<(), String> {
    let rendered = context_fixture(
        "collection_argument_plain",
        "gap:rust:src/lib.rs:add:call_deletion:call_deletion:v.push_x*1",
    )?;
    let packet: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse packet: {err}"))?;
    if packet["probe"]["id"].as_str() == Some("probe:src_lib.rs:call_deletion:1f64eda5") {
        Ok(())
    } else {
        Err(format!("gap selector resolved another finding: {rendered}"))
    }
}

/// #8166 Slice B: zero matches still refuse with the no-match message,
/// including a 16-hex seam-shaped selector.
#[test]
fn context_unmatched_and_seam_shaped_selectors_refuse_as_no_match() {
    for selector in ["probe:not-a-real-id", "0123456789abcdef"] {
        let result = context_fixture("collection_argument_plain", selector);
        let message = result
            .err()
            .unwrap_or_else(|| format!("unmatched selector {selector} must refuse"));
        assert!(
            message.contains(&format!("no finding matched {selector:?}")),
            "zero-match refusal must keep the no-match message for {selector}: {message}"
        );
    }
}

#[test]
fn collect_context_public_wrapper_reports_invalid_root() {
    let result = collect_context(
        Path::new("missing-ripr-root-for-context"),
        "probe:missing",
        1,
    );

    // #3952: a missing root must fail as a missing root, not as an
    // unresolvable default base.
    assert!(
        result
            .err()
            .is_some_and(|err| err.contains("does not exist or is not a directory"))
    );
}
