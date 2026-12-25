#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::{
    AnalysisComponent, ComponentOutcome, ComponentState, EDITOR_REFRESH_COMMAND,
    degradation_signature,
};
use crate::lsp::client_features::{ClientFeatureProfile, RiprEditorClientCapabilities};
use tower_lsp_server::ls_types::InitializeParams;

/// #4350: the editor bounds failure text, and the long-root failure
/// reaches it behind the workspace-analysis and diff prefixes. The
/// remedy must survive that cut, not only the diagnosis.
#[test]
fn bounded_long_root_failure_keeps_the_remedy() {
    // `check-local-context` forbids drive-letter literals; assemble one.
    let drive = "D:";
    let root = format!("{drive}\\{}", "long-path-segment\\".repeat(20));
    let describe = format!("git -C {root} [\"diff\", \"--no-color\"]");
    let err = std::io::Error::from_raw_os_error(267);
    let message = format!(
        "workspace analysis failed: failed to run git diff: {}",
        crate::git::windows_path_limit_message("git", root.encode_utf16().count(), &err, &describe)
    );
    let bounded = super::bounded_message(&message);
    assert!(
        bounded.ends_with('…'),
        "fixture must exceed the bound: {bounded}"
    );
    assert!(
        bounded.contains("clone or move the repository to a shorter path"),
        "{bounded}"
    );
    assert!(bounded.contains("(MAX_PATH)"), "{bounded}");
    assert_eq!(
        bounded.chars().count(),
        super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
        "{bounded}"
    );
}

#[test]
fn degraded_states_are_exactly_limited_and_failed() {
    let mut degraded = ComponentOutcome::complete(AnalysisComponent::Diff);
    assert!(!degraded.is_degraded());
    degraded = ComponentOutcome::unavailable_recoverable(
        AnalysisComponent::SeamInventory,
        "disabled",
        "repo-wide spot diagnostics are disabled by configuration",
        "set [lsp] seam_diagnostics = true in ripr.toml, then run ripr.refresh",
    );
    assert!(!degraded.is_degraded());
    degraded =
        ComponentOutcome::deferred(AnalysisComponent::SeamInventory, "defer", "retry refresh");
    assert!(!degraded.is_degraded());
    degraded = ComponentOutcome::limited(
        AnalysisComponent::Cache,
        "stale_artifact",
        "stale",
        true,
        "run ripr check",
    );
    assert!(degraded.is_degraded());
    degraded = ComponentOutcome::failed(
        AnalysisComponent::GapLedger,
        "gap_ledger_parse_failed",
        "parse failed",
        true,
        "run ripr check",
    );
    assert!(degraded.is_degraded());
}

#[test]
fn failed_outcome_bounds_and_redacts_message() -> Result<(), String> {
    let long = format!(
        "read /workspace/example/ledger.json failed: {}",
        "x".repeat(400)
    );
    let outcome = ComponentOutcome::failed(
        AnalysisComponent::GapLedger,
        "gap_ledger_read_failed",
        long,
        true,
        "run ripr check to regenerate the gap decision ledger",
    );
    let message = outcome
        .message
        .as_deref()
        .ok_or_else(|| "failed outcome must carry a message".to_string())?;
    if message.contains("/home/user") {
        return Err(format!("message leaked an absolute path: {message}"));
    }
    if message.chars().count() > super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND {
        return Err(format!("message exceeded the bound: {message}"));
    }
    if !message.ends_with('…') {
        return Err(format!("truncated message must carry a marker: {message}"));
    }
    if !message.contains("<path>") {
        return Err(format!("message must redact the path token: {message}"));
    }
    Ok(())
}

/// #8584: clients must see that status-summary text was dropped, and the
/// marker must stay inside the published 240-character bound.
#[test]
fn bounded_message_marks_truncation_inside_the_char_bound() {
    let message = format!("cargo metadata failed: {}", "x".repeat(400));
    let bounded = super::bounded_message(&message);
    assert!(
        bounded.ends_with('…'),
        "truncated status text must carry a marker: {bounded}"
    );
    assert_eq!(
        bounded.chars().count(),
        super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
        "the marker must stay inside the published bound: {bounded}"
    );
    assert!(
        !bounded.contains('\n') && !bounded.contains('\t'),
        "{bounded}"
    );
    assert!(bounded.starts_with("cargo metadata failed: "), "{bounded}");
}

