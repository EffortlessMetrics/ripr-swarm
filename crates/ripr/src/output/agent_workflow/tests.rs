#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::app::agent_workflow::{
    AgentWorkflowArtifactState, AgentWorkflowOutputs, AgentWorkflowSeam,
};

fn manifest() -> AgentWorkflowManifest {
    AgentWorkflowManifest {
        root: ".".to_string(),
        mode: "draft".to_string(),
        out_dir: "target/ripr/workflow".to_string(),
        seam: AgentWorkflowSeam {
            seam_id: "67fc764ba37d77bd".to_string(),
            file: Some("src/pricing.rs".to_string()),
            line: Some(88),
            seam_kind: Some("predicate_boundary".to_string()),
            grip_class: Some("weakly_gripped".to_string()),
            why: Some("changed owner function".to_string()),
            missing_discriminator: Some("amount == discount_threshold".to_string()),
            assertion_shape: Some("assert_eq!(...)".to_string()),
            assertion_note: None,
            recommended_test_file: Some("tests/pricing.rs".to_string()),
            recommended_test_name: Some(
                "discount_threshold_equality_boundary_is_asserted".to_string(),
            ),
            related_test_to_imitate: Some("applies_discount_above_threshold".to_string()),
            imitate_form_only: false,
        },
        outputs: AgentWorkflowOutputs {
            workflow_manifest: "target/ripr/workflow/workflow.json".to_string(),
            commands_markdown: "target/ripr/workflow/commands.md".to_string(),
            agent_brief: "target/ripr/workflow/agent-brief.json".to_string(),
        },
        artifacts: vec![AgentWorkflowArtifact {
            name: "before_snapshot".to_string(),
            label: "before snapshot".to_string(),
            path: "target/ripr/workflow/before.repo-exposure.json".to_string(),
            required: true,
            state: AgentWorkflowArtifactState::Missing,
        }],
        commands: vec![AgentWorkflowCommand {
            step: "before_snapshot".to_string(),
            artifact: "target/ripr/workflow/before.repo-exposure.json".to_string(),
            purpose: "Capture static seam evidence before editing tests.".to_string(),
            command: "ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/before.repo-exposure.json".to_string(),
            command_spec: None,
        }],
        missing_inputs: vec![AgentWorkflowCommand {
            step: "before_snapshot".to_string(),
            artifact: "target/ripr/workflow/before.repo-exposure.json".to_string(),
            purpose: "Capture static seam evidence before editing tests.".to_string(),
            command: "ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/before.repo-exposure.json".to_string(),
            command_spec: None,
        }],
    }
}

#[test]
fn workflow_json_is_structured_and_advisory() -> Result<(), String> {
    let rendered = render_agent_workflow_json(&manifest())?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse JSON: {err}"))?;

    assert_eq!(value["schema_version"], AGENT_WORKFLOW_SCHEMA_VERSION);
    assert_eq!(value["status"], "ready");
    assert_eq!(value["seam"]["seam_id"], "67fc764ba37d77bd");
    assert_eq!(value["boundaries"]["source_edits"], false);
    // The artifact's `required` flag is the producer's active-loop
    // classification, not an unconditional literal.
    assert_eq!(value["artifacts"][0]["required"], true);
    assert_eq!(
        value["next_command"]["command"],
        "ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/before.repo-exposure.json"
    );
    Ok(())
}

/// FIX (round-1 review): the Some partition must be demonstrated end to end —
/// a typed spec on a command renders as a structured `command_spec`
/// object beside the display, not just as the legacy string.
#[test]
fn workflow_json_carries_the_typed_command_spec() -> Result<(), String> {
    let mut manifest = manifest();
    let spec = crate::agent::command_specs::agent_regeneration_command_spec(
        crate::agent::command_specs::AgentArtifactRoute::Packet,
        ".",
        "67fc764ba37d77bd",
        "target/ripr/workflow/agent-packet.json",
    );
    let spec_json = serde_json::to_value(&spec).map_err(|err| err.to_string())?;
    manifest.commands[0].command_spec = Some(spec.clone());
    let rendered = render_agent_workflow_json(&manifest)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse JSON: {err}"))?;
    assert_eq!(value["commands"][0]["command_spec"], spec_json);
    assert_eq!(value["commands"][0]["command_spec"]["role"], "regeneration");
    assert_eq!(
        value["commands"][0]["command_spec"]["execution_mode"],
        "shell_required"
    );
    Ok(())
}

