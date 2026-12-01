//! Runs the stdlib-Python self-tests of the pre-allocation admission action
//! (#5391) so the checked-in decision scripts have a Rust-owned oracle.

use std::path::PathBuf;
use std::process::Command;

/// The `max-changed-lines` value the workflow actually wires, so the wrapper
/// tests certify the same cap the gate uses instead of a third copy (#14513).
fn wired_max_changed_lines() -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let workflow = std::fs::read_to_string(root.join(".github/workflows/routed-rust.yml"))
        .map_err(|e| e.to_string())?;
    let mut values = Vec::new();
    for rest in workflow.split("max-changed-lines:").skip(1) {
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix('\'')
            .ok_or_else(|| "max-changed-lines value must be quoted".to_string())?;
        let end = rest
            .find('\'')
            .ok_or_else(|| "max-changed-lines value must close".to_string())?;
        values.push(rest[..end].to_string());
    }
    assert_eq!(values.len(), 2, "expected two max-changed-lines inputs");
    assert_eq!(values[0], values[1], "max-changed-lines inputs disagree");
    Ok(values[0].clone())
}

/// The size fixture's total changed lines: the wired cap plus the 1700-line
/// exempt lockfile plus 3, so the residual is always just over the cap.
fn size_fixture_total() -> Result<u64, String> {
    Ok(wired_max_changed_lines()?
        .parse::<u64>()
        .map_err(|e| e.to_string())?
        + 1700
        + 3)
}

fn run_python_control(script: &str, argument: &str, expected: &str) -> Result<(), String> {
    run_python_args(script, &[std::ffi::OsStr::new(argument)], expected)
}

fn run_python_args(
    script: &str,
    arguments: &[&std::ffi::OsStr],
    expected: &str,
) -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let path = root
        .join(".github/actions/pr-candidate-admission")
        .join(script);
    let output = Command::new("python3")
        .arg(&path)
        .args(arguments)
        .output()
        .map_err(|error| format!("python3 must be available for {script}: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(format!(
            "{script} self-test failed: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if !stdout.contains(expected) && !String::from_utf8_lossy(&output.stderr).contains(expected) {
        return Err(format!("{script} unexpected output: {stdout}"));
    }
    Ok(())
}

fn run_self_test(script: &str, expected: &str) -> Result<(), String> {
    run_python_control(script, "--self-test", expected)
}

#[cfg(unix)]
#[test]
fn history_sync_scope_real_bash_controls_pass() -> Result<(), String> {
    // Includes the native H/G phase and allocation controls from the same
    // checked-in workflow shell; history-sync keeps its full proof route.
    run_python_control("test_history_sync_scope.py", "-q", "Ran 42 tests in")
}

#[cfg(unix)]
#[test]
fn explicit_pr_dispatch_real_bash_controls_pass() -> Result<(), String> {
    run_python_control("test_explicit_pr_dispatch.py", "-q", "Ran 28 tests in")
}

#[cfg(unix)]
#[test]
fn explicit_history_dispatch_real_subject_controls_pass() -> Result<(), String> {
    run_python_control("test_explicit_history_dispatch.py", "-q", "Ran 12 tests in")
}

#[cfg(unix)]
#[test]
fn history_sync_live_authorization_controls_pass() -> Result<(), String> {
    run_python_control("test_history_sync_live.py", "-q", "Ran 26 tests in")
}

#[cfg(unix)]
#[test]
fn mechanical_relocation_result_controls_pass() -> Result<(), String> {
    // #15217: the verified-relocation evidence rules of the Result block.
    run_python_control("test_relocation_scope.py", "-q", "Ran 7 tests in")
}

#[test]
fn mechanical_relocation_verifier_self_test_passes() -> Result<(), String> {
    run_python_control(
        "mechanical_relocation.py",
        "self-test",
        "mechanical relocation self-test: pass",
    )
}

/// #15217: the verifier refuses owners another file loads through `#[path]`
/// or `include!`; the checked-in list must match a fresh scan of the tree.
#[test]
fn mechanical_relocation_indirect_owner_list_is_current() -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    run_python_args(
        "mechanical_relocation.py",
        &[
            "indirect-owners".as_ref(),
            "--check".as_ref(),
            "--repo".as_ref(),
            root.as_os_str(),
        ],
        "policy/relocation-indirect-owners.txt: current",
    )
}

#[test]
fn candidate_admission_self_test_passes() -> Result<(), String> {
    run_self_test("candidate_admission.py", "controls passed")
}

#[test]
fn release_cut_admission_self_test_passes() -> Result<(), String> {
    run_self_test("release_cut_admission.py", "controls passed")
}

#[test]
fn trusted_admission_bundle_two_tree_controls_pass() -> Result<(), String> {
    run_self_test(
        "test_trusted_bundle.py",
        "trusted admission bundle controls passed",
    )
}

/// Executes the real action shell with a stubbed read-only `gh` so the
/// wrapper boundary (live-ref re-read) is exercised, not only the pure scripts.
fn run_wrapper(second_ref_packet_state: &str, initial_absent: bool) -> Result<i32, String> {
    run_scenario(second_ref_packet_state, initial_absent, None).map(|(code, _, _)| code)
}

