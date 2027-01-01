use crate::app::agent_workflow::{
    AGENT_WORKFLOW_SCHEMA_VERSION, AgentWorkflowArtifact, AgentWorkflowCommand,
    AgentWorkflowManifest, AgentWorkflowSeam,
};
use crate::output::markdown::{POWERSHELL_UNAVAILABLE_DISCLOSURE, PowershellForm, powershell_form};
use serde_json::{Value, json};

/// Shell that every `command` string in this packet is written for.
///
/// The command strings are quoted for the running host's shell family
/// (#7729), so the manifest names that family in `command_shell`:
///
/// - `"bash"` off Windows: the commands are POSIX single-quote bash source
///   with `>` redirection, built by `agent::loop_commands::shell_arg`.
/// - `"windows-console"` on Windows: the same builders emit the double-quote
///   console form, which cmd.exe, PowerShell, and Git Bash all honor for
///   spaced paths.
///
/// Naming the family keeps the packet honest: cmd.exe treats `'` as a
/// literal character and PowerShell rejects the `'\''` escape, so a
/// bash-labelled packet on Windows would mislead, and a console-labelled
/// packet off Windows would too. Emitting an argv form for other shells is
/// out of scope here.
const COMMAND_SHELL: &str = "bash";
/// Host shell label for the workflow manifest (#7729): the command strings
/// are quoted for the running host's shell family — bash source off Windows,
/// the Windows console form on it.
const COMMAND_SHELL_WINDOWS: &str = "windows-console";

fn command_shell() -> &'static str {
    if cfg!(windows) {
        COMMAND_SHELL_WINDOWS
    } else {
        COMMAND_SHELL
    }
}

pub(crate) fn render_agent_workflow_json(
    manifest: &AgentWorkflowManifest,
) -> Result<String, String> {
    let value = json!({
        "schema_version": AGENT_WORKFLOW_SCHEMA_VERSION,
        "tool": "ripr",
        "status": "ready",
        "command_shell": command_shell(),
        "root": manifest.root,
        "mode": manifest.mode,
        "out_dir": manifest.out_dir,
        "seam": seam_json(&manifest.seam),
        "outputs": {
            "workflow_manifest": manifest.outputs.workflow_manifest,
            "commands_markdown": manifest.outputs.commands_markdown,
            "agent_brief": manifest.outputs.agent_brief,
        },
        "artifacts": manifest.artifacts.iter().map(artifact_json).collect::<Vec<_>>(),
        "commands": manifest
            .commands
            .iter()
            .map(command_json)
            .collect::<Result<Vec<_>, _>>()?,
        "missing_inputs": manifest
            .missing_inputs
            .iter()
            .map(command_json)
            .collect::<Result<Vec<_>, _>>()?,
        "next_command": manifest
            .missing_inputs
            .first()
            .map(command_json)
            .transpose()?,
        "boundaries": {
            "source_edits": false,
            "generated_tests": false,
            "runtime_mutation_execution": false,
            "llm_api_calls": false,
            "ci_blocking": false,
        },
    });
    super::json::render_pretty_with_newline(&value, "agent workflow")
}

pub(crate) fn render_agent_workflow_commands_md(manifest: &AgentWorkflowManifest) -> String {
    markdown::render_commands_document(manifest)
}

fn seam_json(seam: &AgentWorkflowSeam) -> Value {
    json!({
        "seam_id": seam.seam_id,
        "file": seam.file,
        "line": seam.line,
        "seam_kind": seam.seam_kind,
        "grip_class": seam.grip_class,
        "why": seam.why,
        "missing_discriminator": seam.missing_discriminator,
        "assertion_shape": seam.assertion_shape,
        "recommended_test_file": seam.recommended_test_file,
        "recommended_test_name": seam.recommended_test_name,
        "related_test_to_imitate": seam.related_test_to_imitate,
    })
}

fn artifact_json(artifact: &AgentWorkflowArtifact) -> Value {
    json!({
        "name": artifact.name,
        "label": artifact.label,
        "path": artifact.path,
        "required": artifact.required,
        "state": artifact.state.as_str(),
    })
}