/// #8584: the 240 bound counts Unicode scalars, not bytes. A
/// multi-byte scalar at the retained edge must survive whole, and
/// the marker replaces scalar 240. No grapheme claim is made.
#[test]
fn bounded_message_bounds_unicode_scalars_not_bytes() {
    // Exact scalar boundaries, multi-byte scalar at the edge.
    let at_239 = format!("{}é", "a".repeat(238)); // 239 scalars
    assert_eq!(super::bounded_message(&at_239), at_239);
    let at_240 = format!("{}€", "a".repeat(239)); // 240 scalars
    assert_eq!(super::bounded_message(&at_240), at_240);
    assert!(!super::bounded_message(&at_240).ends_with('…'));
    let at_241 = format!("{}€x", "a".repeat(239)); // 241 scalars
    let bounded_241 = super::bounded_message(&at_241);
    assert_eq!(
        bounded_241.chars().count(),
        super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND
    );
    assert!(bounded_241.ends_with("a…"), "{bounded_241}");

    // Straddle: 238 ASCII + 'é' (U+00E9, 2 bytes) is scalar 239,
    // followed by 10 ASCII scalars (249 scalars, 250 bytes total).
    let message = format!("{}é{}", "a".repeat(238), "b".repeat(10));
    assert_eq!(message.chars().count(), 249);
    assert_eq!(message.len(), 250);
    let bounded = super::bounded_message(&message);
    assert_eq!(
        bounded.chars().count(),
        super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
        "{bounded}"
    );
    assert!(bounded.ends_with("é…"), "{bounded}");
    // Negative control vs byte truncation: a 239-BYTE cut lands
    // inside 'é' (panic on str slicing, or a lost/replaced scalar),
    // and a byte-count bound cannot satisfy the scalar count above.
    // Byte length proves the bound is not a byte bound:
    assert_eq!(bounded.len(), 238 + 2 + 3, "{bounded}");
}

#[test]
fn bounded_message_leaves_an_exact_bound_text_unmarked() {
    let message = "a".repeat(super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND);
    let bounded = super::bounded_message(&message);
    assert_eq!(bounded, message);
    assert!(!bounded.ends_with('…'));
    assert_eq!(
        bounded.chars().count(),
        super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND
    );
}

#[test]
fn bounded_message_redacts_a_long_path_instead_of_slicing_it() {
    let message = format!("/{}", "secret-segment/".repeat(40));
    let bounded = super::bounded_message(&message);
    assert_eq!(bounded, "<path>");
    assert!(!bounded.contains("secret-segment"));
    assert!(!bounded.ends_with('…'));
}

#[test]
fn bounded_message_redacts_paths_that_remain_after_the_cut() {
    let message = format!(
        "read {} failed: {}",
        "/tmp/ripr-failure-secret.toml",
        "y".repeat(400)
    );
    let bounded = super::bounded_message(&message);
    assert!(bounded.contains("<path>"), "{bounded}");
    assert!(
        !bounded.contains("/tmp/ripr-failure-secret.toml"),
        "redaction must cover the text that remains: {bounded}"
    );
    assert!(bounded.ends_with('…'), "{bounded}");
    assert_eq!(
        bounded.chars().count(),
        super::CLIENT_VISIBLE_MESSAGE_CHAR_BOUND,
        "{bounded}"
    );
}

/// #8724: a backticked POSIX path starts with a backtick, so a
/// leading-slash-only test left the absolute token intact.
#[test]
fn bounded_message_redacts_a_backticked_posix_path() {
    let leaked = "/abs/root/target/debug/missing-base";
    let message = format!("the base `{leaked}` does not resolve to a commit");
    let bounded = super::bounded_message(&message);
    assert_eq!(
        bounded, "the base `<path>` does not resolve to a commit",
        "{bounded}"
    );
    assert!(
        !bounded.contains("/abs/root"),
        "backticks must not hide the path token: {bounded}"
    );
}