/// The base carries an `active` packet bound to the product cut `b…b`; the
/// live ref does not move. `base_parent` is the first parent of the base commit.
/// Returns the exit code and the `cut_reason` the action published.
fn run_active_wrapper(files_json: &str, base_parent: &str) -> Result<(i32, String), String> {
    let extras = Extras {
        proposed: Some(packet_json("inactive", "cut-1", "", "")),
        ..Extras::default()
    };
    let (code, outputs, _) = run_scenario_full(
        "active",
        false,
        Some((files_json, base_parent)),
        false,
        false,
        &extras,
    )?;
    let reason = outputs
        .lines()
        .find_map(|line| line.strip_prefix("cut_reason="))
        .unwrap_or("")
        .to_string();
    Ok((code, reason))
}

fn run_active_wrapper_summary(
    files_json: &str,
    base_parent: &str,
) -> Result<(i32, String, String), String> {
    let extras = Extras {
        proposed: Some(packet_json("inactive", "cut-1", "", "")),
        ..Extras::default()
    };
    let (code, outputs, summary) = run_scenario_full(
        "active",
        false,
        Some((files_json, base_parent)),
        false,
        false,
        &extras,
    )?;
    let reason = outputs
        .lines()
        .find_map(|line| line.strip_prefix("cut_reason="))
        .unwrap_or("")
        .to_string();
    Ok((code, reason, summary))
}

static NEXT_SCENARIO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn run_scenario(
    second_ref_packet_state: &str,
    initial_absent: bool,
    active: Option<(&str, &str)>,
) -> Result<(i32, String, String), String> {
    run_scenario_body(
        second_ref_packet_state,
        initial_absent,
        active,
        false,
        false,
    )
}

fn run_scenario_body(
    second_ref_packet_state: &str,
    initial_absent: bool,
    active: Option<(&str, &str)>,
    missing_body: bool,
    hostile_head: bool,
) -> Result<(i32, String, String), String> {
    run_scenario_full(
        second_ref_packet_state,
        initial_absent,
        active,
        missing_body,
        hostile_head,
        &Extras::default(),
    )
}

/// Packet content the mock serves beyond the stock scenarios: `proposed` is the
/// PR head's copy of the packet, `base_raw` replaces the base packet's bytes.
#[derive(Default)]
struct Extras {
    proposed: Option<String>,
    base_raw: Option<String>,
    files: Option<&'static str>,
}

