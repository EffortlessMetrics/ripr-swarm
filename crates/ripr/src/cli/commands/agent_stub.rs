//! `ripr agent stub`: the one-step route from a gap to a runnable test.
//!
//! CLI adapter only. Selection, the guarded write, and the run command live
//! in `crate::app::test_stub`; the stub itself is produced by
//! `crate::analysis::test_stub`. A refusal or an unknown selector is a
//! decision (exit 3); under `--json` the refusal document is on stdout, like `agent card`.

use crate::agent::loop_commands::{bound_root, shell_arg};
use crate::analysis::seams::SeamGripClass;
use crate::analysis::test_stub::TestStubPlacement;
use crate::app::agent_brief::AgentBriefPolicy;
use crate::app::test_stub::{
    AlreadyPresentRevalidation, StubNextRepair, StubPlacementDivergence, TargetLookup,
    TestStubError, TestStubResolution, TestStubSelector, TestTargetRegistration,
    integration_target_lookup, line_of_offset, package_manifest_for,
    package_outside_default_members, resolve_test_stub_replacing, revalidate_already_present_stub,
    run_command, test_target_registration, write_test_stub,
};
use crate::cli::CommandError;
use crate::cli::agent::AgentStubOptions;
use crate::cli::commands_context::{ensure_command_root_noted, write_stdout_refusal_json};
use crate::config::{RiprConfig, load_for_root};
use crate::output::gap_vocabulary::exposure_counterpart;
use crate::terminal_text::single_line;

/// Schema version of the `rust_test_stub` JSON document.
const RUST_TEST_STUB_SCHEMA_VERSION: &str = "0.5";

