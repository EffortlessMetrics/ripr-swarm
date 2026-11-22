use super::super::rust_index::{RustIndex, find_owner_function};
use crate::domain::ProbeFamily;
use std::path::Path;

/// Commands whose bounded adapter shape is understood by the static analyzer.
/// Keep this list deliberately small: an unknown or dynamic command must stay
/// on the ordinary exposure path until a fixture-backed boundary is added.
const ALLOWED_COMMANDS: &[&str] = &["curl"];

/// Classify a changed line as an observable outbound effect only when the
/// owning function is a bounded, literal-command adapter.
///
/// This is intentionally deny-by-default. The owner must contain exactly one
/// literal allowlisted command, argument construction, a timeout bound, and
/// captured process output. Shell dispatch, dynamic command names, and missing
/// bounds do not qualify.
pub(super) fn bounded_subprocess_family(
    index: &RustIndex,
    path: &Path,
    line: usize,
    changed_text: &str,
) -> Option<ProbeFamily> {
    if !looks_like_subprocess_builder_line(changed_text) {
        return None;
    }

    let owner = find_owner_function(index, path, line)?;
    let body: &str = owner.body.as_ref();
    let invocation = body.split("Command::new(").collect::<Vec<_>>();
    if invocation.len() != 2 {
        return None;
    }

    let command = invocation[1].trim_start().strip_prefix('"')?;
    let command = command.split_once('"')?.0;
    if !ALLOWED_COMMANDS.contains(&command) {
        return None;
    }

    let has_arguments = body.contains(".arg(") || body.contains(".args(");
    let has_timeout =
        body.contains("--max-time") || body.contains("timeout_sec") || body.contains(".timeout(");
    let captures_output = body.contains(".output(")
        || body.contains(".status(")
        || (body.contains(".spawn(") && body.contains("wait_for_child_output_files"));
    let cleans_up_receipts =
        body.contains("remove_output_files(") && body.contains(".kill(") && body.contains(".wait(");
    let handles_errors =
        body.contains("is_err()") || body.contains("if let Err") || body.contains("return Err(");
    let invokes_shell = ["sh -c", "bash -c", "cmd /c", "\"-c\"", ".shell("]
        .iter()
        .any(|marker| body.contains(marker));

    (has_arguments
        && has_timeout
        && captures_output
        && cleans_up_receipts
        && handles_errors
        && !invokes_shell)
        .then_some(ProbeFamily::SideEffect)
}

