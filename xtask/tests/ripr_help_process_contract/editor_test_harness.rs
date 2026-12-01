//! Native transport controls and the producer/editor scheduling contract.

#[cfg(target_os = "linux")]
use super::ripr_help;

use yaml_rust2::{Yaml, YamlLoader};

const ROUTED: &str = include_str!("../../../.github/workflows/routed-rust.yml");
const SHARDS: &str = include_str!("../../../.github/workflows/rust-test-shards.yml");
const EDITOR: &str = include_str!("../../../.github/workflows/vscode-e2e.yml");
const CI: &str = include_str!("../../../.github/workflows/ci.yml");
const SELECTED: &str =
    "inputs.retain-editor-test-harness && github.event_name == 'merge_group' && matrix.shard == 1";
const PRODUCER_SELECTION: &str = concat!(
    "${{ github.event_name == 'merge_group'",
    " && needs.vscode-select.outputs.selected == 'true' }}",
);
const CONSUMER_SELECTION: &str = concat!(
    "${{ !cancelled() && needs.vscode-select.result == 'success'",
    " && needs.vscode-select.outputs.selected == 'true'",
    " && needs.rust-github-tests.result == 'success' }}",
);
const ARTIFACT_SELECTION: &str = concat!(
    "${{ github.event_name == 'merge_group'",
    " && 'ripr-rust-small-github-editor-harness' || '' }}",
);
const RECEIVE: &str = concat!(
    "python3 -I tools/ci/editor-test-harness.py receive",
    " --prefix \"$EDITOR_ARTIFACT_PREFIX\"",
);

#[cfg(target_os = "linux")]
#[test]
fn native_editor_harness_refuses_foreign_or_incomplete_transport() -> Result<(), String> {
    use std::process::Command;

    let root = ripr_help::workspace();
    let mut command = Command::new("python3");
    command
        .arg("-B")
        .arg(root.join("tools/ci/test_editor_test_harness.py"))
        .current_dir(&root)
        .env("EDITOR_TEST_CARGO", env!("CARGO"))
        .env("RUSTUP_AUTO_INSTALL", "0");
    let output = ripr_help::require_success(
        ripr_help::run(command)?,
        "native editor test-harness transport controls",
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Ran 12 tests in"), "{stderr}");
    assert!(stderr.contains("\nOK\n"), "{stderr}");
    Ok(())
}

fn document(source: &str) -> Option<Yaml> {
    let mut documents = YamlLoader::load_from_str(source).ok()?;
    if documents.len() != 1 {
        return None;
    }
    documents.pop()
}

fn strings(value: &Yaml) -> Option<Vec<&str>> {
    value.as_vec()?.iter().map(Yaml::as_str).collect()
}

fn step<'a>(steps: &'a [Yaml], key: &str, value: &str) -> Option<(usize, &'a Yaml)> {
    let mut matching = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| step[key].as_str() == Some(value));
    let found = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(found)
}