pub(super) fn run_agent_stub(mut options: AgentStubOptions) -> Result<(), CommandError> {
    // #8767: same implicit root `ripr check` uses; `--root .` opts out.
    // #12417: the repair-lifecycle gate — no project anchored here means no
    // gap to stub, so refuse instead of retaining an unrelated directory.
    let prefix = super::check::resolve_implicit_command_root_refusing(
        &mut options.root,
        options.root_explicit,
    )?;
    if let crate::app::test_stub::TestStubSelector::At { file, .. } = &mut options.selector {
        *file = super::check::bind_member_selector_file(prefix.as_deref(), &options.root, file)?;
    }
    ensure_command_root_noted(&options.root, "agent stub")?;
    let config = load_for_root(&options.root).map_err(CommandError::Failure)?;
    let resolution = match resolve_test_stub_replacing(
        &options.root,
        &config,
        &options.selector,
        options.was.as_deref(),
    ) {
        Ok(resolution) => resolution,
        Err(error) => {
            let (refusal_kind, message, list_selectors) = match error {
                TestStubError::NotFound(message) => ("seam_not_found", message, true),
                TestStubError::Ambiguous { message, .. } => ("selector_ambiguous", message, true),
                TestStubError::UnsupportedLanguage(message) => {
                    ("unsupported_language", message, false)
                }
                TestStubError::Operational(message) => return Err(CommandError::Failure(message)),
            };
            if options.json {
                // EXIT_CODES.md promises the versioned `rust_test_stub`
                // `state: "refused"` envelope under `--json` for every
                // agent-stub refusal, explicitly including "the selector
                // names no reported gap" (#7390). The document keeps the
                // post-resolution refusal's field set, with `null` where
                // seam resolution would have supplied a value; the document
                // goes to stdout and the prose still reaches stderr via
                // `CommandError` after the envelope.
                // No envelope could be produced on render failure, so no
                // machine answer exists: keep the typed operational exit 2.
                let rendered =
                    render_selector_refusal_document(&options.selector, refusal_kind, &message)?;
                // A JSON document, not report text: keep it parseable (#6309).
                write_stdout_refusal_json(rendered).map_err(CommandError::Failure)?;
            }
            // The refusal echoes the typed selector and names files; the
            // printed sentence keeps them on its one line. The JSON document
            // above carries the message as produced.
            let message = crate::terminal_text::prose_path_text(&message);
            let message = if list_selectors {
                let root = shell_arg(&bound_root(&options.root.to_string_lossy()));
                format!(
                    "agent stub: {message}. Run `ripr check --root {root}` to list finding locations or `ripr pilot --root {root}` to list repair IDs."
                )
            } else {
                format!("agent stub: {message}")
            };
            return Err(CommandError::Decision(message));
        }
    };
    // #8990 review X3: `already_present` was read from the placement file
    // before this moment; a concurrent edit can add or remove the stub in
    // between. Re-resolve from current bytes before the write gate trusts
    // the skip: a stub that vanished falls through to the normal guarded
    // write, and a workspace that no longer resolves the seam refuses with
    // the rerun message instead of reporting success from stale bytes.
    let (resolution, at_target) = revalidate_then_gate(&options, resolution, || {
        revalidate_already_present_stub(
            &options.root,
            &config,
            &options.selector,
            options.was.as_deref(),
        )
    })?;
    let mut disclosure = stub_grip_disclosure(&resolution.seam_id, resolution.grip_class, &config);
    // #15278: the inventory judges the whole seam; `ripr check` judges the
    // changed line. When check reads a gap there, the stub is for that gap.
    if resolution.grip_class == Some(SeamGripClass::StronglyGripped) {
        let reading = crate::app::test_stub::check_reading_of_gripped_stub_seam(
            &options.root,
            &config,
            &resolution.seam_id,
        );
        disclose_check_reading(&mut disclosure, &resolution.seam_id, &reading);
    }
    if let Some(note) = &resolution.at_note {
        disclosure.warnings.insert(0, note.clone());
    }
    disclosure
        .warnings
        .extend(old_condition_note(&resolution, options.was.as_deref()));
    disclosure.warnings.extend(resolution.was_scope.clone());
    // #10683: a related test already reaches the boundary and only its
    // assertion is weak. A second skeleton test would not fix that; point at
    // the existing test with `check`'s wording instead.
    // The weak-oracle refusal is evaluated before the stub producer's own
    // refusals: an existing reaching test needs its assertion fixed first.
    let refusal: Option<(&str, &str)> =
        match (&resolution.weak_oracle_guidance, &resolution.outcome) {
            (Some(guidance), _) => Some(("existing_test_weak_oracle", guidance.as_str())),
            (None, Err(refusal)) => Some((refusal.as_str(), refusal.reason())),
            (None, Ok(_)) => None,
        };
    if let Some((kind, reason)) = refusal {
        if options.json {
            let mut document = serde_json::json!({
                "schema_version": RUST_TEST_STUB_SCHEMA_VERSION,
                "kind": "rust_test_stub",
                "seam_id": resolution.seam_id,
                "owner": resolution.owner,
                "state": "refused",
                "refusal": {
                    "kind": kind,
                    "reason": reason,
                    "remedy": crate::domain::RefusalRemedy::from_prose(reason),
                },
                "grip_class": disclosure.grip_class,
                "classification": disclosure.classification,
                "warnings": disclosure.warnings,
            });
            if let Some(at_target) = &at_target {
                document["at_target"] = at_target.clone();
            }
            // A JSON document, not report text: keep it parseable (#6309).
            write_stdout_refusal_json(render(&document)?).map_err(CommandError::Failure)?;
        }
        return Err(CommandError::Decision(refusal_message(
            &resolution.seam_id,
            kind,
            reason,
            [&resolution.at_note, &resolution.was_scope],
        )));
    }
    let Ok(stub) = &resolution.outcome else {
        return Err(CommandError::Failure(
            "stub resolution lost its outcome".to_string(),
        ));
    };
    // #8727: a divergent placement and `--write` cannot combine honestly.
    // Writing the stub would dirty a file outside the repair packet's
    // admitted edit surface, and the before phase's dirty-premise gate would
    // refuse the very start command named below. Committing the stub does
    // not repair the journey either: the packet's edit cage admits only its
    // own surface, so the written test would still sit where the repair
    // cannot use it. Refuse before the write, naming both files and the
    // supported route (EXIT_CODES.md: a refused `--write` stays exit 2).
    if options.write
        && let Some(message) = resolution
            .next_repair
            .as_ref()
            .and_then(|next| divergent_write_refusal(&resolution.seam_id, next))
    {
        return Err(CommandError::Failure(message));
    }
    // #8891: when the placement already holds the identical stub, the second
    // `--write` reports "already written" instead of suffixing a `_2`
    // duplicate into the file.
    let written = if options.write && !stub.already_present {
        Some(write_test_stub(&options.root, &resolution, stub).map_err(CommandError::Failure)?)
    } else {
        None
    };
    let line = stub
        .placement
        .offset()
        .map(|offset| line_of_offset(&resolution.source, offset));
    let file = stub
        .placement
        .file()
        .display()
        .to_string()
        .replace('\\', "/");
    let owning_manifest = package_manifest_for(&options.root, stub);
    let lookup = owning_manifest
        .as_ref()
        .map(|manifest| integration_target_lookup(&options.root, manifest, stub));
    let manifest_display = |manifest: &std::path::Path| {
        let manifest = options.root.join(manifest);
        manifest
            .strip_prefix(".")
            .unwrap_or(&manifest)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let run = owning_manifest.as_ref().and_then(|manifest| {
        let target = match &lookup {
            Some(TargetLookup::Name(name)) => Some(name.clone()),
            _ => None,
        };
        let package = package_outside_default_members(&options.root, manifest);
        run_command(
            &shell_arg(&manifest_display(manifest)),
            package.as_deref(),
            stub,
            target.as_deref(),
        )
    });
    // #16061: with test discovery off, name the `[[test]]` entry that makes
    // the placed file build, and the command that runs it once registered.
    // The JSON `run_command` stays null: nothing runs until the entry exists.
    let registration = owning_manifest.as_ref().and_then(|manifest| {
        let entry = test_target_registration(&options.root, manifest, stub)?;
        let display = manifest_display(manifest);
        let package = package_outside_default_members(&options.root, manifest);
        let run_after = run_command(
            &shell_arg(&display),
            package.as_deref(),
            stub,
            Some(&entry.name),
        );
        Some(RegistrationHint {
            manifest: display,
            entry,
            run_after,
        })
    });

    // #20912: a repair starts from the committed test file and adds the test
    // itself. Once the stub is in that file, the start refuses it as an
    // uncommitted change, and after a commit it finds the suggested test
    // already there. No start is named then.
    let in_file = written.is_some() || stub.already_present;
    let next_repair = resolution.next_repair.as_ref().filter(|_| !in_file);
    // The start also refuses changes that were not committed before the stub,
    // so they are named beside it. A state git cannot tell names nothing.
    let to_commit = next_repair
        .and_then(|next| {
            crate::app::repair_attempt::start_files_to_commit(
                &options.root,
                &next.allowed_edit_surface,
            )
            .ok()
        })
        .unwrap_or_default();

    if options.json {
        let mut document = serde_json::json!({
            "schema_version": RUST_TEST_STUB_SCHEMA_VERSION,
            "kind": "rust_test_stub",
            "seam_id": resolution.seam_id,
            "owner": resolution.owner,
            "state": "ready",
            "placement": {
                "kind": stub.placement.kind_str(),
                "file": file,
                "offset": stub.placement.offset(),
                "line": line,
            },
            "test_name": stub.test_name,
            "text": stub.text,
            "fill_ins": stub.fill_ins,
            "derived_inputs": stub.derived_inputs,
            "written": written.is_some(),
            "already_present": stub.already_present,
            "run_command": run,
            "grip_class": disclosure.grip_class,
            "classification": disclosure.classification,
            "warnings": disclosure.warnings,
        });
        // #8727: the repair journey this stub feeds. The block is present
        // only when the classified seam also establishes the repair route;
        // otherwise the key stays absent rather than inventing a route.
        if let Some(next_repair) = next_repair {
            document["next_repair"] = next_repair_json(next_repair, &to_commit);
        }
        if let Some(at_target) = &at_target {
            document["at_target"] = at_target.clone();
        }
        println!("{}", render(&document)?);
        return Ok(());
    }

    let place = single_line(&match line {
        Some(line) => format!(
            "{file}:{line} ({})",
            stub.placement.kind_str().replace('_', " ")
        ),
        None if matches!(
            stub.placement,
            TestStubPlacement::ExistingIntegrationFile { .. }
        ) =>
        {
            format!("{file} (end of existing integration test file)")
        }
        None => format!("{file} (new file)"),
    });
    for warning in &disclosure.warnings {
        println!("{}", single_line(warning));
    }
    if stub.already_present {
        println!("Stub already written at {place}.");
    } else if written.is_some() {
        println!("Wrote test stub `{}` to {place}.", stub.test_name);
    } else {
        println!("Test stub `{}` for {place}:", stub.test_name);
        println!();
        print!(
            "{}",
            crate::terminal_text::terminal_safe(stub.text.trim_start_matches('\n').to_string())
        );
        println!();
    }
    for detail in stub_detail_lines(stub) {
        println!("{detail}");
    }
    if written.is_none() && !stub.already_present {
        let nearest = if at_target.is_some() {
            " --nearest"
        } else {
            ""
        };
        println!(
            "Write it: {}{nearest}",
            single_line(&write_command(&options))
        );
    }
    println!(
        "{}",
        run_line(
            run.as_deref(),
            owning_manifest.is_some(),
            lookup.as_ref(),
            &file,
            registration.as_ref(),
        )
    );
    // #8727: the stub feeds a repair journey; name its start, and when the
    // stub's placement and the repair packet's admitted surface disagree,
    // name both files here instead of letting the before phase refuse the
    // edit later at the dirty-premise gate.
    if in_file {
        println!(
            "Then: fill it in, run it, and rerun `{}`.",
            single_line(&check_command(&options))
        );
    }
    if let Some(next_repair) = next_repair {
        if !to_commit.is_empty() {
            println!("{}", single_line(&commit_first_line(&to_commit)));
        }
        println!("Next repair: {}", single_line(&next_repair.start_command));
        if let Some(divergence) = &next_repair.placement_divergence {
            println!("{}", single_line(&divergence_warning_line(divergence)));
        }
    }
    Ok(())
}

/// The human lines that follow the stub: the derived and copied inputs, the receiver and
/// each fill-in. They carry repository text (comparison and constructor
/// literals, parameter names), so each is spelled single-line and
/// terminal-safe; the JSON document keeps the raw values.
fn stub_detail_lines(stub: &crate::analysis::test_stub::RustTestStub) -> Vec<String> {
    let mut lines = Vec::new();
    if !stub.derived_inputs.is_empty() {
        lines.push(format!(
            "Inputs from the changed code: {}",
            single_line(&stub.derived_inputs.join(", "))
        ));
    }
    if let Some(inputs) = &stub.input_setup {
        lines.push(format!("Other inputs: {}", single_line(inputs)));
    }
    if let Some(receiver) = &stub.receiver_setup {
        lines.push(format!("Receiver: {}", single_line(receiver)));
    }
    for fill_in in &stub.fill_ins {
        lines.push(format!("Fill in: {}", single_line(fill_in)));
    }
    lines
}

/// The `[[test]]` entry a stub's file needs before Cargo builds it (#16061).
struct RegistrationHint {
    manifest: String,
    entry: TestTargetRegistration,
    run_after: Option<String>,
}

/// The human "Run it" line: the command, or why none is offered. Only a
/// positive determination says the file is not a registered cargo target;
/// an unresolved lookup says the target is not established.
fn run_line(
    run: Option<&str>,
    has_owning_manifest: bool,
    lookup: Option<&TargetLookup>,
    file: &str,
    registration: Option<&RegistrationHint>,
) -> String {
    // Target names, manifest paths and `[[test]]` paths are repository text.
    let file = single_line(file);
    match run {
        Some(run) => format!("Run it: {}", single_line(run)),
        None if has_owning_manifest && lookup == Some(&TargetLookup::NotRegistered) => {
            let Some(hint) = registration else {
                return format!(
                    "Run it: {file} is not a registered cargo test target (check [[test]] entries and autotests in Cargo.toml); no command is offered."
                );
            };
            let mut line = format!(
                "Run it: {file} is not a registered cargo test target because test auto-discovery is off for this package, so no command is offered. Register it by adding these lines to {}:",
                single_line(&hint.manifest)
            );
            for toml in hint.entry.toml_lines() {
                line.push_str(&format!("\n  {}", single_line(&toml)));
            }
            if let Some(run_after) = &hint.run_after {
                line.push_str(&format!("\nThen run it: {}", single_line(run_after)));
            }
            line
        }
        None if has_owning_manifest => format!(
            "Run it: the cargo test target for {file} is not established (the manifest, edition, harness or required-features could not be resolved to a runnable target); no command is offered."
        ),
        None => format!("Run it: no Cargo package owns {file}; add it to one, then run its tests."),
    }
}

/// The `next_repair` block of the ready `rust_test_stub` document (#8727).
/// `placement_divergence` is inserted only when the placements disagree:
/// absence, not a JSON null — consumers branch on field presence, and an
/// agreeing stub must not read as divergent.
/// `uncommitted_files` is present only when the start would refuse them.
fn next_repair_json(next_repair: &StubNextRepair, to_commit: &[String]) -> serde_json::Value {
    let mut block = serde_json::json!({
        "start_command": next_repair.start_command,
        "allowed_edit_surface": next_repair.allowed_edit_surface,
    });
    if let Some(divergence) = &next_repair.placement_divergence {
        block["placement_divergence"] = serde_json::json!({
            "stub_file": divergence.stub_file,
            "packet_file": divergence.packet_file,
        });
    }
    if !to_commit.is_empty() {
        block["uncommitted_files"] = serde_json::json!(to_commit);
    }
    block
}

/// The commit the named repair start needs (#20912).
fn commit_first_line(files: &[String]) -> String {
    const SHOWN: usize = 3;
    let named: Vec<String> = files
        .iter()
        .take(SHOWN)
        .map(|file| format!("`{file}`"))
        .collect();
    let more = match files.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "Commit {}{more} first: the repair starts only from committed files.",
        named.join(", ")
    )
}

