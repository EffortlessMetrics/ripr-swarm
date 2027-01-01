//! #17044: the published gap-bound `ripr agent repair --gap-id ID --phase
//! before --json` start schema, checked against bytes the real command wrote.
//!
//! `$defs/gap_repair_start` of `schemas/ripr/agent-gap-packet.schema.json`
//! describes that start stdout: the GapRecord packet envelope read back from
//! `target/ripr/workflow/gap-repair-packet.json` plus the additive
//! `repair_attempt` continuation block, whose `packet_path` names the gap
//! packet artifact rather than the seam route's `agent-packet.json`.
//!
//! A Python gap and a TypeScript gap are started through the real binary. The
//! run is asserted to reach the route-specific members (the gap packet path,
//! `seam_id`, and the TypeScript-only `test_runner_cache_guidance`), and the
//! schema is shown to refuse the documents it forbids.
#![cfg(all(feature = "lang-python", feature = "lang-typescript"))]

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[path = "common/mod.rs"]
mod common;
#[path = "common/published_schema.rs"]
mod published_schema;

use common::fixture_git::fixture_git_ok;

const GAP_SCHEMA: &str = "schemas/ripr/agent-gap-packet.schema.json";
const SEAM_SCHEMA: &str = "schemas/ripr/agent-packet.schema.json";

struct Documents {
    /// Python gap start stdout.
    python: Value,
    /// The Python start's saved `gap-repair-packet.json`.
    python_saved: Value,
    /// TypeScript gap start stdout.
    typescript: Value,
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn fresh_root(label: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-gap-start-schema-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    Ok(root)
}

fn init_git(root: &Path) -> Result<(), String> {
    fixture_git_ok(root, &["init", "-q", "--initial-branch=main"])?;
    fixture_git_ok(root, &["config", "user.email", "gap-start@t.st"])?;
    fixture_git_ok(root, &["config", "user.name", "gap-start"])?;
    fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(root, &["config", "commit.gpgsign", "false"])
}

fn commit_all(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(root, &["commit", "-q", "-m", message])
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| format!("create {}: {error}", to.display()))?;
    for entry in
        std::fs::read_dir(from).map_err(|error| format!("read {}: {error}", from.display()))?
    {
        let entry = entry.map_err(|error| format!("entry: {error}"))?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .map_err(|error| format!("copy {}: {error}", entry.path().display()))?;
        }
    }
    Ok(())
}

fn python_repo() -> Result<PathBuf, String> {
    let root = fresh_root("python")?;
    std::fs::create_dir_all(root.join("tests"))
        .map_err(|error| format!("create tests: {error}"))?;
    init_git(&root)?;
    write(&root.join(".gitignore"), "/target/\n")?;
    write(
        &root.join("pricing.py"),
        "def price(amount):\n    return amount - 10 if amount >= 100 else amount\n",
    )?;
    write(
        &root.join("tests/test_pricing.py"),
        "from pricing import price\n\ndef test_below():\n    assert price(99) == 99\n\ndef test_above():\n    assert price(101) == 91\n",
    )?;
    commit_all(&root, "base")?;
    write(
        &root.join("pricing.py"),
        "def price(amount):\n    return amount - 10 if amount > 100 else amount\n",
    )?;
    commit_all(&root, "change")?;
    Ok(root)
}

fn typescript_repo() -> Result<PathBuf, String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/blind_journey_installed_typescript/repository");
    let root = fresh_root("typescript")?;
    copy_tree(&source.join("base"), &root)?;
    init_git(&root)?;
    commit_all(&root, "base")?;
    copy_tree(&source.join("head"), &root)?;
    commit_all(&root, "head")?;
    write(
        &root.join("ripr.toml"),
        "[languages]\nenabled = [\"typescript\"]\n",
    )?;
    Ok(root)
}

fn ripr(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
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
    Ok(output)
}

/// The gap id `ripr check` prints in its `agent repair --gap-id ...` start.
fn printed_gap_id(check_stdout: &str) -> Result<String, String> {
    let at = check_stdout
        .find("ripr agent repair --gap-id ")
        .ok_or_else(|| format!("check printed no gap-bound start:\n{check_stdout}"))?;
    check_stdout[at..]
        .split_whitespace()
        .nth(4)
        .map(|token| token.trim_matches(|c| c == '\'' || c == '"').to_string())
        .ok_or_else(|| "the printed start has no gap id".to_string())
}