fn handoff_contract(routed: &str, shards: &str, editor: &str, ci: &str) -> Option<()> {
    let routed = document(routed)?;
    let shards = document(shards)?;
    let editor = document(editor)?;
    let ci = document(ci)?;
    let producer = &routed["jobs"]["rust-github-tests"];
    let consumer = &routed["jobs"]["vscode-e2e"];
    if strings(&producer["needs"])? != ["admission", "detect-docs-only", "vscode-select"]
        || producer["with"]["retain-editor-test-harness"].as_str() != Some(PRODUCER_SELECTION)
        || strings(&consumer["needs"])? != ["vscode-select", "rust-github-tests"]
        || consumer["if"].as_str() != Some(CONSUMER_SELECTION)
        || consumer["with"]["editor-harness-artifact"].as_str() != Some(ARTIFACT_SELECTION)
        || consumer["permissions"]["contents"].as_str() != Some("read")
        || consumer["permissions"]["actions"].as_str() != Some("read")
        || consumer["permissions"].as_hash()?.len() != 2
        || editor["permissions"] != Yaml::BadValue
        || ci["jobs"]["vscode"]["permissions"]["contents"].as_str() != Some("read")
        || ci["jobs"]["vscode"]["permissions"].as_hash()?.len() != 1
    {
        return None;
    }
    let input = &shards["on"]["workflow_call"]["inputs"]["retain-editor-test-harness"];
    let artifact = &editor["on"]["workflow_call"]["inputs"]["editor-harness-artifact"];
    if input["type"].as_str() != Some("boolean")
        || input["default"].as_bool() != Some(false)
        || artifact["type"].as_str() != Some("string")
        || artifact["default"].as_str() != Some("")
    {
        return None;
    }
    let steps = shards["jobs"]["rust-test-shard"]["steps"].as_vec()?;
    let (bind, bind_step) = step(
        steps,
        "name",
        "Bind source inputs for the selected editor test harness",
    )?;
    let (build, _) = step(steps, "id", "dependency-build")?;
    let (retain, retain_step) = step(steps, "id", "editor-test-harness")?;
    let (upload, upload_step) = step(steps, "name", "Upload the native editor test harness")?;
    let (tests, _) = step(steps, "id", "rust-test-shard")?;
    if !(bind < build && build < retain && retain < upload && upload < tests)
        || bind_step["if"].as_str() != Some(SELECTED)
        || retain_step["if"].as_str() != Some(SELECTED)
        || upload_step["if"].as_str() != Some(SELECTED)
        || bind_step["continue-on-error"] != Yaml::BadValue
        || retain_step["continue-on-error"] != Yaml::BadValue
        || upload_step["continue-on-error"] != Yaml::BadValue
        || bind_step["run"].as_str()
            != Some("python3 -I tools/ci/editor-test-harness.py prepare")
        || retain_step["run"].as_str()
            != Some("python3 -I tools/ci/editor-test-harness.py freeze")
        || upload_step["uses"].as_str()
            != Some("actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9")
        || upload_step["with"]["name"].as_str()
            != Some("${{ inputs.artifact-name }}-editor-harness-xtask-${{ github.run_attempt }}")
        || upload_step["with"]["path"].as_str()
            != Some("${{ steps.editor-test-harness.outputs.path }}")
        || upload_step["with"]["if-no-files-found"].as_str() != Some("error")
    {
        return None;
    }
    let job = &editor["jobs"]["vscode"];
    let steps = job["steps"].as_vec()?;
    let (setup, _) = step(steps, "run", "xvfb-run -a npm run setup:verify-editor")?;
    let (receive, receive_step) =
        step(steps, "name", "Receive the current native editor test harness")?;
    let (compile, _) = step(steps, "run", "npm run compile")?;
    let (package, _) = step(steps, "run", "npm run package")?;
    let (tests, _) = step(steps, "run", "xvfb-run -a npm run test:e2e")?;
    if !(setup < receive && receive < compile && compile < package && package < tests)
        || job["env"]["GH_TOKEN"] != Yaml::BadValue
        || job["env"]["CARGO_PROFILE_DEV_DEBUG"].as_str() != Some("0")
        || receive_step["if"].as_str() != Some("inputs.editor-harness-artifact != ''")
        || receive_step["continue-on-error"] != Yaml::BadValue
        || receive_step["env"]["GH_TOKEN"].as_str() != Some("${{ github.token }}")
        || receive_step["env"]["EDITOR_ARTIFACT_PREFIX"].as_str()
            != Some("${{ inputs.editor-harness-artifact }}")
        || receive_step["working-directory"].as_str() != Some("${{ github.workspace }}")
        || receive_step["run"].as_str() != Some(RECEIVE)
    {
        return None;
    }
    Some(())
}

#[test]
fn native_editor_handoff_requires_completed_producer_and_preserves_other_routes() {
    assert!(handoff_contract(ROUTED, SHARDS, EDITOR, CI).is_some());
    for changed in [
        ROUTED.replace(
            "needs: [vscode-select, rust-github-tests]",
            "needs: [vscode-select]",
        ),
        ROUTED.replace("needs.rust-github-tests.result == 'success'", "true"),
        ROUTED.replace("actions: read", "actions: write"),
        ROUTED.replace(
            "retain-editor-test-harness: ${{",
            "retain-editor-test-harness: false # ${{",
        ),
    ] {
        assert_ne!(changed, ROUTED);
        assert!(handoff_contract(&changed, SHARDS, EDITOR, CI).is_none());
    }
    for changed in [
        SHARDS.replace(SELECTED, "matrix.shard == 1"),
        SHARDS.replace(
            "run: python3 -I tools/ci/editor-test-harness.py freeze",
            concat!(
                "continue-on-error: true\n",
                "        run: python3 -I tools/ci/editor-test-harness.py freeze",
            ),
        ),
        SHARDS.replace("id: editor-test-harness", "id: wrong-editor-test-harness"),
        SHARDS.replace(
            "-editor-harness-xtask-${{ github.run_attempt }}",
            "-editor-harness-xtask-1",
        ),
    ] {
        assert_ne!(changed, SHARDS);
        assert!(handoff_contract(ROUTED, &changed, EDITOR, CI).is_none());
    }
    for changed in [
        EDITOR.replace("inputs.editor-harness-artifact != ''", "true"),
        EDITOR.replace("receive --prefix", "run --prefix"),
        EDITOR.replace("run: npm run compile", "run: true"),
        EDITOR.replace("run: npm run package", "run: true"),
        EDITOR.replace("run: xvfb-run -a npm run test:e2e", "run: true"),
        EDITOR.replace(
            "jobs:\n",
            "permissions:\n  contents: read\n  actions: write\n\njobs:\n",
        ),
    ] {
        assert_ne!(changed, EDITOR);
        assert!(handoff_contract(ROUTED, SHARDS, &changed, CI).is_none());
    }
    let changed = CI.replace(
        "    permissions:\n      contents: read\n    with:\n      ref:",
        "    permissions:\n      contents: read\n      actions: read\n    with:\n      ref:",
    );
    assert_ne!(changed, CI);
    assert!(handoff_contract(ROUTED, SHARDS, EDITOR, &changed).is_none());
}