/// The plain-language divergence warning: both files named, and the
/// consequence stated, so the user can place the test where the repair
/// admits it before writing anything.
fn divergence_warning_line(divergence: &StubPlacementDivergence) -> String {
    format!(
        "Warning: this stub lands in {}, but the repair packet admits only {} as its edit surface. Write the test in {} instead, then run the repair; writing the stub to {} makes the repair's before phase refuse the edit.",
        divergence.stub_file, divergence.packet_file, divergence.packet_file, divergence.stub_file,
    )
}

/// Why a `--write` is refused when the stub's placement diverges from the
/// packet's admitted edit surface (#8727 review): the write would dirty a
/// file the repair's before phase refuses, so the command stops before
/// touching anything and names the supported route. `None` when the
/// placement agrees (or no repair route was projected), where the write is
/// safe to apply.
fn divergent_write_refusal(seam_id: &str, next_repair: &StubNextRepair) -> Option<String> {
    let divergence = next_repair.placement_divergence.as_ref()?;
    Some(format!(
        "agent stub: the stub for seam {seam_id} lands in {stub_file}, but the repair packet admits only {packet_file} as its edit surface; --write would leave {stub_file} dirty outside that surface and the repair's before phase would refuse the start. Rerun without --write, write the test in {packet_file} instead, then start the repair: {start_command}. No file was written.",
        stub_file = divergence.stub_file,
        packet_file = divergence.packet_file,
        start_command = next_repair.start_command,
    ))
}