#[test]
fn workflow_markdown_discloses_both_supported_command_shells() -> Result<(), String> {
    let rendered = render_agent_workflow_commands_md(&manifest());

    // A bare `bash` substring proves nothing here: every command block is
    // already fenced as ```bash. The disclosure must be prose that reaches
    // the reader before the first copyable command. The pinned sentence is
    // host-aware (#7729): bash forms off Windows, the Windows console form
    // on it.
    let pinned_disclosure = if cfg!(windows) {
        "Each step includes command forms for the Windows console and, where supported, PowerShell forms; unavailable variants are disclosed."
    } else {
        "Each step includes Bash command forms and, where supported, PowerShell forms; unavailable variants are disclosed."
    };
    let disclosure = rendered
        .find(pinned_disclosure)
        .ok_or_else(|| format!("commands.md must disclose the host command shell: {rendered}"))?;
    let first_fence = rendered
        .find("```bash")
        .ok_or_else(|| "commands.md must still fence commands as bash".to_string())?;
    assert!(
        disclosure < first_fence,
        "shell disclosure at {disclosure} must precede the first command fence at {first_fence}"
    );
    assert!(
        rendered.contains("PowerShell"),
        "disclosure must name PowerShell: {rendered}"
    );
    assert!(rendered.contains("```powershell"));
    Ok(())
}

#[test]
fn workflow_markdown_translates_bash_apostrophe_escaping_for_powershell() {
    let mut value = manifest();
    value.commands[0].command = "ripr agent start --root 'it'\\''s' > 'out'".to_string();
    let rendered = render_agent_workflow_commands_md(&value);
    assert!(
        rendered.contains("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((ripr agent start --root 'it''s') | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('out'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }")
    );
}

/// `display_path` (`agent::loop_commands`) only swaps `\` for `/`, so an
/// absolute Windows root keeps its drive-letter prefix. Git Bash resolves that; WSL bash
/// reads it as a path relative to the current directory and the `>`
/// redirection fails before ripr runs. Recommending "bash on Windows"
/// without that distinction sends the one affected reader to an environment
/// where the copied command still breaks, so the caveat is load-bearing and
/// is pinned here rather than left to review.
#[test]
fn workflow_markdown_does_not_offer_wsl_as_an_unqualified_windows_shell() -> Result<(), String> {
    let rendered = render_agent_workflow_commands_md(&manifest());

    let wsl = rendered
        .find("WSL")
        .ok_or_else(|| format!("disclosure must address WSL explicitly: {rendered}"))?;
    let git_bash = rendered
        .find("Git Bash")
        .ok_or_else(|| format!("disclosure must name Git Bash: {rendered}"))?;
    assert!(
        git_bash < wsl,
        "Git Bash must be the recommendation the reader meets first, \
             with WSL qualified afterwards: {rendered}"
    );
    assert!(
        rendered.contains("/mnt/"),
        "the WSL caveat must name the translation a reader has to perform, \
             not merely discourage it: {rendered}"
    );
    Ok(())
}

#[test]
fn workflow_json_declares_bash_as_the_command_shell() -> Result<(), String> {
    let rendered = render_agent_workflow_json(&manifest())?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse JSON: {err}"))?;

    // Machine consumers never read commands.md, so the manifest must carry
    // the same boundary the Markdown header states. Host-aware (#7729):
    // the command strings are bash source off Windows and the Windows
    // console form on it.
    let expected_shell = if cfg!(windows) {
        "windows-console"
    } else {
        "bash"
    };
    assert_eq!(
        value["command_shell"], expected_shell,
        "workflow manifest must name the shell its command strings assume: {rendered}"
    );
    Ok(())
}

