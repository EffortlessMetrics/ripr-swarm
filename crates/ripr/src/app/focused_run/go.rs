//! A native Go result is a caller's claim about one previously selected test.
//! The staged agent packet supplies the selection. The result may only repeat it.
use super::{FOCUSED_RUN_INPUT_KIND, FOCUSED_RUN_RECORD_KIND, FocusedRunRecord, FocusedRunScope};
use crate::{
    analysis::{
        go_command::{
            GoCommandRequest, GoTestFocus, GoTestRetrieval, focused_edit, focused_test_command,
        },
        go_package::selection::Workspace,
    },
    app::repair_attempt::{self, RepairAttemptId},
    config,
    domain::CommandSpec,
    edit_cage::inline_test_region::digest_bytes,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

mod events;

pub(crate) const MAX_INPUT: u64 = 16 * 1024 * 1024;

pub(crate) struct Attempt<'a> {
    root: &'a Path,
    before: Before,
}

pub(crate) const FOCUS_ROLE: &str = "go_test_focus";

// The packet selects an occurrence in the original file. Publication derives
// the command and project identity independently from the staged baseline.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    test_start: usize,
    call_start: Option<usize>,
    context: String,
    root_workspace: bool,
    toolchain: String,
}

impl Selection {
    fn request<'a>(
        &self,
        file: &'a str,
        source: &'a str,
        config: &'a config::RiprConfig,
    ) -> Result<GoCommandRequest<'a>, String> {
        let context = config
            .languages
            .go
            .contexts()
            .iter()
            .find(|context| context.identity() == self.context)
            .ok_or("the prepared Go build context is unavailable")?;
        let test = self.test_start;
        Ok(GoCommandRequest {
            file,
            observed: source.as_bytes(),
            context,
            workspace: if self.root_workspace {
                Workspace::RootFile
            } else {
                Workspace::Off
            },
            focus: match self.call_start {
                Some(call) => GoTestFocus::Subtest { test, call },
                None => GoTestFocus::Test(test),
            },
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Before {
    attempt_id: String,
    head: String,
    test_file: String,
    command_id: String,
    config_hash: String,
    selection: Selection,
}

pub(crate) fn prepare(
    root: &Path,
    manifest: &repair_attempt::RepairAttemptManifest,
    baseline: &crate::edit_cage::AttemptBaseline,
) -> Result<Option<Vec<u8>>, String> {
    let file = baseline.policy().selected_target.path();
    let packet = repair_attempt::find_manifest_artifact_by_role(manifest, "agent_packet")
        .ok_or("missing retained Go repair packet")?;
    let bytes =
        repair_attempt::read_attempt_artifact_bytes_with_limit(root, manifest, packet, MAX_INPUT)?;
    let document = serde_json::from_slice(&bytes).map_err(|_| "invalid retained agent packet")?;
    let selected = repair_attempt::selected_packet(&document, &manifest.seam_id)?;
    let Some(value) = selected.get(FOCUS_ROLE) else {
        return Ok(None);
    };
    if baseline.is_ambiguous() || baseline.root() != root {
        return Err("cannot prepare a Go test from an ambiguous or foreign baseline".into());
    }
    let selection =
        Selection::deserialize(value).map_err(|_| "invalid Go test selection in agent packet")?;
    let original = super::edit_coverage::baseline_source(root, baseline, file)
        .ok_or("cannot recover the selected Go test at attempt start")?;
    let config = config::load_for_root(root)?;
    let issued = focused_test_command(root, selection.request(file, &original, &config)?)
        .map_err(|reason| format!("cannot prepare the selected Go test ({reason:?})"))?;
    if issued.retrieval != GoTestRetrieval::Exact {
        return Err("Go focused results require an exact selection. Select an established parent explicitly for parent-level evidence".into());
    }
    check_toolchain(&selection.toolchain, &issued)?;
    let before = Before {
        attempt_id: manifest.repair_attempt_id.as_str().to_owned(),
        head: manifest.repository_head.clone(),
        test_file: file.to_owned(),
        command_id: issued.command.command_id,
        config_hash: config::check_artifact_config_identity_hash(&config),
        selection,
    };
    serde_json::to_vec(&before)
        .map(Some)
        .map_err(|e| format!("encode Go test selection: {e}"))
}

impl<'a> Attempt<'a> {
    pub(crate) fn load(
        root: &'a Path,
        store: Option<&Path>,
        id: &RepairAttemptId,
    ) -> Result<Self, String> {
        let manifest = repair_attempt::load_repair_attempt_manifest_from(root, store, id)?;
        let artifact = repair_attempt::find_manifest_artifact_by_role(&manifest, FOCUS_ROLE)
            .ok_or("the attempt has no prepared Go test selection")?;
        let bytes = repair_attempt::read_attempt_artifact_bytes_with_limit(
            root, &manifest, artifact, MAX_INPUT,
        )?;
        let before: Before =
            serde_json::from_slice(&bytes).map_err(|_| "invalid retained Go test selection")?;
        if before.attempt_id != id.as_str() || before.head != manifest.repository_head {
            return Err(
                "Go test selection does not belong to this attempt and starting HEAD".into(),
            );
        }
        Ok(Self { root, before })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    schema_version: String,
    kind: String,
    attempt_id: String,
    head: String,
    test_file: String,
    go: Evidence,
    events_jsonl: String,
    stderr: String,
    exit_code: i32,
    cached: bool,
    timed_out: bool,
}

// Keep the full validated route and byte identities in the normalized claim.
// A retry with other evidence cannot substitute a matching pass count.
#[derive(Deserialize, Serialize, Clone, Debug, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    language: String,
    runner: String,
    before_command_id: String,
    module: String,
    package: String,
    source_package: String,
    context: String,
    toolchain: String,
    command: CommandSpec,
    source_sha256: String,
    events_sha256: String,
    stderr_sha256: String,
}

pub(super) fn validate(
    raw: &[u8],
    scope: &FocusedRunScope<'_>,
) -> Result<FocusedRunRecord, String> {
    let attempt = scope
        .go
        .as_ref()
        .ok_or("missing prepared Go test selection")?;
    let before = &attempt.before;
    let original = scope
        .baseline_source
        .ok_or("cannot recover the exact Go test baseline")?;
    if raw.len() as u64 > MAX_INPUT || scope.inline_module.is_some() {
        return Err("oversized Go result or invalid inline target".into());
    }
    let input: Input =
        serde_json::from_slice(raw).map_err(|_| "invalid Go focused test result envelope")?;
    let evidence = input.go;
    if input.schema_version != super::GO_RUN_SCHEMA_VERSION
        || input.kind != FOCUSED_RUN_INPUT_KIND
        || evidence.language != "go"
        || evidence.runner != "go_test_json"
        || input.attempt_id != scope.attempt_id
        || input.head != scope.head
        || input.test_file != scope.file
        || before.test_file != scope.file
        || before.attempt_id != scope.attempt_id
        || before.command_id != evidence.before_command_id
    {
        return Err(
            "Go result must match the prepared attempt, current HEAD, test file and command".into(),
        );
    }
    if input.exit_code != 0 || input.timed_out || input.cached || input.stderr.len() > 64 * 1024 {
        return Err("expected a fresh, successful Go test run with bounded stderr".into());
    }
    if evidence.source_sha256 != digest_bytes(scope.file_source.as_bytes())
        || evidence.events_sha256 != digest_bytes(input.events_jsonl.as_bytes())
        || evidence.stderr_sha256 != digest_bytes(input.stderr.as_bytes())
    {
        return Err("Go test source, event or stderr digest mismatch".into());
    }
    let config = config::load_for_root(attempt.root)?;
    if config::check_artifact_config_identity_hash(&config) != before.config_hash
        || evidence.context != before.selection.context
        || evidence.toolchain != before.selection.toolchain
    {
        return Err("Go configuration, build context or toolchain has changed".into());
    }
    let request = before.selection.request(scope.file, original, &config)?;
    let edit = focused_edit(attempt.root, request, &before.command_id, scope.file_source).map_err(
        |reason| format!("cannot establish the edited Go test and exact route ({reason:?})"),
    )?;
    let current = edit.current;
    if current.command != evidence.command
        || edit.module != evidence.module
        || edit.package != evidence.package
        || edit.source_package != evidence.source_package
    {
        return Err("Go test command or package does not match the edited selection".into());
    }
    let selected = current.components.join("/");
    events::validate(&input.events_jsonl, &edit.package, &selected)?;
    Ok(FocusedRunRecord {
        schema_version: super::GO_RUN_SCHEMA_VERSION,
        kind: FOCUSED_RUN_RECORD_KIND,
        attempt_id: input.attempt_id,
        head: input.head,
        file: input.test_file,
        module: None,
        ran_tests: vec![selected],
        passed: 1,
        failed: 0,
        uncounted_ran: 0,
        edited_test: super::edit_coverage::EditedTestCoverage::Covered.as_str(),
        go: Some(evidence),
        claim: "caller-supplied Go test events validated against the prepared occurrence, edited source and native command. ripr did not run or observe the tests",
    })
}

fn version(value: &str) -> Option<(u32, u32, u32)> {
    if !crate::analysis::go_package::release_version(value) {
        return None;
    }
    let mut parts = value.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    (major == 1).then_some((major, minor, patch))
}

fn check_toolchain(
    toolchain: &str,
    current: &crate::analysis::go_command::FocusedTestCommand,
) -> Result<(), String> {
    let release = toolchain
        .strip_prefix("go")
        .and_then(version)
        .ok_or("unrecognized Go toolchain release")?;
    for minimum in [
        current.module_go_version.as_deref(),
        current.workspace_go_version.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if version(minimum).is_none_or(|required| release < required) {
            return Err(
                "Go toolchain is older than the selected module or workspace requires".into(),
            );
        }
    }
    Ok(())
}