fn looks_like_subprocess_builder_line(text: &str) -> bool {
    [
        "Command::new(",
        ".arg(",
        ".args(",
        ".output(",
        ".status(",
        ".spawn(",
        "--max-time",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::analysis::facts::OwnedRustIndex;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    const ADAPTER_PATH: &str = "src/adapter.rs";

    const BOUNDED_ADAPTER: &str = r#"pub fn send(timeout_sec: u64) -> Result<(), String> {
    let mut command = ProcessCommand::new("curl");
    command.arg("--max-time").arg(timeout_sec.to_string());
    let mut child = command.spawn()?;
    if write_config_result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        remove_output_files(&stdout_path, &stderr_path);
        return Err(error);
    }
    let output = wait_for_child_output_files(child, &stdout_path, &stderr_path, timeout_sec)?;
    if output.status.success() { receipt_written = true; }
    remove_output_files(&stdout_path, &stderr_path);
    Ok(())
}
"#;

    fn index_of(source: &str) -> Result<RustIndex, String> {
        let path = PathBuf::from(ADAPTER_PATH);
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
        Ok(RustIndex::from_owned(OwnedRustIndex {
            functions: facts.functions.clone(),
            tests: facts.tests.clone(),
            files: BTreeMap::from([(path, facts)]),
            ..Default::default()
        }))
    }

    #[test]
    fn bounded_literal_curl_adapter_is_an_observable_effect() -> Result<(), String> {
        let index = index_of(BOUNDED_ADAPTER)?;

        assert_eq!(
            bounded_subprocess_family(
                &index,
                Path::new(ADAPTER_PATH),
                3,
                "command.arg(\"--max-time\");"
            ),
            Some(ProbeFamily::SideEffect)
        );
        Ok(())
    }

    #[test]
    fn dynamic_or_shell_commands_remain_unclassified() -> Result<(), String> {
        // Each variant differs from the admitted adapter in one refused way:
        // a dynamic command name, a shell-style `-c` argument, a second
        // command, or no timeout bound.
        for (label, source) in [
            (
                "dynamic command name",
                BOUNDED_ADAPTER.replace(
                    "ProcessCommand::new(\"curl\")",
                    "ProcessCommand::new(command_name)",
                ),
            ),
            (
                "command outside the allowlist",
                BOUNDED_ADAPTER.replace(
                    "ProcessCommand::new(\"curl\")",
                    "ProcessCommand::new(\"wget\")",
                ),
            ),
            (
                "shell-style -c argument",
                BOUNDED_ADAPTER.replace(
                    "command.arg(\"--max-time\")",
                    "command.arg(\"-c\").arg(script).arg(\"--max-time\")",
                ),
            ),
            (
                "no timeout bound",
                BOUNDED_ADAPTER
                    .replace(
                        "command.arg(\"--max-time\").arg(timeout_sec.to_string());",
                        "command.arg(url);",
                    )
                    .replace("timeout_sec", "limit"),
            ),
            (
                "no receipt cleanup",
                BOUNDED_ADAPTER.replace("remove_output_files(", "keep_output_files("),
            ),
        ] {
            let index = index_of(&source)?;
            assert_eq!(
                bounded_subprocess_family(&index, Path::new(ADAPTER_PATH), 3, "command.arg(url);"),
                None,
                "unsafe or unbounded adapter was classified as bounded: {label}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_line_that_builds_no_subprocess_is_left_to_the_ordinary_path() -> Result<(), String> {
        let index = index_of(BOUNDED_ADAPTER)?;
        assert_eq!(
            bounded_subprocess_family(
                &index,
                Path::new(ADAPTER_PATH),
                12,
                "if output.status.success() { receipt_written = true; }"
            ),
            None
        );
        Ok(())
    }

    #[test]
    fn probes_for_file_emits_side_effect_for_bounded_adapter_line() -> Result<(), String> {
        let index = index_of(BOUNDED_ADAPTER)?;
        let changed = ChangedFile {
            path: PathBuf::from(ADAPTER_PATH),
            added_lines: vec![ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "    command.arg(\"--max-time\").arg(timeout_sec.to_string());".to_owned(),
            }],
            removed_lines: Vec::new(),
        };

        let probes = super::super::diff::probes_for_file(Path::new("workspace"), &changed, &index);

        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(probes[0].family, ProbeFamily::SideEffect);
        assert_eq!(probes[0].location.line, 3);
        Ok(())
    }

    #[test]
    fn probes_for_file_keeps_the_ordinary_family_for_a_dynamic_command() -> Result<(), String> {
        let source = BOUNDED_ADAPTER.replace(
            "ProcessCommand::new(\"curl\")",
            "ProcessCommand::new(command_name)",
        );
        let index = index_of(&source)?;
        let changed = ChangedFile {
            path: PathBuf::from(ADAPTER_PATH),
            added_lines: vec![ChangedLine {
                line: 12,
                new_side_line: 12,
                text: "    if output.status.success() { receipt_written = true; }".to_owned(),
            }],
            removed_lines: Vec::new(),
        };
        let bounded_index = index_of(BOUNDED_ADAPTER)?;

        // A line the adapter rule does not select reads the same in both
        // owners, so the rule adds nothing outside its selected lines.
        let dynamic = super::super::diff::probes_for_file(Path::new("workspace"), &changed, &index);
        let bounded =
            super::super::diff::probes_for_file(Path::new("workspace"), &changed, &bounded_index);
        let families = |probes: &[crate::domain::Probe]| {
            probes
                .iter()
                .map(|probe| probe.family.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(families(&dynamic), families(&bounded));
        Ok(())
    }
}