#[cfg(test)]
#[path = "agent_stub_run_line_tests.rs"]
mod run_line_tests;

/// The check to rerun after the stub is filled in. It names the root, so it
/// reads the stubbed project from any directory.
fn check_command(options: &AgentStubOptions) -> String {
    let root = shell_arg(&bound_root(&options.root.to_string_lossy()));
    format!("ripr check --root {root}")
}

fn write_command(options: &AgentStubOptions) -> String {
    let root = shell_arg(&bound_root(&options.root.to_string_lossy()));
    let selector = match &options.selector {
        TestStubSelector::SeamId(id) => format!("--seam-id {}", shell_arg(id)),
        TestStubSelector::At { file, line, kind } => {
            let at = format!("--at {}", shell_arg(&format!("{file}:{line}")));
            match kind {
                Some(kind) => format!("{at} --kind {}", shell_arg(kind)),
                None => at,
            }
        }
    };
    let was = crate::app::stub_was_args(options.was.as_deref());
    format!("ripr agent stub --root {root} {selector}{was} --write")
}

/// #21814: what the reader needs to know about the old condition. Without
/// `--was` the inputs sit on the new boundary, which can pass on both
/// versions; a `--was` that changed nothing is said, not dropped silently.
fn old_condition_note(resolution: &TestStubResolution, was: Option<&str>) -> Option<String> {
    let stub = resolution.outcome.as_ref().ok()?;
    if resolution.old_condition_unknown && !stub.already_present {
        return Some(
            "note: the inputs below sit on the new condition's boundary. If the change moved a limit or added the condition, name the old one with --was (`false` for an added condition) to get inputs that tell the two apart"
                .to_string(),
        );
    }
    (was.is_some() && stub.replaced_condition.is_none())
        .then(|| "note: --was did not change the suggested input: that input already tells the two conditions apart, the stub writes no input for this condition, or this gap is not a condition".to_string())
}

