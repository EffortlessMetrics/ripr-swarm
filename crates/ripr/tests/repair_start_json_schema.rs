//! #17038: the published `ripr repair --json` start schema, checked against
//! bytes the real commands wrote.
//!
//! `schemas/ripr/repair-start.schema.json` describes the start stdout of
//! `ripr repair --json` and `ripr agent repair --seam-id ID --phase before
//! --json`: the agent-packet envelope with the prepared `next` block (only
//! `repair_after_command` is set) and the additive `repair_attempt`
//! continuation block. Its `$defs/saved_packet` describes the saved
//! `agent-packet.json` the start renders from, which carries the same prepared
//! `next` and no `repair_attempt`.
//!
//! A tiny Rust repository with a boundary change on a feature branch is
//! started through both routes. The run is asserted to reach the prepared
//! `next` block and the continuation block, so no branch of the schema is
//! "covered" by a run that skipped it, and the schema is shown to refuse the
//! documents it forbids.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[path = "common/mod.rs"]
mod common;
#[path = "common/published_schema.rs"]
mod published_schema;

use common::fixture_git::fixture_git_ok;

const START_SCHEMA: &str = "schemas/ripr/repair-start.schema.json";
const PACKET_SCHEMA: &str = "schemas/ripr/agent-packet.schema.json";

const BASE: &str = "pub fn is_adult(age: u32) -> bool {\n    age > 18\n}\n";
const CHANGED: &str = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n";
const WEAK_TEST: &str =
    "use fx::is_adult;\n\n#[test]\nfn adult_far_above() {\n    assert!(is_adult(40));\n}\n";

struct Documents {
    /// `ripr repair --json` stdout.
    task_first: Value,
    /// `ripr agent repair --seam-id ID --phase before --json` stdout.
    agent_route: Value,
    /// `target/ripr/workflow/agent-packet.json` of the task-first run.
    workflow_packet: Value,
    /// The attempt's retained `artifacts/agent-packet.json`.
    attempt_packet: Value,
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn fixture_repo(label: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-repair-start-schema-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["src", "tests"] {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|error| format!("create {dir}: {error}"))?;
    }
    fixture_git_ok(&root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(&root, &["config", "user.email", "repair-start@t.st"])?;
    fixture_git_ok(&root, &["config", "user.name", "repair-start"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root.join(".gitignore"), "/target/\n")?;
    write(&root.join("src/lib.rs"), BASE)?;
    write(&root.join("tests/t.rs"), WEAK_TEST)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    fixture_git_ok(&root, &["checkout", "-q", "-b", "feature"])?;
    write(&root.join("src/lib.rs"), CHANGED)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "change"])?;
    Ok(root)
}