fn command_json(command: &AgentWorkflowCommand) -> Result<Value, String> {
    // FIX #1617: the typed spec rides alongside the display where a producer
    // owns one; legacy-string-only steps simply omit the key. Serialization
    // failures propagate (round-1 review) instead of emitting a non-spec
    // placeholder while the workflow claims ready.
    let mut value = json!({
        "step": command.step,
        "artifact": command.artifact,
        "purpose": command.purpose,
        "command": command.command,
    });
    if let Some(spec) = &command.command_spec {
        let serialized = serde_json::to_value(spec)
            .map_err(|error| format!("serialize command spec for `{}`: {error}", command.step))?;
        value["command_spec"] = serialized;
    }
    Ok(value)
}

fn command_label(step: &str) -> String {
    step.replace('_', " ")
}

mod markdown {
    use super::{
        AgentWorkflowManifest, POWERSHELL_UNAVAILABLE_DISCLOSURE, PowershellForm, command_label,
        powershell_form,
    };

    pub(super) fn render_commands_document(manifest: &AgentWorkflowManifest) -> String {
        let mut lines = Vec::new();
        push_header(&mut lines);
        push_seam_section(&mut lines, manifest);
        push_commands_section(&mut lines, manifest);
        push_missing_inputs_section(&mut lines, manifest);
        push_boundaries_section(&mut lines);
        // One entry is one Markdown line: a repository path cannot start another.
        let lines: Vec<String> = lines
            .iter()
            .map(|line| crate::output::path::prose_path_text(line))
            .collect();
        lines.join("\n")
    }

    fn push_header(lines: &mut Vec<String>) {
        lines.push("# RIPR Agent Workflow".to_string());
        lines.push(String::new());
        lines.push("This workflow packet is advisory and source-edit-free. It gives a human or agent the static context and commands for one focused test loop.".to_string());
        lines.push(String::new());
        // Host-aware shell claim (#7729): the commands are quoted for the
        // running host's shell family, so the header names the shells the
        // printed forms actually parse in.
        if cfg!(windows) {
            lines.push("Each step includes command forms for the Windows console and, where supported, PowerShell forms; unavailable variants are disclosed. The command form uses double-quote quoting and `>` redirection, which cmd.exe, PowerShell, and Git Bash all honor for spaced paths; a value carrying `$` or backtick keeps the single-quote form instead (both Git Bash and PowerShell expand it inside double quotes), and cmd.exe passes those quotes through, so paste that value in Git Bash or PowerShell — the same routing applies to a value carrying `%`, which cmd.exe expands even inside double quotes. An interior `\"` in an argument is kept by cmd.exe and PowerShell but dropped by Git Bash (`\"` cannot occur in a Windows filename). The PowerShell form, where one follows a command, uses the `&` call operator before a quoted program path and a guarded BOM-free UTF-8 write in place of `>`. Values containing control characters keep an explicit bash escape form; paste those in Git Bash or PowerShell. WSL bash is not a drop-in substitute: paths here keep their Windows drive-letter prefix, which WSL resolves as a relative path, so running them there requires rewriting each path under `/mnt/` and having ripr available inside WSL.".to_string());
        } else {
            lines.push("Each step includes Bash command forms and, where supported, PowerShell forms; unavailable variants are disclosed. The Bash form uses POSIX single-quote quoting and `>` redirection; the PowerShell form uses PowerShell's doubled-quote equivalent, the `&` call operator before a quoted program path, and a guarded BOM-free UTF-8 write in place of `>`. cmd.exe is not supported. On Windows, use either Git Bash or PowerShell. WSL bash is not a drop-in substitute: paths here keep their Windows drive-letter prefix, which WSL resolves as a relative path, so running them there requires rewriting each path under `/mnt/` and having ripr available inside WSL.".to_string());
        }
        lines.push(String::new());
    }