fn run_scenario_full(
    second_ref_packet_state: &str,
    initial_absent: bool,
    active: Option<(&str, &str)>,
    missing_body: bool,
    hostile_head: bool,
    extras: &Extras,
) -> Result<(i32, String, String), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let action_dir = root.join(".github/actions/pr-candidate-admission");
    let yaml = std::fs::read_to_string(action_dir.join("action.yml")).map_err(|e| e.to_string())?;
    let body: Vec<&str> = yaml
        .lines()
        .skip_while(|line| *line != "      run: |")
        .skip(1)
        .map(|line| line.strip_prefix("        ").unwrap_or(line))
        .collect();
    let tmp = std::env::temp_dir().join(format!(
        "ripr-wrapper-{second_ref_packet_state}-{initial_absent}-{}-{}",
        std::process::id(),
        NEXT_SCENARIO.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    std::fs::write(tmp.join("action.sh"), body.join("\n")).map_err(|e| e.to_string())?;
    let packet = |state: &str| {
        let value = if state == "inactive" {
            serde_json::json!({"state": state})
        } else {
            serde_json::json!({"state": state, "observed_main": {"sha": "b".repeat(40)}})
        };
        base64_encode(value.to_string().as_bytes())
    };
    let inactive = std::fs::read_to_string(root.join("policy/release-hard-cut-admission.json"))
        .map_err(|e| e.to_string())?;
    std::fs::write(tmp.join("inactive.json"), &inactive).map_err(|e| e.to_string())?;
    let (mode, moved) = match second_ref_packet_state {
        "http403" | "http404" => (second_ref_packet_state, String::new()),
        state => ("packet", packet(state)),
    };
    std::fs::write(tmp.join("second_mode"), mode).map_err(|e| e.to_string())?;
    std::fs::write(tmp.join("moved_packet.b64"), moved).map_err(|e| e.to_string())?;
    if initial_absent {
        std::fs::write(tmp.join("initial_absent"), "1").map_err(|e| e.to_string())?;
    }
    if missing_body {
        std::fs::write(tmp.join("missing_body"), "1").map_err(|e| e.to_string())?;
    }
    if hostile_head {
        std::fs::write(tmp.join("hostile_head"), "1").map_err(|e| e.to_string())?;
    }
    if let Some((files_json, base_parent)) = active {
        let packet = serde_json::json!({
            "schema_version": "1",
            "kind": "ripr_release_cut_admission",
            "release": "0.11.0",
            "state": "active",
            "generation": "cut-1",
            "controller_issue": 5114,
            "selection_issue": 2766,
            "observed_main": {"sha": "b".repeat(40), "tree": "c".repeat(40)},
            "admitted": [{
                "pr": 9,
                "head_sha": "9".repeat(40),
                "admission": "admitted",
                "disposition": "release_required_product",
                "owner_issue": 99,
                "release_effect": "landed before the final cut",
                "proof_refs": ["#99"]
            }],
            "non_claims": ["Admission is not product qualification or merge authority."]
        });
        std::fs::write(tmp.join("active.json"), packet.to_string()).map_err(|e| e.to_string())?;
        std::fs::write(tmp.join("files.json"), files_json).map_err(|e| e.to_string())?;
        std::fs::write(tmp.join("base_parent"), base_parent).map_err(|e| e.to_string())?;
    }
    if let Some(proposed) = &extras.proposed {
        std::fs::write(tmp.join("proposed.json"), proposed).map_err(|e| e.to_string())?;
    }
    if let Some(raw) = &extras.base_raw {
        std::fs::write(tmp.join("active.json"), raw).map_err(|e| e.to_string())?;
        std::fs::write(tmp.join("files.json"), extras.files.unwrap_or(PRODUCT_ONLY))
            .map_err(|e| e.to_string())?;
    }
    let gh = r#"#!/usr/bin/env bash
url=""; for a in "$@"; do case "$a" in repos/*) url="$a";; esac; done
case "$url" in
  */git/ref/*) if [ -e "$CONTROL_TMP/active.json" ]; then echo dddddddddddddddddddddddddddddddddddddddd; elif [ -e "$CONTROL_TMP/seen" ]; then echo ffffffffffffffffffffffffffffffffffffffff; else touch "$CONTROL_TMP/seen"; echo dddddddddddddddddddddddddddddddddddddddd; fi ;;
  */git/commits/bbbb*) echo '{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","tree":{"sha":"cccccccccccccccccccccccccccccccccccccccc"},"parents":[]}' ;;
  */git/commits/*) if [ -e "$CONTROL_TMP/base_parent" ]; then jq -n --arg p "$(cat "$CONTROL_TMP/base_parent")" '{sha:"dddddddddddddddddddddddddddddddddddddddd",tree:{sha:"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"},parents:[{sha:$p}]}'; else echo '{"sha":"dddddddddddddddddddddddddddddddddddddddd","tree":{"sha":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"},"parents":[]}'; fi ;;
  */contents/*ref=ffff*)
    case "$(cat "$CONTROL_TMP/second_mode")" in
      http403) echo "gh: Forbidden (HTTP 403)" >&2; exit 1 ;;
      http404) echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;;
      *) jq -n --arg c "$(cat "$CONTROL_TMP/moved_packet.b64")" '{content: $c}' ;;
    esac ;;
  */contents/*ref=aaaa*)
    if [ -e "$CONTROL_TMP/proposed.json" ]; then base64 "$CONTROL_TMP/proposed.json" | tr -d '\r\n' | jq -R '{content: .}'; exit 0; fi
    echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;;
  */contents/*)
    if [ -e "$CONTROL_TMP/initial_absent" ]; then echo "gh: Not Found (HTTP 404)" >&2; exit 1; fi
    if [ -e "$CONTROL_TMP/active.json" ]; then base64 "$CONTROL_TMP/active.json" | tr -d '\r\n' | jq -R '{content: .}'; exit 0; fi
    base64 "$CONTROL_TMP/inactive.json" | tr -d '\r\n' | jq -R '{content: .}' ;;
  */files?*) if [ -e "$CONTROL_TMP/files.json" ]; then cat "$CONTROL_TMP/files.json"; else echo '[{"filename":"src/lib.rs","status":"modified"}]'; fi ;;
  */pulls\?state*) echo '[]' ;;
  */issues/*comments*) echo '[]' ;;
  *) if [ -e "$CONTROL_TMP/hostile_head" ]; then printf '%s\n' '{"number":10,"state":"open","draft":false,"head":{"sha":"aaaaaaaaaaaa\nstatus=admitted","repo":{"full_name":"o/r"}},"base":{"ref":"main"},"changed_files":1,"additions":1,"deletions":0,"body":"Governing issue or accepted claim: #5391\nAcceptance delta (one sentence): race control"}'; elif [ -e "$CONTROL_TMP/missing_body" ]; then echo '{"number":10,"state":"open","draft":false,"head":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","repo":{"full_name":"o/r"}},"base":{"ref":"main"},"changed_files":1,"additions":1,"deletions":0,"body":""}'; else echo '{"number":10,"state":"open","draft":false,"head":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","repo":{"full_name":"o/r"}},"base":{"ref":"main"},"changed_files":1,"additions":1,"deletions":0,"body":"Governing issue or accepted claim: #5391\nAcceptance delta (one sentence): race control"}'; fi ;;
esac
"#;
    std::fs::write(tmp.join("gh"), gh).map_err(|e| e.to_string())?;
    let _ = Command::new("chmod").arg("+x").arg(tmp.join("gh")).status();
    // `join_paths` uses the host separator; a literal `:` splits Windows drive paths.
    let path = std::env::join_paths(std::iter::once(tmp.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .map_err(|e| e.to_string())?;
    let status = Command::new("bash")
        .args(["-e", "-o", "pipefail"])
        .arg(tmp.join("action.sh"))
        .env("PATH", path)
        .env("CONTROL_TMP", &tmp)
        .env("GITHUB_ACTION_PATH", &action_dir)
        .env("GITHUB_WORKSPACE", &root)
        .env("RUNNER_TEMP", &tmp)
        .env("GITHUB_OUTPUT", tmp.join("outputs"))
        .env("GITHUB_STEP_SUMMARY", tmp.join("summary"))
        .env("GH_TOKEN", "local-fixture")
        .env("ADMISSION_REPOSITORY", "o/r")
        .env("ADMISSION_PR_NUMBER", "10")
        .env("ADMISSION_EXPECTED_HEAD", "a".repeat(40))
        .env("ADMISSION_DOCS_ONLY", "false")
        .env("ADMISSION_MAX_CHANGED_FILES", "160")
        .env("ADMISSION_MAX_CHANGED_LINES", wired_max_changed_lines()?)
        // #14932: the workflow always hands the anchor in; the mock live ref is
        // d*40, so that is the pinned trusted source for these controls.
        .env("ADMISSION_TRUSTED_SHA", "d".repeat(40))
        .env("ADMISSION_MODE", "admit")
        .status()
        .map_err(|e| e.to_string())?;
    let outputs = std::fs::read_to_string(tmp.join("outputs")).unwrap_or_default();
    let summary = std::fs::read_to_string(tmp.join("summary")).unwrap_or_default();
    if std::env::var_os("KEEP_WRAPPER_TMP").is_none() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    let code = status
        .code()
        .ok_or_else(|| "wrapper ended by signal".to_string())?;
    Ok((code, outputs, summary))
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn wrapper_refuses_activation_observed_after_an_inactive_snapshot() -> Result<(), String> {
    let code = run_wrapper("active", false)?;
    if code == 0 {
        return Err("inactive->active movement during admission must not admit".to_string());
    }
    Ok(())
}

#[test]
fn wrapper_tolerates_main_moving_between_inactive_snapshots() -> Result<(), String> {
    let code = run_wrapper("inactive", false)?;
    if code != 0 {
        return Err(format!(
            "inactive->inactive movement must admit, got exit {code}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_refuses_unreadable_packet_after_bootstrap_movement() -> Result<(), String> {
    if run_wrapper("http403", true)? == 0 {
        return Err("404 then 403 after base movement must not admit".to_string());
    }
    if run_wrapper("http403", false)? == 0 {
        return Err("a 403 on the moved base must not admit".to_string());
    }
    if run_wrapper("active", true)? == 0 {
        return Err("bootstrap then activation must not admit".to_string());
    }
    Ok(())
}

#[test]
fn wrapper_admits_bootstrap_when_the_moved_base_also_has_no_packet() -> Result<(), String> {
    let code = run_wrapper("http404", true)?;
    if code != 0 {
        return Err(format!(
            "404 then 404 must admit the bootstrap PR, got exit {code}"
        ));
    }
    Ok(())
}

const PACKET_ONLY: &str =
    r#"[{"filename":"policy/release-hard-cut-admission.json","status":"modified"}]"#;
const PRODUCT_ONLY: &str = r#"[{"filename":"src/lib.rs","status":"modified"}]"#;

#[test]
fn wrapper_refuses_ordinary_pr_while_the_packet_is_active() -> Result<(), String> {
    for (parent, expected) in [("b", "cut_frozen"), ("9", "cut_main_moved")] {
        let (code, reason) = run_active_wrapper(PRODUCT_ONLY, &parent.repeat(40))?;
        if code != 1 || reason != expected {
            return Err(format!(
                "ordinary PR (base parent {parent}) must be refused as {expected}, got exit {code} reason {reason:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn wrapper_summary_names_the_missing_template_lines() -> Result<(), String> {
    let (code, outputs, summary) = run_scenario_body("inactive", false, None, true, false)?;
    if code != 1 {
        return Err(format!(
            "a PR body missing the template lines must be refused, got exit {code}: {outputs}"
        ));
    }
    if !outputs.contains("reason=claim_identity_missing")
        || !outputs.contains("Governing issue or accepted claim:")
    {
        return Err(format!(
            "action outputs must carry the concrete refusal detail, got: {outputs}"
        ));
    }
    if !summary.contains("- refusal reason: `claim_identity_missing`")
        || !summary.contains("Governing issue or accepted claim:")
        || !summary.contains("Acceptance delta (one sentence):")
    {
        return Err(format!(
            "step summary must name the missing template lines, got: {summary}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_summary_names_the_concrete_hard_cut_refusal_reason() -> Result<(), String> {
    let (code, reason, summary) = run_active_wrapper_summary(PRODUCT_ONLY, &"b".repeat(40))?;
    if code != 1 || reason != "cut_frozen" {
        return Err(format!(
            "ordinary PR must be refused as cut_frozen, got exit {code} reason {reason:?}"
        ));
    }
    if !summary.contains("- refusal reason: `cut_frozen`")
        || !summary.contains("hard-cut freeze")
        || summary.contains("- hard-cut refusal reason:")
    {
        return Err(format!(
            "step summary must name the single concrete refusal reason, got: {summary}"
        ));
    }
    if summary.matches("- refusal reason:").count() != 1 {
        return Err(format!(
            "step summary must present exactly one primary refusal reason, got: {summary}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_summary_names_one_primary_reason_when_both_admissions_refuse() -> Result<(), String> {
    let (code, outputs, summary) = run_scenario_body(
        "active",
        false,
        Some((PRODUCT_ONLY, &"b".repeat(40))),
        true,
        false,
    )?;
    if code != 1
        || !outputs.contains("reason=claim_identity_missing")
        || !outputs.contains("cut_reason=cut_frozen")
    {
        return Err(format!(
            "both-refused fixture must refuse as candidate and hard-cut, got exit {code}: {outputs}"
        ));
    }
    if summary.matches("- refusal reason:").count() != 1
        || !summary.contains("- refusal reason: `claim_identity_missing`")
        || !summary.contains("- also refused (subordinate): hard-cut `cut_frozen`")
        || summary.contains("- hard-cut refusal reason:")
    {
        return Err(format!(
            "step summary must present the candidate refusal as primary and the hard-cut refusal as subordinate, got: {summary}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_sanitizes_newline_bearing_head_in_outputs() -> Result<(), String> {
    let (code, outputs, summary) = run_scenario_body("inactive", false, None, false, true)?;
    if code != 1 || !outputs.contains("reason=candidate_head_moved") {
        return Err(format!(
            "newline-bearing head must be refused as candidate_head_moved, got exit {code}: {outputs}"
        ));
    }
    if outputs.lines().any(|line| line == "status=admitted") {
        return Err(format!(
            "newline-bearing head must not forge an extra GITHUB_OUTPUT line, got: {outputs}"
        ));
    }
    // 11 candidate/cut lines, four history-sync lines (#12437), the
    // observational concurrent-claims line (#11736), and one fixed native
    // admission generation from the protected base (#14500), each on its own line.
    let generations = outputs
        .lines()
        .filter(|line| *line == "native_admission_generation=native-h-admission-v1")
        .count();
    if outputs.lines().count() != 17
        || generations != 1
        || !outputs
            .lines()
            .any(|line| line.starts_with("detail=") && line.contains("status=admitted"))
    {
        return Err(format!(
            "sanitized detail must stay on its single detail line, got: {outputs}"
        ));
    }
    if summary.lines().any(|line| line == "status=admitted") {
        return Err(format!(
            "newline-bearing head must not forge a step-summary line, got: {summary}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_admits_packet_only_pr_while_the_packet_is_active() -> Result<(), String> {
    for parent in ["b", "9"] {
        let (code, reason) = run_active_wrapper(PACKET_ONLY, &parent.repeat(40))?;
        if code != 0 || reason != "cut_packet_control_update" {
            return Err(format!(
                "packet-only PR (base parent {parent}) must admit as cut_packet_control_update, got exit {code} reason {reason:?}"
            ));
        }
    }
    Ok(())
}

fn packet_json(state: &str, generation: &str, sha: &str, tree: &str) -> String {
    let bound = state != "inactive";
    serde_json::json!({
        "schema_version": "1",
        "kind": "ripr_release_cut_admission",
        "release": "0.11.0",
        "state": state,
        "generation": generation,
        "controller_issue": 5114,
        "selection_issue": 2766,
        "observed_main": {
            "sha": bound.then(|| sha.to_string()),
            "tree": bound.then(|| tree.to_string())
        },
        "admitted": [],
        "non_claims": ["Admission is not product qualification or merge authority."]
    })
    .to_string()
}

/// Runs the wrapper against an active base (cut `b…b`, base parent `b…b`) with
/// the PR head carrying `proposed`; returns the exit code and `cut_reason`.
fn run_control_update(proposed: String) -> Result<(i32, String), String> {
    let extras = Extras {
        proposed: Some(proposed),
        ..Extras::default()
    };
    let (code, outputs, _) = run_scenario_full(
        "active",
        false,
        Some((PACKET_ONLY, &"b".repeat(40))),
        false,
        false,
        &extras,
    )?;
    let reason = outputs
        .lines()
        .find_map(|line| line.strip_prefix("cut_reason="))
        .unwrap_or("")
        .to_string();
    Ok((code, reason))
}

#[test]
fn wrapper_admits_a_sound_reopen_and_refuses_unsound_control_updates() -> Result<(), String> {
    let (code, reason) = run_control_update(packet_json("inactive", "cut-1", "", ""))?;
    if code != 0 || reason != "cut_packet_control_update" {
        return Err(format!("reopening must admit, got {code} {reason:?}"));
    }
    let pin = packet_json(
        "candidate_pinned",
        "cut-1",
        &"b".repeat(40),
        &"c".repeat(40),
    );
    let (code, reason) = run_control_update(pin)?;
    if code != 0 || reason != "cut_packet_control_update" {
        return Err(format!(
            "pinning the same cut must admit, got {code} {reason:?}"
        ));
    }
    let moved_pin = packet_json(
        "candidate_pinned",
        "cut-1",
        &"f".repeat(40),
        &"c".repeat(40),
    );
    let successor = packet_json("active", "cut-2", &"d".repeat(40), &"e".repeat(40));
    for (name, proposed) in [
        ("a pin that moves the cut", moved_pin),
        ("an active-to-active replacement", successor),
        ("an unparseable packet", "{not json".to_string()),
    ] {
        let (code, reason) = run_control_update(proposed)?;
        if code != 1 || reason != "cut_packet_transition_invalid" {
            return Err(format!("{name} must be refused, got {code} {reason:?}"));
        }
    }
    Ok(())
}

#[test]
fn wrapper_activation_must_bind_the_exact_live_main() -> Result<(), String> {
    // Inactive base; live main is d…d / tree e…e (the mock's base commit).
    // The stock inactive scenario changes product files, so only the exact
    // binding rule is observable through a packet-only file list.
    let extras = |sha: &str, tree: &str| Extras {
        proposed: Some(packet_json("active", "cut-2", sha, tree)),
        base_raw: Some(packet_json("inactive", "cut-1", "", "")),
        files: Some(PACKET_ONLY),
    };
    let run = |e: Extras| -> Result<(i32, String), String> {
        let (code, outputs, _) = run_scenario_full("inactive", false, None, false, false, &e)?;
        let reason = outputs
            .lines()
            .find_map(|line| line.strip_prefix("cut_reason="))
            .unwrap_or("")
            .to_string();
        Ok((code, reason))
    };
    let (code, reason) = run(extras(&"d".repeat(40), &"e".repeat(40)))?;
    if code != 0 || reason != "cut_inactive" {
        return Err(format!(
            "exact-main activation must admit, got {code} {reason:?}"
        ));
    }
    let (code, reason) = run(extras(&"b".repeat(40), &"c".repeat(40)))?;
    if code != 1 || reason != "cut_packet_transition_invalid" {
        return Err(format!(
            "stale-main activation must be refused, got {code} {reason:?}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_unusable_base_packet_refuses_products_but_admits_the_repair() -> Result<(), String> {
    let broken = |files: &'static str, proposed: Option<String>| -> Result<(i32, String), String> {
        let extras = Extras {
            proposed,
            base_raw: Some("{broken".to_string()),
            files: Some(files),
        };
        let (code, outputs, _) = run_scenario_full("inactive", false, None, false, false, &extras)?;
        let reason = outputs
            .lines()
            .find_map(|line| line.strip_prefix("cut_reason="))
            .unwrap_or("")
            .to_string();
        Ok((code, reason))
    };
    let (code, reason) = broken(PRODUCT_ONLY, None)?;
    if code != 1 || reason != "cut_packet_invalid" {
        return Err(format!("product PR must be refused, got {code} {reason:?}"));
    }
    let (code, reason) = broken(PACKET_ONLY, Some(packet_json("inactive", "cut-1", "", "")))?;
    if code != 0 || reason != "cut_packet_repair" {
        return Err(format!(
            "packet-only repair must admit, got {code} {reason:?}"
        ));
    }
    let active = packet_json("active", "cut-9", &"f".repeat(40), &"f".repeat(40));
    let (code, reason) = broken(PACKET_ONLY, Some(active))?;
    if code != 1 || reason != "cut_packet_invalid" {
        return Err(format!(
            "a repair may only land inactive, got {code} {reason:?}"
        ));
    }
    let (code, reason) = broken(PACKET_ONLY, Some("{still broken".to_string()))?;
    if code != 1 || reason != "cut_packet_invalid" {
        return Err(format!(
            "a repair that stays invalid must be refused, got {code} {reason:?}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_unreadable_head_packet_fails_closed_for_a_packet_only_pr() -> Result<(), String> {
    // No proposed.json: the mock answers the head-ref read with HTTP 404.
    let (code, outputs, _) = run_scenario("active", false, Some((PACKET_ONLY, &"b".repeat(40))))?;
    if code != 1 || !outputs.contains("cut_reason=cut_packet_transition_invalid") {
        return Err(format!(
            "unreadable head packet must refuse, got {code}: {outputs}"
        ));
    }
    Ok(())
}

/// Real action shell with a stubbed `gh` for a PR whose file listing has
/// count-less entries (GitHub omits counts past its diff budget). Three
/// lockfiles are generated by the base `.gitattributes`; `src/lib.rs` is not.
/// `head_after` is what the PR head reads as after the file listing;
/// `blobs` selects how the hand-written file's base/head contents read.
struct SizeCase<'a> {
    head_after: &'a str,
    blobs: &'a str,
    compare: &'a str,
}

fn run_size_wrapper(case: &SizeCase) -> Result<(i32, String), String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let action_dir = root.join(".github/actions/pr-candidate-admission");
    let yaml = std::fs::read_to_string(action_dir.join("action.yml")).map_err(|e| e.to_string())?;
    let body: Vec<&str> = yaml
        .lines()
        .skip_while(|line| *line != "      run: |")
        .skip(1)
        .map(|line| line.strip_prefix("        ").unwrap_or(line))
        .collect();
    let tmp = std::env::temp_dir().join(format!(
        "ripr-size-wrapper-{}-{}",
        std::process::id(),
        NEXT_SCENARIO.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    std::fs::write(tmp.join("action.sh"), body.join("\n")).map_err(|e| e.to_string())?;
    let files = serde_json::json!([
        {"filename": "fixtures/a/package-lock.json", "status": "modified", "additions": 1700, "deletions": 0},
        {"filename": "fixtures/b/package-lock.json", "status": "modified"},
        {"filename": "fixtures/c/package-lock.json", "status": "modified"},
        {"filename": "src/lib.rs", "status": "modified"}
    ]);
    std::fs::write(tmp.join("files.json"), files.to_string()).map_err(|e| e.to_string())?;
    std::fs::write(tmp.join("head_after"), case.head_after).map_err(|e| e.to_string())?;
    std::fs::write(tmp.join("blobs"), case.blobs).map_err(|e| e.to_string())?;
    std::fs::write(tmp.join("compare"), case.compare).map_err(|e| e.to_string())?;
    let gh = r#"#!/usr/bin/env bash
url=""; jq_arg=""; prev=""
for a in "$@"; do case "$a" in repos/*) url="$a";; esac; [ "$prev" = "--jq" ] && jq_arg="$a"; prev="$a"; done
head=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
case "$url" in
  */git/ref/*) echo dddddddddddddddddddddddddddddddddddddddd ;;
  */git/commits/*) echo '{"sha":"dddddddddddddddddddddddddddddddddddddddd","tree":{"sha":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"},"parents":[]}' ;;
  */compare/*) if [ "$(cat "$CONTROL_TMP/compare")" = ok ]; then echo mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm | tr m 3; else echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1; fi ;;
  */contents/.gitattributes*) printf 'package-lock.json linguist-generated\n' ;;
  */contents/src/lib.rs*)
    mode="$(cat "$CONTROL_TMP/blobs")"
    case "$mode" in
      error) echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1 ;;
      size_error) if [ "$jq_arg" = ".size" ]; then echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1; else echo raw >> "$CONTROL_TMP/raw_reads"; printf 'a\nb\n'; fi ;;
      contents_error) if [ "$jq_arg" = ".size" ]; then echo 120; else echo raw >> "$CONTROL_TMP/raw_reads"; echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1; fi ;;
      slow) if [ "$jq_arg" = ".size" ]; then echo 120; else echo raw >> "$CONTROL_TMP/raw_reads"; exec sleep 60; fi ;;
      binary) if [ "$jq_arg" = ".size" ]; then echo 120; else echo raw >> "$CONTROL_TMP/raw_reads"; printf '\377\376\000binary\n'; fi ;;
      huge) if [ "$jq_arg" = ".size" ]; then echo 5000000; else echo raw >> "$CONTROL_TMP/raw_reads"; echo "downloaded an oversized blob" >&2; exit 1; fi ;;
      *) if [ "$jq_arg" = ".size" ]; then echo 120; else echo raw >> "$CONTROL_TMP/raw_reads"; printf 'a\nb\nc\nd\ne\n'; fi ;;
    esac ;;
  */contents/*) echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;;
  */files?*) cat "$CONTROL_TMP/files.json" ;;
  */pulls\?state*) echo '[]' ;;
  *pulls/10) if [ "$jq_arg" = ".head.sha" ]; then if [ "$(cat "$CONTROL_TMP/head_after")" = unreadable ]; then echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1; fi; cat "$CONTROL_TMP/head_after"; else echo '{"number":10,"state":"open","draft":false,"head":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","repo":{"full_name":"o/r"}},"base":{"ref":"main","sha":"dddddddddddddddddddddddddddddddddddddddd"},"changed_files":4,"additions":__TOTAL__,"deletions":0,"body":"Governing issue or accepted claim: #5391\nAcceptance delta (one sentence): size envelope control"}'; fi ;;
  *) echo '{}' ;;