/// #21103: an unrelated test was named to imitate with no warning.
#[test]
fn commands_say_when_the_named_test_does_not_call_the_changed_function() {
    let mut manifest = manifest();
    let called = render_agent_workflow_commands_md(&manifest);
    assert!(
        called.contains("- Imitate: `applies_discount_above_threshold`\n"),
        "{called}"
    );

    manifest.seam.imitate_form_only = true;
    let unrelated = render_agent_workflow_commands_md(&manifest);
    assert!(
        unrelated.contains("- Imitate: `applies_discount_above_threshold` (ripr did not see it call the changed function; check that it does before copying more than the form of its assertion)\n"),
        "{unrelated}"
    );
}

#[test]
fn workflow_markdown_lists_commands_and_boundaries() {
    let rendered = render_agent_workflow_commands_md(&manifest());

    assert!(rendered.contains("# RIPR Agent Workflow"));
    assert!(rendered.contains("Missing discriminator"));
    assert!(rendered.contains("ripr check --root . --mode draft"));
    assert!(rendered.contains("Does not edit source files."));
    assert!(rendered.contains("Does not call an LLM API."));
}

/// Plain-text Missing Inputs used `powershell_text_variant`, which used to
/// collapse `Unavailable` into silence. A compound or untranslatable
/// command must still name the disclosure; a same-as-Bash command must not.
#[test]
fn missing_inputs_disclose_when_powershell_form_is_unavailable() {
    let mut value = manifest();
    value.missing_inputs[0].command = "ripr check --root . --mode draft && true".to_string();
    let rendered = render_agent_workflow_commands_md(&value);
    let missing = rendered
        .split("## Missing Inputs")
        .nth(1)
        .unwrap_or(&rendered);
    assert!(
        missing.contains(&format!(
            "  (PowerShell) `{POWERSHELL_UNAVAILABLE_DISCLOSURE}`"
        )),
        "{missing}"
    );

    value.missing_inputs[0].command = "ripr check --root . --mode draft".to_string();
    let same = render_agent_workflow_commands_md(&value);
    let missing_same = same.split("## Missing Inputs").nth(1).unwrap_or(&same);
    assert!(!missing_same.contains("(PowerShell)"), "{missing_same}");
}

/// #20589: a missing input whose step is printed above names that step. Its
/// command, in either shell form, appears once in the document.
#[test]
fn missing_inputs_name_the_step_instead_of_repeating_its_command() {
    let value = manifest();
    let command = value.commands[0].command.as_str();
    let rendered = render_agent_workflow_commands_md(&value);
    let (steps, missing) = rendered
        .split_once("## Missing Inputs")
        .unwrap_or((rendered.as_str(), ""));
    assert!(steps.contains("### before snapshot"), "{rendered}");
    assert_eq!(rendered.matches(command).count(), 1, "{rendered}");
    assert!(
        missing.contains(
            "- `target/ripr/workflow/before.repo-exposure.json`: run the \"before snapshot\" step above\n"
        ),
        "{missing}"
    );
    assert!(!missing.contains("(PowerShell)"), "{missing}");
    assert!(
        missing.contains("Not present when this file was written"),
        "{missing}"
    );
}

/// Control: a missing input that no printed step runs keeps its full command,
/// so a pointer never names a step the reader cannot find or a different
/// command under the same name.
#[test]
fn a_missing_input_without_its_step_keeps_the_command() {
    let mut other_command = manifest();
    other_command.missing_inputs[0].command = "ripr check --root other".to_string();
    let mut no_step = manifest();
    no_step.commands.clear();
    for value in [other_command, no_step] {
        let rendered = render_agent_workflow_commands_md(&value);
        assert!(
            rendered.contains(&format!(
                "is missing; run `{}`",
                value.missing_inputs[0].command
            )),
            "{rendered}"
        );
        assert!(!rendered.contains("step above"), "{rendered}");
    }
}