/// The last word on which resolution is disclosed or written: revalidate an
/// `already_present` skip before `--write` trusts it, then apply the
/// off-target gate to whatever remains, so a re-resolution cannot swap in
/// another line's gap past the refusal (#11978).
fn revalidate_then_gate(
    options: &AgentStubOptions,
    mut resolution: TestStubResolution,
    revalidate: impl FnOnce() -> Result<AlreadyPresentRevalidation, String>,
) -> Result<(TestStubResolution, Option<serde_json::Value>), CommandError> {
    if options.write
        && resolution
            .outcome
            .as_ref()
            .is_ok_and(|stub| stub.already_present)
    {
        match revalidate() {
            Ok(AlreadyPresentRevalidation::Current(fresh))
            | Ok(AlreadyPresentRevalidation::Rewrite(fresh)) => {
                resolution = *fresh;
            }
            Err(message) => return Err(CommandError::Failure(message)),
        }
    }
    // #11978: a stub for a gap elsewhere must not be taken for the one the
    // caller named. Refuse before any disclosure or write.
    let at_target = off_target_json(&options.selector, &resolution);
    if let Some(at_target) = &at_target
        && !options.nearest
    {
        let message = off_target_message(options, &resolution);
        if options.json {
            let rendered =
                render_selector_refusal_document(&options.selector, "no_gap_at_line", &message)?;
            let mut document: serde_json::Value =
                serde_json::from_str(&rendered).map_err(|error| {
                    CommandError::Failure(format!(
                        "reread agent stub refusal failed: {error}; rerun without --json"
                    ))
                })?;
            document["at_target"] = at_target.clone();
            write_stdout_refusal_json(render(&document)?).map_err(CommandError::Failure)?;
        }
        return Err(CommandError::Decision(format!("agent stub: {message}")));
    }
    Ok((resolution, at_target))
}