esac
"#;
    let gh = gh.replace("__TOTAL__", &size_fixture_total()?.to_string());
    std::fs::write(tmp.join("gh"), gh).map_err(|e| e.to_string())?;
    let _ = Command::new("chmod").arg("+x").arg(tmp.join("gh")).status();
    // Python's subprocess cannot launch an extensionless script on Windows; a
    // .cmd shim lets PATHEXT resolution reach the bash stub (#9272).
    std::fs::write(tmp.join("gh.cmd"), "@bash \"%~dp0gh\" %*\r\n").map_err(|e| e.to_string())?;
    // `join_paths` uses the host separator; a literal `:` splits Windows drive paths.
    let path = std::env::join_paths(std::iter::once(tmp.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .map_err(|e| e.to_string())?;
    let status = Command::new("bash")
        .args(["-e", "-o", "pipefail"])
        .arg(tmp.join("action.sh"))
        .env("PATH", path)
        .env("CONTROL_TMP", &tmp)
        .env("GITHUB_ACTION_PATH", &action_dir)
        .env("GITHUB_WORKSPACE", &root)
        .env("RUNNER_TEMP", &tmp)
        .env("GITHUB_OUTPUT", tmp.join("outputs"))
        .env("GITHUB_STEP_SUMMARY", tmp.join("summary"))
        .env("GH_TOKEN", "local-fixture")
        .env("ADMISSION_REPOSITORY", "o/r")
        .env("ADMISSION_PR_NUMBER", "10")
        .env("ADMISSION_EXPECTED_HEAD", "a".repeat(40))
        .env("ADMISSION_DOCS_ONLY", "false")
        .env("ADMISSION_MAX_CHANGED_FILES", "160")
        .env("ADMISSION_MAX_CHANGED_LINES", wired_max_changed_lines()?)
        // #14932: the workflow always hands the anchor in; the mock live ref is
        // d*40, so that is the pinned trusted source for these controls.
        .env("ADMISSION_TRUSTED_SHA", "d".repeat(40))
        .env("ADMISSION_MODE", "admit")
        .status()
        .map_err(|e| e.to_string())?;
    let mut outputs = std::fs::read_to_string(tmp.join("outputs")).unwrap_or_default();
    let raw_reads =
        std::fs::read_to_string(tmp.join("raw_reads")).map_or(0, |reads| reads.lines().count());
    outputs.push_str(&format!("\nraw_reads={raw_reads}\n"));
    let _ = std::fs::remove_dir_all(&tmp);
    let code = status
        .code()
        .ok_or_else(|| "wrapper ended by signal".to_string())?;
    Ok((code, outputs))
}

fn size_outcome(case: &SizeCase) -> Result<(i32, String, String), String> {
    let (code, outputs) = run_size_wrapper(case)?;
    let field = |name: &str| {
        outputs
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap_or("")
            .to_string()
    };
    Ok((code, field("reason="), field("changed_lines=")))
}

fn raw_reads(case: &SizeCase) -> Result<usize, String> {
    let (_, outputs) = run_size_wrapper(case)?;
    outputs
        .lines()
        .find_map(|line| line.strip_prefix("raw_reads="))
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| "raw read count missing".to_string())
}