    fn push_seam_section(lines: &mut Vec<String>, manifest: &AgentWorkflowManifest) {
        lines.push("## Seam".to_string());
        lines.push(String::new());
        lines.push(format!("- Seam ID: `{}`", manifest.seam.seam_id));
        if let (Some(file), Some(line)) = (&manifest.seam.file, manifest.seam.line) {
            lines.push(format!("- Location: `{file}:{line}`"));
        }
        if let Some(kind) = &manifest.seam.seam_kind {
            lines.push(format!("- Kind: `{kind}`"));
        }
        if let Some(class) = &manifest.seam.grip_class {
            lines.push(format!("- Grip class: `{class}`"));
        }
        if let Some(why) = &manifest.seam.why {
            lines.push(format!("- Why now: {why}"));
        }
        if let Some(discriminator) = &manifest.seam.missing_discriminator {
            lines.push(format!("- Missing discriminator: `{discriminator}`"));
        }
        if let Some(assertion) = &manifest.seam.assertion_shape {
            lines.push(format!("- Assertion shape: `{assertion}`"));
            if let Some(note) =
                crate::output::placeholder_assertion::fill_in_note_line("  ", assertion)
            {
                lines.push(note);
            } else if let Some(note) = &manifest.seam.assertion_note {
                lines.push(format!("  ({note})"));
            }
        }
        if let Some(file) = &manifest.seam.recommended_test_file {
            lines.push(format!("- Recommended test file: `{file}`"));
        }
        if let Some(test) = &manifest.seam.related_test_to_imitate {
            let form_only = if manifest.seam.imitate_form_only {
                format!(
                    " ({})",
                    crate::output::agent_seam_packets::IMITATE_FORM_ONLY_NOTE
                )
            } else {
                String::new()
            };
            lines.push(format!("- Imitate: `{test}`{form_only}"));
        }
        lines.push(String::new());
    }

    fn push_commands_section(lines: &mut Vec<String>, manifest: &AgentWorkflowManifest) {
        lines.push("## Commands".to_string());
        lines.push(String::new());
        for command in &manifest.commands {
            lines.push(format!("### {}", command_label(&command.step)));
            lines.push(String::new());
            lines.push(command.purpose.clone());
            lines.push(String::new());
            lines.push("```bash".to_string());
            lines.push(command.command.clone());
            lines.push("```".to_string());
            lines.push(String::new());
            match powershell_form(&command.command) {
                PowershellForm::Translated(line) => {
                    lines.push("```powershell".to_string());
                    lines.push(line);
                    lines.push("```".to_string());
                    lines.push(String::new());
                }
                PowershellForm::SameAsBash => {}
                PowershellForm::Unavailable => {
                    lines.push(format!("{POWERSHELL_UNAVAILABLE_DISCLOSURE}."));
                    lines.push(String::new());
                }
            }
        }
    }

    fn push_missing_inputs_section(lines: &mut Vec<String>, manifest: &AgentWorkflowManifest) {
        lines.push("## Missing Inputs".to_string());
        lines.push(String::new());
        if manifest.missing_inputs.is_empty() {
            lines.push("All workflow command artifacts are present.".to_string());
        } else {
            // The before phase and the reader's own steps add these files
            // after this document is written, so the list is dated.
            lines.push(
                "Not present when this file was written; check before you run a step again."
                    .to_string(),
            );
            lines.push(String::new());
            for command in &manifest.missing_inputs {
                // The step's section above already carries both shell forms of
                // this command, so name the step instead of repeating them
                // (#20589).
                if manifest
                    .commands
                    .iter()
                    .any(|step| step.step == command.step && step.command == command.command)
                {
                    lines.push(format!(
                        "- `{}`: run the \"{}\" step above",
                        command.artifact,
                        command_label(&command.step)
                    ));
                    continue;
                }
                lines.push(format!(
                    "- `{}` is missing; run `{}`",
                    command.artifact, command.command
                ));
                if let Some(form) =
                    crate::output::markdown::powershell_text_variant(&command.command)
                {
                    lines.push(format!("  (PowerShell) `{form}`"));
                }
            }
        }
        lines.push(String::new());
    }

    fn push_boundaries_section(lines: &mut Vec<String>) {
        lines.push("## Boundaries".to_string());
        lines.push(String::new());
        lines.push("- Does not edit source files.".to_string());
        lines.push("- Does not generate tests.".to_string());
        lines.push("- Does not run mutation testing.".to_string());
        lines.push("- Does not call an LLM API.".to_string());
        lines.push("- Does not configure CI blocking.".to_string());
        lines.push(String::new());
    }
}

#[cfg(test)]
mod tests;