/// The `at_target` block: the `--at` line asked for and the other gap the
/// resolver found instead (#11978). `None` when the stub is for the line.
fn off_target_json(
    selector: &TestStubSelector,
    resolution: &TestStubResolution,
) -> Option<serde_json::Value> {
    let TestStubSelector::At { file, line, .. } = selector else {
        return None;
    };
    resolution.at_off_target.then(|| {
        serde_json::json!({
            "file": file,
            "requested_line": line,
            "nearest_line": resolution.seam_line,
            "nearest_seam_id": resolution.seam_id,
        })
    })
}

fn off_target_message(options: &AgentStubOptions, resolution: &TestStubResolution) -> String {
    let TestStubSelector::At { file, line, kind } = &options.selector else {
        return "no_gap_at_line".to_string();
    };
    // With `--kind` the candidates are every seam of that kind, reported gap
    // or not, so the nearest one is only called a seam.
    let nearest = if kind.is_some() { "seam" } else { "gap" };
    // `--nearest` is offered only when it yields a stub; a next step that
    // would itself refuse is no next step.
    let root = shell_arg(&bound_root(&options.root.to_string_lossy()));
    let refresh = format!("run `ripr check --root {root}` to refresh the finding");
    let next = match (&resolution.weak_oracle_guidance, &resolution.outcome) {
        (None, Ok(_)) => {
            // `write_command` ends in ` --write`; the offered rerun previews
            // first.
            let command = write_command(options);
            let command = command.strip_suffix(" --write").unwrap_or(&command);
            format!("To stub that one instead, run `{command} --nearest`")
        }
        (Some(guidance), _) => format!(
            "`--nearest` would write no stub there, because a test already reaches it: {guidance}. Strengthen that test, then {refresh}"
        ),
        (None, Err(refusal)) => format!(
            "`--nearest` would be refused there too ({}: {}). Add the test by hand, then {refresh}",
            refusal.as_str(),
            refusal.reason()
        ),
    };
    format!(
        "no_gap_at_line: {file}:{line} has no stubbable gap, so no stub was produced or written. The nearest {nearest} is in `{}` at {file}:{} (seam {}). {next}",
        resolution.owner, resolution.seam_line, resolution.seam_id
    )
}