const STABLE_HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn wrapper_admits_a_lockfile_pr_whose_listing_lacks_counts() -> Result<(), String> {
    // The fixture total is the wired cap plus 1703; 1700 are listed on one lockfile, the other two lockfiles
    // and src/lib.rs list without counts. The hand-written file is bounded by its
    // base+head lines (5+5), everything else is generated.
    let (code, reason, lines) = size_outcome(&SizeCase {
        head_after: STABLE_HEAD,
        blobs: "ok",
        compare: "ok",
    })?;
    if code != 0 || reason != "candidate_current_unique_bounded" || lines != "10" {
        return Err(format!(
            "expected admission at 10 lines, got {code} {reason} {lines}"
        ));
    }
    Ok(())
}

#[test]
fn wrapper_counts_everything_when_the_head_moves_after_the_file_listing() -> Result<(), String> {
    let moved = "b".repeat(40);
    for head_after in [moved.as_str(), "unreadable"] {
        let (code, reason, lines) = size_outcome(&SizeCase {
            head_after,
            blobs: "ok",
            compare: "ok",
        })?;
        if code != 1
            || reason != "qualification_scope_oversized"
            || lines != size_fixture_total()?.to_string()
        {
            return Err(format!(
                "head_after={head_after} discounts nothing, got {code} {reason} {lines}"
            ));
        }
    }
    Ok(())
}