/// Run the built `ripr` from `root`, require exit 0 and parse stdout.
fn ripr_json(root: &Path, args: &[&str]) -> Result<Value, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    if output.status.code() != Some(0) {
        return Err(format!(
            "ripr {args:?}: exit {:?}; stderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr {args:?} JSON did not parse: {error}\nstdout:\n{}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

fn collect() -> Result<Documents, String> {
    let first = fixture_repo("task-first")?;
    let task_first = ripr_json(&first, &["repair", "--json"])?;
    let workflow_packet = read_json(&first.join("target/ripr/workflow/agent-packet.json"))?;
    let attempt_id = task_first["repair_attempt"]["attempt_id"]
        .as_str()
        .ok_or("the start has no repair_attempt.attempt_id")?
        .to_string();
    let attempt_packet = read_json(
        &first
            .join("target/ripr/repair-attempts")
            .join(&attempt_id)
            .join("artifacts/agent-packet.json"),
    )?;
    let seam_id = task_first["packets"][0]["seam_id"]
        .as_str()
        .ok_or("the start has no packet seam_id")?
        .to_string();
    let _ = std::fs::remove_dir_all(&first);

    let second = fixture_repo("agent-route")?;
    let root_arg = second.display().to_string();
    let agent_route = ripr_json(
        &second,
        &[
            "agent",
            "repair",
            "--root",
            root_arg.as_str(),
            "--seam-id",
            seam_id.as_str(),
            "--phase",
            "before",
            "--json",
        ],
    )?;
    let _ = std::fs::remove_dir_all(&second);
    Ok(Documents {
        task_first,
        agent_route,
        workflow_packet,
        attempt_packet,
    })
}

fn documents() -> Result<&'static Documents, String> {
    static DOCUMENTS: OnceLock<Result<Documents, String>> = OnceLock::new();
    DOCUMENTS
        .get_or_init(collect)
        .as_ref()
        .map_err(Clone::clone)
}

fn conforms(document: &Value, schema: &Value, label: &str) -> Result<(), String> {
    published_schema::check(document, schema, schema, &format!("start[{label}]"))
}

/// Check against `$defs/saved_packet` of the start schema.
fn conforms_saved(document: &Value, schema: &Value, label: &str) -> Result<(), String> {
    let saved = schema
        .pointer("/$defs/saved_packet")
        .ok_or("the start schema has no $defs/saved_packet")?;
    published_schema::check(document, saved, schema, &format!("saved[{label}]"))
}

/// The run must have reached the branches the schema describes; a start that
/// skipped the prepared `next` block would pass vacuously.
fn assert_reached_prepared_next(document: &Value, label: &str) -> Result<(), String> {
    let packet = &document["packets"][0];
    if packet["task"] != "write_targeted_test" {
        return Err(format!("{label}: the packet task is {}", packet["task"]));
    }
    let next = document["next"]
        .as_object()
        .ok_or_else(|| format!("{label}: the start has no prepared next block"))?;
    for null in [
        "before_snapshot_command",
        "after_snapshot_command",
        "analysis_outcome_command",
        "verify_after_edit",
        "receipt_after_verify",
    ] {
        if !next.get(null).is_some_and(Value::is_null) {
            return Err(format!("{label}: next.{null} is not null: {next:?}"));
        }
    }
    let after = next
        .get("repair_after_command")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}: next.repair_after_command is not a string"))?;
    if !after.contains("--phase after") {
        return Err(format!("{label}: not an after-phase command: {after}"));
    }
    Ok(())
}

#[test]
fn the_checker_covers_every_keyword_the_start_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(START_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {START_SCHEMA}, so it would under-check the schema: {ignored:?}"
        ))
    }
}

#[test]
fn repair_start_stdout_conforms_for_both_start_routes() -> Result<(), String> {
    let schema = published_schema::read(START_SCHEMA)?;
    let documents = documents()?;
    for (label, document) in [
        ("ripr repair --json", &documents.task_first),
        (
            "ripr agent repair --phase before --json",
            &documents.agent_route,
        ),
    ] {
        conforms(document, &schema, label)?;
        assert_reached_prepared_next(document, label)?;
        let attempt = &document["repair_attempt"];
        if attempt["next_command"] != document["next"]["repair_after_command"] {
            return Err(format!(
                "{label}: repair_attempt.next_command disagrees with next.repair_after_command"
            ));
        }
    }
    Ok(())
}

#[test]
fn saved_start_packets_conform_and_match_the_stdout_without_the_attempt_block() -> Result<(), String>
{
    let schema = published_schema::read(START_SCHEMA)?;
    let documents = documents()?;
    for (label, saved) in [
        ("workflow", &documents.workflow_packet),
        ("attempt artifact", &documents.attempt_packet),
    ] {
        conforms_saved(saved, &schema, label)?;
        assert_reached_prepared_next(saved, label)?;
        if saved.get("repair_attempt").is_some() {
            return Err(format!("{label}: the saved packet carries repair_attempt"));
        }
        // The start stdout is exactly the saved packet plus the block.
        let mut stdout = documents.task_first.clone();
        stdout
            .as_object_mut()
            .ok_or("the start stdout is not an object")?
            .remove("repair_attempt");
        if &stdout != saved {
            return Err(format!(
                "{label}: the saved packet differs from the start stdout beyond repair_attempt"
            ));
        }
    }
    // The stdout schema requires the block that the saved packet lacks, so the
    // two entry points are not interchangeable.
    if conforms(&documents.workflow_packet, &schema, "saved as stdout").is_ok() {
        return Err("the start schema accepted a packet with no repair_attempt".to_string());
    }
    Ok(())
}