fn render(document: &serde_json::Value) -> Result<String, CommandError> {
    serde_json::to_string_pretty(document).map_err(|error| {
        CommandError::Failure(format!("serialize agent stub document failed: {error}"))
    })
}

/// The versioned `rust_test_stub` `state: "refused"` document for a
/// selector that named no reported gap (#7390), was ambiguous (#7762),
/// or named a path outside the stub generator's language capability (#10716):
/// the same field set the
/// post-resolution refusal arm emits, with `null` where seam resolution
/// would have supplied a value. `seam_id` repeats the requested id for a
/// `--seam-id` selector and is `null` for a location selector, which never
/// resolved to a seam id.
fn render_selector_refusal_document(
    selector: &TestStubSelector,
    refusal_kind: &str,
    message: &str,
) -> Result<String, CommandError> {
    let seam_id = match selector {
        TestStubSelector::SeamId(id) => serde_json::json!(id),
        TestStubSelector::At { .. } => serde_json::Value::Null,
    };
    let document = serde_json::json!({
        "schema_version": RUST_TEST_STUB_SCHEMA_VERSION,
        "kind": "rust_test_stub",
        "seam_id": seam_id,
        "owner": serde_json::Value::Null,
        "state": "refused",
        "refusal": {
            "kind": refusal_kind,
            "reason": message,
            "remedy": crate::domain::RefusalRemedy::from_prose(message),
        },
        "grip_class": serde_json::Value::Null,
        "classification": serde_json::Value::Null,
        "warnings": [],
    });
    render(&document)
}