/// Start the gap-bound attempt and return its stdout document.
fn start(root: &Path) -> Result<Value, String> {
    let root_arg = root.display().to_string();
    let check = ripr(
        root,
        &["check", "--root", root_arg.as_str(), "--base", "HEAD~1"],
    )?;
    let gap = printed_gap_id(&String::from_utf8_lossy(&check.stdout))?;
    let output = ripr(
        root,
        &[
            "agent",
            "repair",
            "--gap-id",
            gap.as_str(),
            "--base",
            "HEAD~1",
            "--root",
            root_arg.as_str(),
            "--phase",
            "before",
            "--json",
        ],
    )?;
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "gap start JSON did not parse: {error}\nstdout:\n{}",
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

fn collect() -> Result<Documents, String> {
    let python_root = python_repo()?;
    let python = start(&python_root)?;
    let saved_path = python_root.join("target/ripr/workflow/gap-repair-packet.json");
    let python_saved = serde_json::from_str(
        &std::fs::read_to_string(&saved_path)
            .map_err(|error| format!("read {}: {error}", saved_path.display()))?,
    )
    .map_err(|error| format!("parse saved gap packet: {error}"))?;
    let _ = std::fs::remove_dir_all(&python_root);

    let typescript_root = typescript_repo()?;
    let typescript = start(&typescript_root)?;
    let _ = std::fs::remove_dir_all(&typescript_root);
    Ok(Documents {
        python,
        python_saved,
        typescript,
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
    let target = schema
        .pointer("/$defs/gap_repair_start")
        .ok_or("agent-gap-packet.schema.json has no $defs/gap_repair_start")?;
    published_schema::check(document, target, schema, &format!("gap start[{label}]"))
}

/// The run must have reached the gap route's own members.
fn assert_gap_route(document: &Value, label: &str) -> Result<(), String> {
    let packet = &document["packets"][0];
    let seam_id = packet["seam_id"]
        .as_str()
        .ok_or_else(|| format!("{label}: the packet has no seam_id"))?;
    if packet["canonical_gap_id"] != seam_id {
        return Err(format!("{label}: seam_id is not the canonical gap id"));
    }
    if packet["language"] != label {
        return Err(format!(
            "{label}: packet language is {}, not {label}",
            packet["language"]
        ));
    }
    let attempt = &document["repair_attempt"];
    let packet_path = attempt["packet_path"].as_str().unwrap_or_default();
    if !packet_path.ends_with("target/ripr/workflow/gap-repair-packet.json") {
        return Err(format!("{label}: packet_path is {packet_path}"));
    }
    if document.get("status").is_some() || document.get("next").is_some() {
        return Err(format!("{label}: the start carries status or next"));
    }
    if !attempt["next_command"]
        .as_str()
        .unwrap_or_default()
        .contains("--phase after")
    {
        return Err(format!("{label}: next_command is not an after phase"));
    }
    Ok(())
}

#[test]
fn the_checker_covers_every_keyword_the_gap_schema_uses() -> Result<(), String> {
    let schema = published_schema::read(GAP_SCHEMA)?;
    let ignored = published_schema::unsupported_keywords(&schema);
    if ignored.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the conformance checker ignores these keywords of {GAP_SCHEMA}: {ignored:?}"
        ))
    }
}

#[test]
fn gap_start_stdout_conforms_for_python_and_typescript() -> Result<(), String> {
    let schema = published_schema::read(GAP_SCHEMA)?;
    let documents = documents()?;
    for (label, document) in [
        ("python", &documents.python),
        ("typescript", &documents.typescript),
    ] {
        conforms(document, &schema, label)?;
        assert_gap_route(document, label)?;
    }
    // test_runner_cache_guidance is the TypeScript-family route's member; the
    // Python run is the control that it is absent when it does not apply.
    if documents.typescript["repair_attempt"]["test_runner_cache_guidance"].is_null() {
        return Err("the TypeScript start has no test_runner_cache_guidance".to_string());
    }
    if !documents.python["repair_attempt"]["test_runner_cache_guidance"].is_null() {
        return Err("the Python start carries test_runner_cache_guidance".to_string());
    }
    Ok(())
}

#[test]
fn the_saved_gap_packet_is_the_stdout_without_the_attempt_block() -> Result<(), String> {
    let documents = documents()?;
    let mut stdout = documents.python.clone();
    stdout
        .as_object_mut()
        .ok_or("the start stdout is not an object")?
        .remove("repair_attempt");
    if stdout != documents.python_saved {
        return Err("the saved gap packet differs from the stdout beyond repair_attempt".into());
    }
    Ok(())
}

/// The two start routes are different documents: neither schema accepts the
/// other route's bytes, so the `packet_path` prose cannot be read across.
#[test]
fn the_gap_and_seam_start_schemas_refuse_each_others_documents() -> Result<(), String> {
    let gap_schema = published_schema::read(GAP_SCHEMA)?;
    let seam_schema = published_schema::read(SEAM_SCHEMA)?;
    let documents = documents()?;
    let seam_target = seam_schema
        .pointer("/$defs/repair_start")
        .ok_or("no $defs/repair_start")?;
    if published_schema::check(&documents.python, seam_target, &seam_schema, "gap as seam").is_ok()
    {
        return Err("the seam start schema accepted a gap-bound start".to_string());
    }
    let mut seam_like = documents.python.clone();
    seam_like["repair_attempt"]["packet_path"] = json!("/r/target/ripr/workflow/agent-packet.json");
    match conforms(&seam_like, &gap_schema, "seam packet path") {
        Err(error) if error.contains("does not match") => Ok(()),
        other => Err(format!("a seam packet path was not refused: {other:?}")),
    }
}

fn without(value: &Value, drop: &[&str]) -> Value {
    let mut copy = value.clone();
    if let Some(object) = copy.as_object_mut() {
        for key in drop {
            object.remove(*key);
        }
    }
    copy
}