/// The start schema copies the packet definitions of `agent-packet.schema.json`
/// (the repository validator resolves local references only) and adds the
/// start-only ones; a test holds the copy equal so they cannot drift apart.
#[test]
fn the_start_schema_shares_the_packet_definitions() -> Result<(), String> {
    let packet = published_schema::read(PACKET_SCHEMA)?;
    let start = published_schema::read(START_SCHEMA)?;
    let packet_defs = packet["$defs"]
        .as_object()
        .ok_or("agent-packet.schema.json has no $defs")?;
    for (name, definition) in packet_defs {
        // `next` is the loop block of the standalone command; the start has
        // its own prepared block.
        if name == "next" {
            continue;
        }
        if start["$defs"][name] != *definition {
            return Err(format!(
                "$defs/{name} differs between agent-packet and repair-start"
            ));
        }
    }
    let own = [
        "prepared_next",
        "repair_attempt",
        "repair_start_scope",
        "saved_packet",
    ];
    for name in start["$defs"].as_object().ok_or("no $defs")?.keys() {
        if !packet_defs.contains_key(name) && !own.contains(&name.as_str()) {
            return Err(format!("repair-start has an unexpected $defs/{name}"));
        }
    }
    // The start stdout is the saved packet's properties and rules plus the two
    // additive blocks.
    let mut start_properties = start["properties"].clone();
    let properties = start_properties
        .as_object_mut()
        .ok_or("the start schema has no properties")?;
    for added in ["repair_attempt", "repair_start_scope"] {
        if properties.remove(added).is_none() {
            return Err(format!("the start schema lacks `{added}`"));
        }
    }
    let saved = &start["$defs"]["saved_packet"];
    if start_properties != saved["properties"] || start["allOf"] != saved["allOf"] {
        return Err("saved_packet differs from the start envelope".to_string());
    }
    let mut required = start["required"].clone();
    required
        .as_array_mut()
        .ok_or("no required list")?
        .retain(|name| name != "repair_attempt");
    if required != saved["required"] {
        return Err("saved_packet requires different fields than the start".to_string());
    }
    // Everything but `next` agrees with the standalone packet envelope.
    let mut packet_properties = packet["properties"].clone();
    let mut saved_properties = saved["properties"].clone();
    for map in [&mut packet_properties, &mut saved_properties] {
        map.as_object_mut().ok_or("no properties")?.remove("next");
    }
    if packet_properties != saved_properties || packet["allOf"] != saved["allOf"] {
        return Err("the saved packet envelope drifted from agent-packet".to_string());
    }
    Ok(())
}

type Mutation = fn(&mut Value);