/// Inventory grip plus the check-side exposure counterpart, and the
/// packet/repair omission prose when that class is omitted from agent
/// results. Additive on `rust_test_stub` schema `0.1` (#7290).
#[derive(Debug, PartialEq, Eq)]
struct StubGripDisclosure {
    grip_class: Option<&'static str>,
    classification: Option<&'static str>,
    warnings: Vec<String>,
}

/// The human refusal text. A refused nearest gap still names the seam, so the
/// `--at` substitution note must travel with it or the line the user named
/// is swapped for another silently (#6298).
fn refusal_message(seam_id: &str, kind: &str, reason: &str, notes: [&Option<String>; 2]) -> String {
    let mut message = format!("agent stub: no test stub for seam {seam_id} ({kind}): {reason}");
    for note in notes.into_iter().flatten() {
        message.push_str(&format!(". {note}"));
    }
    message
}

fn stub_grip_disclosure(
    seam_id: &str,
    grip_class: Option<SeamGripClass>,
    config: &RiprConfig,
) -> StubGripDisclosure {
    let warnings = grip_class
        .and_then(|class| stub_grip_omission_reason(seam_id, class, config))
        .into_iter()
        .collect();
    let grip_class = grip_class.map(|class| class.as_str());
    StubGripDisclosure {
        classification: grip_class.and_then(exposure_counterpart),
        grip_class,
        warnings,
    }
}

/// Replace the strongly-gripped disclosure when `ripr check` reads the
/// changed code of the seam as a gap or a limit, or could not be asked
/// (#15278). The inventory's `grip_class` stays; `classification` carries
/// check's class, or nothing when check could not run.
fn disclose_check_reading(
    disclosure: &mut StubGripDisclosure,
    seam_id: &str,
    reading: &crate::app::task_first::CheckReadingOfGrippedSeam,
) {
    use crate::app::task_first::CheckReadingOfGrippedSeam as Reading;
    let warning = match reading {
        Reading::Stands => return,
        Reading::Open { class, .. } => {
            disclosure.classification = Some(class.as_str());
            format!(
                "seam {seam_id} is strongly_gripped when ripr reads the whole spot, but `ripr check` reads your changed code there as {} ({}): existing tests do not clearly notice the change, so this stub is for that gap",
                class.plain_label(),
                class.as_str()
            )
        }
        Reading::Unavailable => {
            disclosure.classification = None;
            format!(
                "seam {seam_id} is strongly_gripped when ripr reads the whole spot, and your change touches it, but ripr could not run `ripr check` to confirm that existing tests notice the changed code"
            )
        }
    };
    let gripped = format!("seam {seam_id} is strongly_gripped:");
    disclosure
        .warnings
        .retain(|existing| !existing.starts_with(&gripped));
    disclosure.warnings.push(warning);
}

/// The stub path's omission wording names the real reason. For
/// `strongly_gripped` the default `Off` seam severity is the agent-brief
/// rendering policy, not something the user configured, so the packet/brief
/// "configured off" wording is false here (#8891): the seam is exposed
/// because its tests already discriminate it, which is also why a second
/// `--write` has nothing to add. A class a user severity actually disables
/// keeps the packet wording.
fn stub_grip_omission_reason(
    seam_id: &str,
    class: SeamGripClass,
    config: &RiprConfig,
) -> Option<String> {
    if class == SeamGripClass::StronglyGripped {
        return Some(format!(
            "seam {seam_id} is strongly_gripped: existing tests already discriminate it, so this stub is an optional scaffold for the location you named, not evidence of a missing discriminator"
        ));
    }
    AgentBriefPolicy::from_config(config)
        .omission_reason_for_class(class, None)
        .map(|reason| format!("seam {seam_id} {reason}"))
}

#[cfg(test)]
#[path = "agent_stub_tests.rs"]
mod tests;
