//! #15249: every command that takes `--root` refuses a missing root with the
//! shared `<command> root X is not a directory; pass the directory that
//! contains the workspace ...` wording, naming the command actually run,
//! exit 2, and before it writes or blames another tool.

use super::{ignore_remove_dir_all, spawn_command, unique_temp_workspace};
use std::path::PathBuf;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        ignore_remove_dir_all(&self.0);
    }
}

/// Spelling the user runs, its shared-wording name, and the arguments that
/// would otherwise pass argv parsing (the root is appended last).
const CASES: &[(&str, &[&str])] = &[
    (
        "agent repair --phase before",
        &["agent", "repair", "--seam-id", "x"],
    ),
    ("diff", &["diff"]),
    (
        "pr-review front-panel",
        &["pr-review", "front-panel", "--pr-guidance", "guidance.json"],
    ),
    ("first-pr", &["first-pr"]),
    ("start-here", &["start-here"]),
    // `--check` takes the directory-only check (it writes nothing), but the
    // refusal wording is the same.
    ("start-here", &["start-here", "--check"]),
    ("gate check", &["gate", "check", "--base", "HEAD"]),
    (
        "reports ts-false-actionable",
        &["reports", "ts-false-actionable", "--corpus", "corpus.json"],
    ),
    (
        "receipt write",
        &[
            "receipt",
            "write",
            "--gap",
            "g",
            "--verify-command",
            "true",
            "--status",
            "passed",
        ],
    ),
    ("evidence-health", &["evidence-health"]),
    (
        "feedback record",
        &[
            "feedback",
            "record",
            "--snapshot",
            "s",
            "--reason",
            "useful_actionable",
        ],
    ),
];

#[test]
fn missing_root_is_refused_by_the_shared_wording_naming_the_command_run() -> TestResult {
    let base = unique_temp_workspace("missing-root-refusal");
    std::fs::create_dir_all(&base)?;
    let _cleanup = Cleanup(base.clone());
    let missing = base.join("nonexistent");
    let missing_text = missing.to_str().ok_or("fixture root is not UTF-8")?;

    for (name, args) in CASES {
        let mut argv: Vec<&str> = args.to_vec();
        argv.extend(["--root", missing_text]);
        let output = spawn_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&base),
            &argv,
            &[],
            None,
            Some(b""),
        )?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{name}: a missing root exits 2: {stderr}"
        );
        let expected = format!(
            "{name} root {missing_text} is not a directory; pass the directory that contains the workspace"
        );
        assert!(stderr.contains(&expected), "{name}: {stderr}");
        assert!(
            !stderr.contains("git is installed")
                && !stderr.contains("default base")
                && !stderr.contains("gate evaluate"),
            "{name}: the refusal must not blame git, the base or another command: {stderr}"
        );
    }

    // Nothing was created: not the missing root, and no report under the
    // invoking directory.
    let created: Vec<_> = std::fs::read_dir(&base)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<_, _>>()?;
    assert!(
        created.is_empty(),
        "a refused root must write nothing: {created:?}"
    );
    Ok(())
}

#[test]
fn a_file_root_is_refused_by_the_same_wording() -> TestResult {
    let base = unique_temp_workspace("file-root-refusal");
    std::fs::create_dir_all(&base)?;
    let _cleanup = Cleanup(base.clone());
    let file = base.join("Cargo.toml");
    std::fs::write(&file, b"[package]\n")?;
    let file_text = file.to_str().ok_or("fixture root is not UTF-8")?;
    let output = spawn_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&base),
        &["start-here", "--root", file_text],
        &[],
        None,
        Some(b""),
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains(&format!("start-here root {file_text} is not a directory;")),
        "{stderr}"
    );
    Ok(())
}

#[test]
fn diff_json_refuses_a_missing_root_with_a_json_envelope() -> TestResult {
    let base = unique_temp_workspace("missing-root-diff-json");
    std::fs::create_dir_all(&base)?;
    let _cleanup = Cleanup(base.clone());
    let missing = base.join("nonexistent");
    let missing_text = missing.to_str().ok_or("fixture root is not UTF-8")?;
    let output = spawn_command(
        env!("CARGO_BIN_EXE_ripr"),
        Some(&base),
        &["diff", "--json", "--root", missing_text],
        &[],
        None,
        Some(b""),
    )?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    let document: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("diff --json refusal is one JSON document ({error}): {stdout}"))?;
    // Search the decoded strings, not the serialized document: JSON escapes
    // each `\` of a Windows path, so the native path is not a substring of
    // the serialized text there.
    let mut strings = Vec::new();
    collect_strings(&document, &mut strings);
    let says = |needle: &str| strings.iter().any(|text| text.contains(needle));
    assert!(says("repository_root_unusable"), "{stdout}");
    assert!(
        says(&format!("diff root {missing_text} is not a directory")),
        "{stdout}"
    );
    assert!(!says("default base"), "{stdout}");
    Ok(())
}

/// Every string value in `value`, at any depth.
fn collect_strings<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a str>) {
    match value {
        serde_json::Value::String(text) => out.push(text),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_strings(item, out);
            }
        }
        serde_json::Value::Object(fields) => {
            for field in fields.values() {
                collect_strings(field, out);
            }
        }
        _ => {}
    }
}