/// The schema refuses documents the producer never writes, each at the field
/// it changes and for the constraint it breaks.
#[test]
fn published_start_schema_rejects_documents_it_forbids() -> Result<(), String> {
    let schema = published_schema::read(START_SCHEMA)?;
    let documents = documents()?;
    let start = &documents.task_first;
    conforms(start, &schema, "baseline")?;
    let cases: [(&str, &str, Mutation); 18] = [
        ("an undeclared top-level field", "emitted `extra`", |doc| {
            doc["extra"] = json!(1)
        }),
        ("another version", "expected const \"0.5\"", |doc| {
            doc["schema_version"] = json!("0.6")
        }),
        ("another scope", "expected const \"repo\"", |doc| {
            doc["scope"] = json!("diff")
        }),
        (
            "no continuation block",
            "missing required field `repair_attempt`",
            |doc| {
                if let Some(object) = doc.as_object_mut() {
                    object.remove("repair_attempt");
                }
            },
        ),
        (
            "a continuation block without its manifest path",
            "missing required field `manifest_path`",
            |doc| {
                if let Some(object) = doc["repair_attempt"].as_object_mut() {
                    object.remove("manifest_path");
                }
            },
        ),
        (
            "a continuation block with an undeclared field",
            "emitted `extra`",
            |doc| doc["repair_attempt"]["extra"] = json!(true),
        ),
        (
            "a continuation block with an empty attempt id",
            "shorter than minLength",
            |doc| doc["repair_attempt"]["attempt_id"] = json!(""),
        ),
        (
            "a continuation command that is not the after phase",
            "does not match",
            |doc| {
                doc["repair_attempt"]["next_command"] =
                    json!("ripr agent repair --root . --attempt x --phase before")
            },
        ),
        (
            "an ambiguous-baseline marker that is not true",
            "expected const true",
            |doc| doc["repair_attempt"]["baseline_ambiguous"] = json!(false),
        ),
        (
            "a non-null before snapshot command",
            "is not of type null",
            |doc| doc["next"]["before_snapshot_command"] = json!("ripr agent snapshot"),
        ),
        ("a non-null receipt command", "is not of type null", |doc| {
            doc["next"]["receipt_after_verify"] = json!("ripr agent receipt")
        }),
        (
            "no after-phase command",
            "missing required field `repair_after_command`",
            |doc| {
                if let Some(object) = doc["next"].as_object_mut() {
                    object.remove("repair_after_command");
                }
            },
        ),
        (
            "a null after-phase command",
            "is not of type string",
            |doc| doc["next"]["repair_after_command"] = Value::Null,
        ),
        (
            "an after-phase command for another phase",
            "does not match",
            |doc| {
                doc["next"]["repair_after_command"] =
                    json!("ripr agent repair --root . --attempt x --phase before")
            },
        ),
        (
            "an undeclared field in the next block",
            "emitted `extra`",
            |doc| doc["next"]["extra"] = json!("x"),
        ),
        (
            "an inspection packet that carries next",
            "matched a `not` schema",
            |doc| doc["packets"][0]["task"] = json!("inspect_static_limitation"),
        ),
        (
            "a write packet without next",
            "missing required field `next`",
            |doc| {
                if let Some(object) = doc.as_object_mut() {
                    object.remove("next");
                }
            },
        ),
        (
            "a scope block that claims it narrowed the change",
            "expected const false",
            |doc| {
                doc["repair_start_scope"] = json!({
                    "narrowed_to_change": true,
                    "note": "n",
                    "base_command": "ripr repair --base <ref>",
                })
            },
        ),
    ];
    for (label, reason, mutate) in cases {
        let mut mutated = start.clone();
        mutate(&mut mutated);
        match conforms(&mutated, &schema, label) {
            Ok(()) => {
                return Err(format!("the start schema accepted {label}"));
            }
            Err(error) if error.contains(reason) => {}
            Err(error) => {
                return Err(format!(
                    "the start schema refused {label} for another reason (wanted `{reason}`): {error}"
                ));
            }
        }
    }
    // The additive members the producer writes only in some runs are accepted
    // when well formed; a CLI run does not reach them on this fixture, so
    // their shape is pinned from the renderer's constants.
    let mut optional = start.clone();
    optional["repair_attempt"]["baseline_ambiguous"] = json!(true);
    optional["repair_attempt"]["test_runner_cache_guidance"] = json!("g");
    optional["repair_attempt"]["focused_result_requirement"] = json!("r");
    optional["repair_start_scope"] = json!({
        "narrowed_to_change": false,
        "note": "n",
        "base_command": "ripr repair --base <ref>",
    });
    conforms(&optional, &schema, "optional members")?;
    // A saved packet carries neither block.
    let mut saved = documents.workflow_packet.clone();
    saved["repair_attempt"] = start["repair_attempt"].clone();
    match conforms_saved(&saved, &schema, "saved with the block") {
        Err(error) if error.contains("emitted `repair_attempt`") => Ok(()),
        Err(error) => Err(format!("refused for another reason: {error}")),
        Ok(()) => Err("a saved packet with a repair_attempt block was accepted".to_string()),
    }
}
