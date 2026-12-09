#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::{AgentStartWritten, agent_start_prose_lines, render_agent_start_json};
use std::path::PathBuf;

fn written(next_command: Option<String>) -> AgentStartWritten {
    AgentStartWritten {
        paths: vec![
            PathBuf::from("target/ripr/workflow/workflow.json"),
            PathBuf::from("target/ripr/workflow/commands.md"),
            PathBuf::from("target/ripr/workflow/agent-brief.json"),
        ],
        next_command,
    }
}

#[test]
fn agent_start_json_carries_workflow_paths_and_next_command() -> Result<(), String> {
    let rendered = render_agent_start_json(&written(Some(
        "ripr check --root . --format json > target/ripr/workflow/before.repo-exposure.json"
            .to_string(),
    )))?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("agent start JSON must parse: {err}"))?;
    assert_eq!(value["schema_version"], "0.1");
    assert_eq!(value["kind"], "agent_start");
    assert_eq!(
        value["workflow"]["workflow_manifest"],
        "target/ripr/workflow/workflow.json"
    );
    assert_eq!(
        value["workflow"]["commands_markdown"],
        "target/ripr/workflow/commands.md"
    );
    assert_eq!(
        value["workflow"]["agent_brief"],
        "target/ripr/workflow/agent-brief.json"
    );
    assert_eq!(
        value["next_command"],
        "ripr check --root . --format json > target/ripr/workflow/before.repo-exposure.json"
    );
    Ok(())
}

#[test]
fn agent_start_json_next_command_is_null_when_every_input_is_present() -> Result<(), String> {
    let rendered = render_agent_start_json(&written(None))?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("agent start JSON must parse: {err}"))?;
    assert_eq!(value["next_command"], serde_json::Value::Null);
    assert!(value["workflow"]["agent_brief"].is_string());
    Ok(())
}

#[test]
fn agent_start_prose_default_names_every_written_path() {
    let lines = agent_start_prose_lines(&written(Some("ripr pilot --root .".to_string())));
    assert_eq!(
        lines,
        vec![
            "Wrote target/ripr/workflow/workflow.json".to_string(),
            "Wrote target/ripr/workflow/commands.md".to_string(),
            "Wrote target/ripr/workflow/agent-brief.json".to_string(),
            "Next: ripr pilot --root .".to_string(),
        ]
    );
    let without_next = agent_start_prose_lines(&written(None));
    assert_eq!(without_next.len(), 3);
    assert!(!without_next.iter().any(|line| line.starts_with("Next:")));
}