/// The root refusal for `first-pr` / `start-here` is the directory check
/// alone: an unrelated external `target` link must not block composing a
/// packet into an explicit, independent `--out-dir`.
#[cfg(unix)]
#[test]
fn first_pr_with_external_target_link_writes_an_explicit_out_dir() -> TestResult {
    let base = unique_temp_workspace("first-pr-external-target");
    let _cleanup = Cleanup(base.clone());
    let repo = base.join("repo");
    let outside = base.join("shared-build");
    std::fs::create_dir_all(&repo)?;
    std::fs::create_dir_all(&outside)?;
    std::os::unix::fs::symlink(&outside, repo.join("target"))?;
    let repo_text = repo.to_str().ok_or("fixture root is not UTF-8")?;

    for command in ["first-pr", "start-here"] {
        let packets = base.join(format!("packets-{command}"));
        let packets_text = packets.to_str().ok_or("fixture out dir is not UTF-8")?;
        let output = spawn_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&base),
            &[
                command,
                "--root",
                repo_text,
                "--base",
                "HEAD",
                "--out-dir",
                packets_text,
            ],
            &[],
            None,
            Some(b""),
        )?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("resolves outside the workspace"),
            "{command}: an unused target link must not refuse the run: {stderr}"
        );
        assert!(
            packets.join("start-here.json").is_file(),
            "{command}: the packet lands in --out-dir (exit {:?}): {stderr}",
            output.status.code()
        );
        let outside_entries: Vec<_> = std::fs::read_dir(&outside)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<Result<_, _>>()?;
        assert!(
            outside_entries.is_empty(),
            "{command}: nothing is written through the link: {outside_entries:?}"
        );
    }
    Ok(())
}

/// Commands with no report envelope of their own. Under their JSON spelling
/// a missing `--root` is the shared `cli_refusal` document on stdout, as
/// `cache status` already was (#15260), instead of empty stdout. The spelling
/// the user runs, its shared-wording name, and the arguments that would
/// otherwise pass argv parsing (`--root` is appended last).
const JSON_CASES: &[(&str, &[&str])] = &[
    ("agent card", &["agent", "card", "--seam-id", "x", "--json"]),
    (
        "agent start",
        &["agent", "start", "--seam-id", "x", "--json"],
    ),
    ("agent stub", &["agent", "stub", "--seam-id", "x", "--json"]),
    ("agent status", &["agent", "status", "--json"]),
    (
        "agent review-summary",
        &["agent", "review-summary", "--json"],
    ),
    (
        "agent repair --phase before",
        &["agent", "repair", "--seam-id", "x", "--json"],
    ),
    (
        "agent receipt",
        &[
            "agent",
            "receipt",
            "--seam-id",
            "x",
            "--verify-json",
            "v.json",
            "--json",
        ],
    ),
    (
        "swarm ingest",
        &["swarm", "ingest", "--result", "r.json", "--json"],
    ),
    ("swarm queue", &["swarm", "queue", "--json"]),
    ("feedback export", &["feedback", "export", "--json"]),
    (
        "feedback record",
        &[
            "feedback",
            "record",
            "--snapshot",
            "s",
            "--reason",
            "useful_actionable",
            "--json",
        ],
    ),
    ("repair", &["repair", "--json"]),
    ("continue", &["continue", "--json"]),
    // `status` names the command typed, not the shared `agent status` body.
    ("status", &["status", "--json"]),
    ("pilot", &["pilot", "--format", "json"]),
];

#[test]
fn json_commands_refuse_a_missing_root_with_one_cli_refusal_document() -> TestResult {
    let base = unique_temp_workspace("missing-root-json-refusal");
    std::fs::create_dir_all(&base)?;
    let _cleanup = Cleanup(base.clone());
    let missing = base.join("nonexistent");
    let missing_text = missing.to_str().ok_or("fixture root is not UTF-8")?;

    for (name, args) in JSON_CASES {
        let mut argv: Vec<&str> = args.to_vec();
        argv.extend(["--root", missing_text]);
        let output = spawn_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&base),
            &argv,
            &[],
            None,
            Some(b""),
        )?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{name}: {stderr}");
        let expected = format!("{name} root {missing_text} is not a directory;");
        assert!(stderr.contains(&expected), "{name}: {stderr}");
        // One document: `from_str` rejects trailing content.
        let document: serde_json::Value = serde_json::from_str(&stdout).map_err(|error| {
            format!("{name}: stdout is one JSON refusal document ({error}): {stdout:?}")
        })?;
        assert_eq!(document["status"], "refused", "{name}: {document}");
        assert_eq!(
            document["error"]["code"], "input_unusable",
            "{name}: {document}"
        );
        assert_eq!(
            document["error"]["token"], missing_text,
            "{name}: {document}"
        );
        let message = document["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(&expected), "{name}: {document}");
        let next = document["error"]["next"]["command"]
            .as_str()
            .unwrap_or_default();
        let first_word = name.split(' ').next().unwrap_or_default();
        assert!(
            next.starts_with(&format!("ripr {first_word}")) && next.ends_with("--help"),
            "{name}: next names the command's help: {document}"
        );

        // Without the JSON spelling stdout stays empty and the prose is
        // unchanged. `agent receipt` has no human spelling.
        if *name == "agent receipt" {
            continue;
        }
        let human_argv: Vec<&str> = argv
            .iter()
            .copied()
            .filter(|arg| *arg != "--json")
            .collect();
        let human_argv: Vec<&str> = if *name == "pilot" {
            vec!["pilot", "--root", missing_text]
        } else {
            human_argv
        };
        let human = spawn_command(
            env!("CARGO_BIN_EXE_ripr"),
            Some(&base),
            &human_argv,
            &[],
            None,
            Some(b""),
        )?;
        let human_stderr = String::from_utf8_lossy(&human.stderr);
        assert_eq!(human.status.code(), Some(2), "{name}: {human_stderr}");
        assert!(human.stdout.is_empty(), "{name}: human stdout stays empty");
        assert!(human_stderr.contains(&expected), "{name}: {human_stderr}");
    }
    assert!(
        !missing.exists(),
        "a refused root must not be created by any command"
    );
    Ok(())
}