/// The start definitions restate shared shapes; hold them equal to their
/// sources so the restatement cannot drift.
#[test]
fn the_gap_start_definitions_stay_equal_to_their_sources() -> Result<(), String> {
    let gap = published_schema::read(GAP_SCHEMA)?;
    let seam = published_schema::read(SEAM_SCHEMA)?;
    // The start packet is the ledger packet minus the currentness, assignment
    // and causal fields the bound render never writes, plus `seam_id`.
    let removed = [
        "queue_state",
        "staleness_status",
        "staleness_reason",
        "source_currentness",
        "assignment",
        "delta_attribution",
        "base_state",
        "head_state",
        "attribution_basis",
        "comparison_confidence",
    ];
    let ledger = &gap["$defs"]["packet"];
    let start = &gap["$defs"]["gap_repair_start_packet"];
    let mut expected = without(&ledger["properties"], &removed);
    expected["seam_id"] = start["properties"]["seam_id"].clone();
    if expected != start["properties"] {
        return Err("gap_repair_start_packet properties drifted from the ledger packet".into());
    }
    let mut required: Vec<Value> = ledger["required"]
        .as_array()
        .ok_or("no required list")?
        .iter()
        .filter(|name| !removed.iter().any(|r| name.as_str() == Some(*r)))
        .cloned()
        .collect();
    required.push(json!("seam_id"));
    if Value::Array(required) != start["required"] {
        return Err("gap_repair_start_packet required drifted from the ledger packet".into());
    }
    // The continuation block is the seam route's block except for the packet
    // path and prose.
    let strip = |schema: &Value| -> Value {
        let mut properties = schema["properties"].clone();
        if let Some(map) = properties.as_object_mut() {
            for member in map.values_mut() {
                if let Some(object) = member.as_object_mut() {
                    object.remove("description");
                }
            }
            map.remove("packet_path");
        }
        json!({"required": schema["required"], "properties": properties,
               "additionalProperties": schema["additionalProperties"]})
    };
    if strip(&gap["$defs"]["gap_repair_attempt"]) != strip(&seam["$defs"]["repair_attempt"]) {
        return Err("gap_repair_attempt drifted from the seam repair_attempt".into());
    }
    Ok(())
}

type Mutation = fn(&mut Value);

/// The schema refuses documents the producer never writes, each at the field
/// it changes and for the constraint it breaks.
#[test]
fn published_gap_start_schema_rejects_documents_it_forbids() -> Result<(), String> {
    let schema = published_schema::read(GAP_SCHEMA)?;
    let documents = documents()?;
    let start = &documents.python;
    conforms(start, &schema, "baseline")?;
    let cases: [(&str, &str, Mutation); 14] = [
        ("an undeclared top-level field", "emitted `extra`", |doc| {
            doc["extra"] = json!(1)
        }),
        ("another version", "expected const \"0.5\"", |doc| {
            doc["schema_version"] = json!("0.6")
        }),
        ("another source", "expected const", |doc| {
            doc["source"] = json!("repo_exposure")
        }),
        (
            "a renamed packet field",
            "missing required field `missing_discriminator`",
            |doc| {
                if let Some(packet) = doc["packets"][0].as_object_mut()
                    && let Some(value) = packet.remove("missing_discriminator")
                {
                    packet.insert("missing_discriminators".to_string(), value);
                }
            },
        ),
        (
            "a packet without its seam identity",
            "missing required field `seam_id`",
            |doc| {
                if let Some(packet) = doc["packets"][0].as_object_mut() {
                    packet.remove("seam_id");
                }
            },
        ),
        (
            "a packet that carries the ledger route's assignment",
            "emitted `assignment`",
            |doc| doc["packets"][0]["assignment"] = json!({"eligible": true}),
        ),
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
        ("the seam route's packet path", "does not match", |doc| {
            doc["repair_attempt"]["packet_path"] =
                json!("/r/target/ripr/workflow/agent-packet.json")
        }),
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
        ("a ledger status field", "emitted `status`", |doc| {
            doc["status"] = json!("advisory")
        }),
        ("no packet", "below minItems", |doc| {
            doc["packets"] = json!([])
        }),
    ];
    for (label, reason, mutate) in cases {
        let mut mutated = start.clone();
        mutate(&mut mutated);
        match conforms(&mutated, &schema, label) {
            Ok(()) => return Err(format!("the gap start schema accepted {label}")),
            Err(error) if error.contains(reason) => {}
            Err(error) => {
                return Err(format!(
                    "the gap start schema refused {label} for another reason (wanted `{reason}`): {error}"
                ));
            }
        }
    }
    // The TypeScript run's real cache guidance is accepted; an empty one is
    // not.
    conforms(&documents.typescript, &schema, "typescript")?;
    let mut empty = documents.typescript.clone();
    empty["repair_attempt"]["test_runner_cache_guidance"] = json!("");
    match conforms(&empty, &schema, "empty cache guidance") {
        Err(error) if error.contains("shorter than minLength") => Ok(()),
        other => Err(format!("empty cache guidance was not refused: {other:?}")),
    }
}