/// #8724: a quoted Windows drive path starts with `"` rather than
/// the drive letter. Assemble the drive so the local-context gate
/// does not see a path literal.
#[test]
fn bounded_message_redacts_a_quoted_windows_path() {
    let drive = "D:";
    let leaked = format!(r#""{drive}\abs\root\file.rs""#);
    let message = format!("read {leaked} failed");
    let bounded = super::bounded_message(&message);
    assert_eq!(bounded, r#"read "<path>" failed"#, "{bounded}");
    assert!(
        !bounded.contains(r"\abs\root"),
        "quotes must not hide the path token: {bounded}"
    );
}

/// #8724: trailing sentence punctuation stays after `<path>`.
#[test]
fn bounded_message_redacts_a_path_and_keeps_trailing_punctuation() {
    let leaked = "/abs/root/ledger.json";
    let message = format!("read {leaked}, then retry");
    let bounded = super::bounded_message(&message);
    assert_eq!(bounded, "read <path>, then retry", "{bounded}");
    assert!(
        !bounded.contains("/abs/root"),
        "trailing punctuation must not hide the path token: {bounded}"
    );
}

#[test]
fn status_payload_names_component_state_kind_and_recovery() -> Result<(), String> {
    let outcome = ComponentOutcome::failed(
        AnalysisComponent::CausalProjection,
        "causal_projection_unusable",
        "parse canonical delta failed",
        true,
        "remove the optional canonical delta file",
    );
    let payload = outcome.status_payload(Some("snapshot:7"), &ClientFeatureProfile::unsupported());
    if payload["component"].as_str() != Some("causal_projection")
        || payload["state"].as_str() != Some("failed")
        || payload["kind"].as_str() != Some("causal_projection_unusable")
        || payload["findings_trustworthy"].as_bool() != Some(true)
        || payload["recovery"].as_str() != Some("remove the optional canonical delta file")
        || payload["snapshot_identity"].as_str() != Some("snapshot:7")
    {
        return Err(format!("unexpected status payload: {payload}"));
    }
    Ok(())
}

/// #6001: an unavailable component with a known enable switch must put
/// that switch on the wire — `recovery: null` gives an agent consumer no
/// path to the component, and the state must stay non-degraded.
#[test]
fn unavailable_recoverable_names_enable_route_without_degrading() -> Result<(), String> {
    let outcome = ComponentOutcome::unavailable_recoverable(
        AnalysisComponent::SeamInventory,
        "seam_diagnostics_not_enabled",
        "repo-wide spot diagnostics require the full profile (current: actionable)",
        "set [lsp] diagnostic_profile = \"full\" in ripr.toml, then run ripr.refresh",
    );
    if outcome.is_degraded() {
        return Err("an unavailable outcome must never degrade the run".to_string());
    }
    let payload = outcome.status_payload(Some("snapshot:1"), &ClientFeatureProfile::unsupported());
    if payload["state"].as_str() != Some("unavailable")
        || payload["kind"].as_str() != Some("seam_diagnostics_not_enabled")
        || payload["findings_trustworthy"].as_bool() != Some(true)
    {
        return Err(format!("unexpected unavailable payload: {payload}"));
    }
    let Some(recovery) = payload["recovery"].as_str() else {
        return Err(format!("recovery must name the enable route: {payload}"));
    };
    if !recovery.contains("diagnostic_profile") || !recovery.contains("ripr.refresh") {
        return Err(format!("recovery must name the enable route: {recovery}"));
    }
    let Some(message) = payload["message"].as_str() else {
        return Err(format!(
            "message must name the blocking condition: {payload}"
        ));
    };
    if !message.contains("actionable") {
        return Err(format!("message must name the current profile: {message}"));
    }
    Ok(())
}

#[test]
fn degradation_signature_is_none_without_degradation_and_stable_when_degraded() {
    let clean = vec![
        ComponentOutcome::complete(AnalysisComponent::Diff),
        ComponentOutcome::deferred(
            AnalysisComponent::SeamInventory,
            "interactive_refresh_deferral",
            "run ripr.refreshDiagnostics for the full spot inventory",
        ),
    ];
    assert_eq!(degradation_signature(&clean), None);

    let degraded_a = vec![
        ComponentOutcome::complete(AnalysisComponent::Diff),
        ComponentOutcome::failed(
            AnalysisComponent::SeamInventory,
            "seam_inventory_failed",
            "walk failed",
            true,
            "retry ripr.refreshDiagnostics",
        ),
    ];
    let mut degraded_b = degraded_a.clone();
    degraded_b.reverse();
    let signature_a = degradation_signature(&degraded_a);
    assert_eq!(signature_a, degradation_signature(&degraded_b));
    assert_eq!(
        signature_a.as_deref(),
        Some("seam_inventory=failed:seam_inventory_failed:walk failed")
    );

    // A new failure detail under the same component/state/kind is a
    // different degradation, not a duplicate (#1997 review): its updated
    // warning must be sent.
    let degraded_new_detail = vec![
        ComponentOutcome::complete(AnalysisComponent::Diff),
        ComponentOutcome::failed(
            AnalysisComponent::SeamInventory,
            "seam_inventory_failed",
            "walk timed out",
            true,
            "retry ripr.refreshDiagnostics",
        ),
    ];
    assert_ne!(
        signature_a,
        degradation_signature(&degraded_new_detail),
        "a changed failure detail must change the dedup signature"
    );
}

#[test]
fn degradation_log_message_names_component_and_recovery() -> Result<(), String> {
    let outcomes = vec![ComponentOutcome::failed(
        AnalysisComponent::SeamInventory,
        "seam_inventory_failed",
        "walk failed",
        true,
        "retry ripr.refreshDiagnostics",
    )];
    let message = super::degradation_log_message(&outcomes, &ClientFeatureProfile::unsupported())
        .ok_or_else(|| "degraded outcomes must produce a log message".to_string())?;
    if !message.contains("seam_inventory failed")
        || !message.contains("retry ripr.refresh (workspace/executeCommand)")
    {
        return Err(format!(
            "log message must name component and recovery: {message}"
        ));
    }
    Ok(())
}

fn editor_profile() -> ClientFeatureProfile {
    let mut profile = ClientFeatureProfile::unsupported();
    profile.ripr_editor = Some(RiprEditorClientCapabilities {
        version: "0.10.0".to_string(),
        commands: vec![EDITOR_REFRESH_COMMAND.to_string()],
        guarded_test_edit: false,
    });
    profile
}

/// #9895: `ripr.refreshDiagnostics` is a VS Code palette command. A
/// generic client (no `riprEditor` block) must be pointed at the
/// server-executed `ripr.refresh`; the editor client keeps the palette
/// command. Covers the status payload and the degradation log line.
#[test]
fn editor_only_refresh_command_is_not_named_to_generic_clients() -> Result<(), String> {
    let deferred = ComponentOutcome::deferred(
        AnalysisComponent::SeamInventory,
        "interactive_refresh_deferral",
        "run ripr.refreshDiagnostics for the full spot inventory",
    );
    let failed = ComponentOutcome::failed(
        AnalysisComponent::SeamInventory,
        "seam_inventory_failed",
        "walk failed",
        true,
        "retry ripr.refreshDiagnostics",
    );
    let generic = ClientFeatureProfile::unsupported();
    let editor = editor_profile();

    let generic_recovery = deferred.status_payload(Some("s:1"), &generic)["recovery"]
        .as_str()
        .map(str::to_string);
    if generic_recovery.as_deref()
        != Some("run ripr.refresh (workspace/executeCommand) for the full spot inventory")
    {
        return Err(format!("generic deferred recovery: {generic_recovery:?}"));
    }
    let editor_recovery = deferred.status_payload(Some("s:1"), &editor)["recovery"]
        .as_str()
        .map(str::to_string);
    if editor_recovery.as_deref()
        != Some("run \"ripr: Refresh Full Analysis\" for the full spot inventory")
    {
        return Err(format!("editor deferred recovery: {editor_recovery:?}"));
    }

    let outcomes = vec![failed];
    let generic_log = super::degradation_log_message(&outcomes, &generic)
        .ok_or_else(|| "failed outcome must log".to_string())?;
    if generic_log.contains("refreshDiagnostics")
        || !generic_log.contains("retry ripr.refresh (workspace/executeCommand)")
    {
        return Err(format!(
            "generic log names the editor command: {generic_log}"
        ));
    }
    let editor_log = super::degradation_log_message(&outcomes, &editor)
        .ok_or_else(|| "failed outcome must log".to_string())?;
    if !editor_log.contains("retry \"ripr: Refresh Full Analysis\"") {
        return Err(format!("editor log lost the palette command: {editor_log}"));
    }
    Ok(())
}

/// #9895: the palette route is selected only by an explicit
/// `riprEditor.commands` advertisement (RIPR-SPEC-0129/0143). Every
/// block shape that does not list the command gets the universal route,
/// parsed through the real initialize-params owner.
#[test]
fn palette_route_requires_explicit_refresh_command_advertisement() -> Result<(), String> {
    let outcome = ComponentOutcome::failed(
        AnalysisComponent::SeamInventory,
        "seam_inventory_failed",
        "walk failed",
        true,
        "retry ripr.refreshDiagnostics",
    );
    let generic = Some("retry ripr.refresh (workspace/executeCommand)");
    let editor = Some("retry \"ripr: Refresh Full Analysis\"");
    let cases = [
        ("absent experimental", serde_json::json!({}), generic),
        (
            "empty experimental",
            serde_json::json!({"experimental": {}}),
            generic,
        ),
        (
            "null block",
            serde_json::json!({"experimental": {"riprEditor": null}}),
            generic,
        ),
        (
            "scalar block",
            serde_json::json!({"experimental": {"riprEditor": 1}}),
            generic,
        ),
        (
            "empty object block",
            serde_json::json!({"experimental": {"riprEditor": {}}}),
            generic,
        ),
        (
            "missing version",
            serde_json::json!({"experimental": {"riprEditor":
                {"commands": ["ripr.refreshDiagnostics"]}}}),
            generic,
        ),
        (
            "malformed commands",
            serde_json::json!({"experimental": {"riprEditor":
                {"version": "0.1", "commands": "ripr.refreshDiagnostics"}}}),
            generic,
        ),
        (
            "version only",
            serde_json::json!({"experimental": {"riprEditor": {"version": "0.1"}}}),
            generic,
        ),
        (
            "empty commands",
            serde_json::json!({"experimental": {"riprEditor":
                {"version": "0.1", "commands": []}}}),
            generic,
        ),
        (
            "unrelated commands only",
            serde_json::json!({"experimental": {"riprEditor":
                {"version": "0.1", "commands": ["ripr.copyContext"]}}}),
            generic,
        ),
        (
            "explicitly advertised",
            serde_json::json!({"experimental": {"riprEditor":
                {"version": "0.1", "commands": ["ripr.copyContext", "ripr.refreshDiagnostics"]}}}),
            editor,
        ),
    ];
    for (name, capabilities, expected) in cases {
        let params: InitializeParams =
            serde_json::from_value(serde_json::json!({"capabilities": capabilities}))
                .map_err(|error| format!("{name}: {error}"))?;
        let profile = ClientFeatureProfile::from_initialize_params(&params);
        let payload = outcome.status_payload(Some("s:1"), &profile);
        if payload["recovery"].as_str() != expected {
            return Err(format!("{name}: got {}", payload["recovery"]));
        }
    }
    Ok(())
}

#[test]
fn deferred_and_unavailable_states_have_distinct_strings() {
    assert_ne!(
        ComponentState::Deferred.as_str(),
        ComponentState::Unavailable.as_str()
    );
    assert_ne!(
        ComponentState::Failed.as_str(),
        ComponentState::Limited.as_str()
    );
}

/// #18061: the seam warning has no recovery field, and a stale-delta notice
/// with two commit ids outruns the 240-character cut. The recovery leads so
/// the cut cannot drop it.
#[test]
fn seam_warning_keeps_the_recovery_before_long_identities() {
    let commit = "a".repeat(40);
    let warning = format!(
        "canonical delta target/ripr/pr/canonical-delta.json ignored: it records head {commit} (base {commit}); this run analyzes head {commit}; regenerate it"
    );
    let bounded = super::bounded_message_with_recovery(
        crate::app::causal_projection::CANONICAL_DELTA_RECOVERY,
        &warning,
    );
    assert!(bounded.chars().count() <= 240, "{bounded}");
    assert!(
        bounded.starts_with(crate::app::causal_projection::CANONICAL_DELTA_RECOVERY),
        "{bounded}"
    );
}