#[test]
fn wrapper_keeps_the_residual_counted_when_a_bound_cannot_be_read() -> Result<(), String> {
    for (blobs, compare) in [
        ("error", "ok"),
        ("size_error", "ok"),
        ("contents_error", "ok"),
        ("binary", "ok"),
        // Blocks past the 30 s read bound; the others return at once.
        ("slow", "ok"),
        ("huge", "ok"),
        ("ok", "error"),
    ] {
        let (code, reason, lines) = size_outcome(&SizeCase {
            head_after: STABLE_HEAD,
            blobs,
            compare,
        })?;
        // Only the listed 1700-line lockfile stays exempt: total - 1700.
        if code != 1
            || reason != "qualification_scope_oversized"
            || lines != (size_fixture_total()? - 1700).to_string()
        {
            return Err(format!(
                "blobs={blobs} compare={compare} must keep the residual counted, got {code} {reason} {lines}"
            ));
        }
    }
    Ok(())
}

#[test]
fn wrapper_rejects_an_oversized_blob_before_downloading_it() -> Result<(), String> {
    // The size read alone refuses the blob; the stub records every raw fetch.
    let reads = raw_reads(&SizeCase {
        head_after: STABLE_HEAD,
        blobs: "huge",
        compare: "ok",
    })?;
    if reads != 0 {
        return Err(format!("an oversized blob was downloaded {reads} time(s)"));
    }
    Ok(())
}
