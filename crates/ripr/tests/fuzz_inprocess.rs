//! In-process panic and hang freedom for the diff, config and language
//! front-ends (#11439).
//!
//! `fuzz_panic_freedom` runs `ripr check` as a child process per case, which
//! contains stack-overflow aborts but costs tens of milliseconds of process
//! start per case. This suite drives the same CLI adapter in-process
//! ([`ripr::cli::run`]) on a worker thread with the CLI's 8 MiB stack, so
//! more mutated inputs fit in the same wall-clock budget (3,000 cases per
//! property ran in about five minutes on a debug build). Rust analysis still
//! starts `cargo metadata`, so the case deadline stays generous.
//! The mutated diff, `ripr.toml` and Rust, Python and TypeScript sources are
//! the proptest input. An `Err` is a fine answer for hostile input; a panic,
//! a pass that exceeds the case deadline, or an abort (which ends the test
//! binary and names the failing test) is the finding.
//!
//! The default case count is small so the required test run stays cheap. The
//! scheduled and manual `fuzz.yml` workflow raises it with `PROPTEST_CASES`.
//! Run longer locally with `PROPTEST_CASES=5000 cargo test -p ripr --test
//! fuzz_inprocess`.

use proptest::prelude::*;
use proptest::test_runner::Config;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const CASE_DEADLINE: Duration = Duration::from_mins(3);
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;
const MAX_INPUT_BYTES: usize = 200_000;
const DEFAULT_CASES: u32 = 24;

const CARGO_TOML: &str =
    "[package]\nname = \"fuzz-subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";
#[cfg(feature = "lang-python")]
const PYPROJECT_TOML: &str = "[project]\nname = \"fuzz-subject\"\nversion = \"0.0.0\"\n";
#[cfg(feature = "lang-typescript")]
const PACKAGE_JSON: &str = "{\"name\":\"fuzz-subject\",\"version\":\"0.0.0\"}\n";

const RUST_OLD: &str = "pub fn price(amount: u64, years: u32) -> u64 {\n    if years >= 5 && amount > 100 {\n        amount - amount * 5 / 100\n    } else {\n        match amount { 0 => 0, _ => amount }\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn discounts() {\n        assert_eq!(price(200, 5), 190);\n    }\n}\n";
const RUST_NEW: &str = "pub fn price(amount: u64, years: u32) -> u64 {\n    if years >= 4 && amount >= 100 {\n        amount - amount * 6 / 100\n    } else {\n        match amount { 0 => 0, _ => amount }\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn discounts() {\n        assert_eq!(price(200, 5), 190);\n    }\n}\n";

#[cfg(feature = "lang-python")]
const PYTHON_OLD: &str = "def price(amount, years):\n    if years >= 5 and amount > 100:\n        return amount - amount * 5 // 100\n    return amount\n\n\ndef test_discounts():\n    assert price(200, 5) == 190\n";
#[cfg(feature = "lang-python")]
const PYTHON_NEW: &str = "def price(amount, years):\n    if years >= 4 and amount >= 100:\n        return amount - amount * 6 // 100\n    return amount\n\n\ndef test_discounts():\n    assert price(200, 5) == 190\n";

#[cfg(feature = "lang-typescript")]
const TS_OLD: &str = "export function price(amount: number, years: number): number {\n  if (years >= 5 && amount > 100) {\n    return amount - amount * 0.05;\n  }\n  return amount;\n}\n\ntest(\"discounts\", () => {\n  expect(price(200, 5)).toBe(190);\n});\n";
#[cfg(feature = "lang-typescript")]
const TS_NEW: &str = "export function price(amount: number, years: number): number {\n  if (years >= 4 && amount >= 100) {\n    return amount - amount * 0.06;\n  }\n  return amount;\n}\n\ntest(\"discounts\", () => {\n  expect(price(200, 5)).toBe(190);\n});\n";

const CONFIG_SEED_TAIL: &str = "\n[analysis]\ninclude_unchanged_tests = true\n\n[suppressions]\npaths = [\"target/**\", \"**/generated/**\"]\n\n[output]\nformat = \"human\"\n";

/// Tokens that most often split a parser's idea of "inside a string".
const TOKENS: &[&[u8]] = &[
    b"{",
    b"}",
    b"(",
    b")",
    b"[",
    b"]",
    b"<",
    b">",
    b"\"",
    b"'",
    b"`",
    b"r#\"",
    b"\"#",
    b"/*",
    b"*/",
    b"//",
    b"\\",
    b"\n",
    b"\r\n",
    b"\xff\xfe",
    b"\0",
    b"macro_rules!",
    b"#[",
    b"::",
    b"=>",
    b"..=",
    b"|",
    b"async ",
    b"b'",
    b"\xe2\x80\xae",
    b"f\"{",
    b"${",
    b"\"\"\"",
    b"'''",
    b"@@ -1,1 +1,1 @@",
    b"@@ -0,0 +4294967295,9 @@",
    b"@@ -18446744073709551615,2 +1,1 @@",
    b"\n+++ b/x\n",
    b"\n--- a/x\n",
    b"\ndiff --git a/x b/x\nrename from ",
    b"\nBinary files a/x and b/x differ\n",
    b"\n\\ No newline at end of file\n",
    b"[[",
    b"]]",
    b"\"\"\"",
    b"= ",
    b"1e999",
    b"-9223372036854775809",
    // Repeat units: a run of one of these (edit kind 5) builds a long
    // chain or a deep nest on one line, the shape behind #14096.
    b" + 1",
    b" && a > 1",
    b".min(3)",
    b" as u64",
    b" else if a == 1 { 1 }",
    b"match a { 0 => 0, _ => ",
    b"if a > 1 { ",
    b" and a > 1",
    b"not ",
    b"lambda: ",
    b" for _ in [1]",
    b"?.b",
    b"${a}",
    b"() => ",
    // Git extended headers (#17443 fuzz pass): mode, rename/copy, binary,
    // symlink and submodule sections, and C-quoted paths.
    b"\nold mode 100644\nnew mode 100755\n",
    b"\nnew file mode 160000\n",
    b"\nnew file mode 120000\n",
    b"\ndeleted file mode 100644\n",
    b"\nsimilarity index 101%\n",
    b"\ncopy from ",
    b"\ncopy to ",
    b"\nrename to ",
    b"\nGIT binary patch\nliteral 0\n",
    b"\"b/sp ace\\303\\251.rs\"",
    b"\nSubproject commit 0123456789abcdef0123456789abcdef01234567-dirty\n",
    b"\ndiff --cc x\n@@@ -1,1 -1,1 +1,1 @@@\n",
    // JSON shapes for the agent, receipt and gate inputs.
    b"{\"kind\":",
    b"null",
    b"18446744073709551616",
    b"\"gap:\"",
];

/// One edit: `(kind, position, token, repeat)`, all reduced modulo the input.
type Edit = (u8, u32, u8, u16);

fn edits() -> impl Strategy<Value = Vec<Edit>> {
    prop::collection::vec((0u8..7, any::<u32>(), any::<u8>(), 0u16..1_500), 1..6)
}

fn apply(seed: &[u8], edits: &[Edit]) -> Vec<u8> {
    let mut data = seed.to_vec();
    for &(kind, position, token, repeat) in edits {
        if data.is_empty() {
            data.push(b'x');
        }
        let at = position as usize % data.len();
        let token = TOKENS[token as usize % TOKENS.len()];
        match kind {
            0 => data[at] = token[0],
            1 => {
                let end = (at + 1 + repeat as usize % 200).min(data.len());
                data.drain(at..end);
            }
            2 => {
                data.splice(at..at, token.iter().copied());
            }
            3 => {
                let end = (at + 1 + repeat as usize % 300).min(data.len());
                let copy = data[at..end].to_vec();
                data.splice(at..at, copy);
            }
            4 => data.truncate(at),
            5 => {
                let run: Vec<u8> = token
                    .iter()
                    .copied()
                    .cycle()
                    .take(token.len() * (repeat as usize % 1_000 + 20))
                    .collect();
                data.splice(at..at, run);
            }
            _ => {
                let run = vec![b'('; repeat as usize % 3_000 + 50];
                data.splice(at..at, run);
            }
        }
        data.truncate(MAX_INPUT_BYTES);
    }
    data
}

/// Unified diff that replaces `old` with `new` as one hunk.
fn replace_diff(path: &str, old: &str, new: &[u8]) -> Vec<u8> {
    let mut new_lines: Vec<&[u8]> = new.split(|byte| *byte == b'\n').collect();
    // A trailing newline ends the last line; it does not start an empty added
    // line past the end of the file, which no real diff carries.
    if new_lines.len() > 1 && new_lines.last().is_some_and(|last| last.is_empty()) {
        new_lines.pop();
    }
    let mut diff = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n",
        old.lines().count(),
        new_lines.len()
    )
    .into_bytes();
    for line in old.lines() {
        diff.push(b'-');
        diff.extend_from_slice(line.as_bytes());
        diff.push(b'\n');
    }
    for line in new_lines {
        diff.push(b'+');
        diff.extend_from_slice(line);
        diff.push(b'\n');
    }
    diff
}

struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn create(files: &[(&str, &[u8])]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-fuzz-inprocess-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let workspace = Self { root };
        for (name, content) in files {
            let path = workspace.root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
            }
            std::fs::write(&path, content)
                .map_err(|error| format!("write {} failed: {error}", path.display()))?;
        }
        Ok(workspace)
    }

    /// The `ripr check` command line. Driving the CLI adapter in-process is
    /// what loads `ripr.toml` and enables the Python and TypeScript preview
    /// languages; the plain library entry point does neither.
    fn args(&self) -> Vec<String> {
        let root = self.root.display().to_string();
        let diff = self.root.join("fuzz.diff").display().to_string();
        ["ripr", "check", "--quiet", "--mode", "ready", "--root"]
            .iter()
            .map(|arg| (*arg).to_string())
            .chain([root, "--diff".to_string(), diff])
            .collect()
    }

    /// Runs one check on a worker thread. `Ok(())` covers both a result and a
    /// clean error; a panic or a missed deadline is `Err`. On a missed
    /// deadline the worker is left detached; it cannot keep the test binary
    /// alive, and the failing input bytes are already in the message.
    fn check_within_deadline(&self) -> Result<(), String> {
        self.check_within(CASE_DEADLINE, &[]).map(|_answer| ())
    }

    /// As [`Self::check_within_deadline`] with a chosen deadline and extra
    /// arguments, keeping the check's own answer: `Ok(Err(_))` is a clean
    /// refusal.
    fn check_within(
        &self,
        deadline: Duration,
        extra_args: &[String],
    ) -> Result<Result<(), String>, String> {
        let mut args = self.args();
        args.extend(extra_args.iter().cloned());
        run_within(args, deadline)
    }
}

/// Runs one CLI command line on a worker thread with the CLI's stack.
/// `Ok(Err(_))` is a clean refusal; a panic or a missed deadline is `Err`.
fn run_within(args: Vec<String>, deadline: Duration) -> Result<Result<(), String>, String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new()
        .stack_size(WORKER_STACK_BYTES)
        .spawn(move || {
            let _ = sender.send(ripr::cli::run(args).map_err(|error| error.to_string()));
        })
        .map_err(|error| format!("spawn worker failed: {error}"))?;
    match receiver.recv_timeout(deadline) {
        Ok(answer) => {
            let _ = worker.join();
            Ok(answer)
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "check exceeded {}s (hang or runaway pass)",
            deadline.as_secs()
        )),
        // The sender dropped without a result: the worker panicked.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => match worker.join() {
            Err(payload) => Err(format!(
                "check panicked: {}",
                panic_message(payload.as_ref())
            )),
            Ok(()) => Err("worker ended without a result".to_string()),
        },
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".to_string())
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn config() -> Config {
    Config {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_CASES),
        failure_persistence: Some(Box::new(proptest::test_runner::FileFailurePersistence::Off)),
        ..Config::default()
    }
}

/// `ripr.toml` enabling every language this build compiles in. Naming a
/// language the build lacks is a config error, so a restricted build would
/// otherwise refuse every case before any parser ran.
fn languages_toml() -> String {
    let mut enabled = vec!["\"rust\""];
    if cfg!(feature = "lang-python") {
        enabled.push("\"python\"");
    }
    if cfg!(feature = "lang-typescript") {
        enabled.push("\"typescript\"");
    }
    format!("[languages]\nenabled = [{}]\n", enabled.join(", "))
}

fn source_case(
    manifest: (&str, &str),
    path: &str,
    old: &str,
    new: &str,
    edits: &[Edit],
) -> Result<(), TestCaseError> {
    let mutated = apply(new.as_bytes(), edits);
    let diff = replace_diff(path, old, &mutated);
    let workspace = Workspace::create(&[
        (manifest.0, manifest.1.as_bytes()),
        (path, &mutated),
        ("ripr.toml", languages_toml().as_bytes()),
        ("fuzz.diff", &diff),
    ])
    .map_err(TestCaseError::fail)?;
    workspace
        .check_within_deadline()
        .map_err(|error| TestCaseError::fail(format!("{error}\nsource bytes: {mutated:?}")))
}

/// A git-shaped diff with every extended-header section the parser and the
/// diff loader special-case (#17443 fuzz pass): a modified file, a rename
/// with an edit, a copy, a mode-only change, a binary file, a new and a
/// deleted file, a symlink, a submodule and a C-quoted non-ASCII path. Only
/// `src/lib.rs` carries the behavior change the reach test requires.
const EXT_DIFF: &str = concat!(
    "diff --git a/src/lib.rs b/src/lib.rs\n",
    "index 1111111..2222222 100644\n",
    "--- a/src/lib.rs\n",
    "+++ b/src/lib.rs\n",
    "@@ -1,3 +1,3 @@\n",
    " pub fn price(amount: u64, years: u32) -> u64 {\n",
    "-    if years >= 5 && amount > 100 {\n",
    "+    if years >= 4 && amount >= 100 {\n",
    "         amount - amount * 5 / 100\n",
    "diff --git a/src/old_name.rs b/src/new_name.rs\n",
    "similarity index 90%\n",
    "rename from src/old_name.rs\n",
    "rename to src/new_name.rs\n",
    "index 3333333..4444444 100644\n",
    "--- a/src/old_name.rs\n",
    "+++ b/src/new_name.rs\n",
    "@@ -1 +1,2 @@\n",
    " pub fn renamed() -> u8 { 1 }\n",
    "+// edit\n",
    "diff --git a/src/lib.rs b/src/copied.rs\n",
    "similarity index 100%\n",
    "copy from src/lib.rs\n",
    "copy to src/copied.rs\n",
    "diff --git a/run.sh b/run.sh\n",
    "old mode 100644\n",
    "new mode 100755\n",
    "diff --git a/blob.bin b/blob.bin\n",
    "index 5555555..6666666 100644\n",
    "Binary files a/blob.bin and b/blob.bin differ\n",
    "diff --git a/src/fresh.rs b/src/fresh.rs\n",
    "new file mode 100644\n",
    "index 0000000..7777777\n",
    "--- /dev/null\n",
    "+++ b/src/fresh.rs\n",
    "@@ -0,0 +1 @@\n",
    "+pub fn fresh(a: u8) -> bool { a > 3 }\n",
    "diff --git a/src/gone.rs b/src/gone.rs\n",
    "deleted file mode 100644\n",
    "index 8888888..0000000\n",
    "--- a/src/gone.rs\n",
    "+++ /dev/null\n",
    "@@ -1 +0,0 @@\n",
    "-pub fn gone() -> u8 { 1 }\n",
    "diff --git a/src/link.rs b/src/link.rs\n",
    "new file mode 120000\n",
    "index 0000000..9999999\n",
    "--- /dev/null\n",
    "+++ b/src/link.rs\n",
    "@@ -0,0 +1 @@\n",
    "+lib.rs\n",
    "\\ No newline at end of file\n",
    "diff --git a/vendor/sub b/vendor/sub\n",
    "new file mode 160000\n",
    "index 0000000..1234567\n",
    "--- /dev/null\n",
    "+++ b/vendor/sub\n",
    "@@ -0,0 +1 @@\n",
    "+Subproject commit 1234567890abcdef1234567890abcdef12345678\n",
    "diff --git \"a/src/sp ace\\303\\251.rs\" \"b/src/sp ace\\303\\251.rs\"\n",
    "new file mode 100644\n",
    "index 0000000..aaaaaaa\n",
    "--- /dev/null\n",
    "+++ \"b/src/sp ace\\303\\251.rs\"\n",
    "@@ -0,0 +1 @@\n",
    "+pub fn spaced() {}\n",
);

/// The new-side tree [`EXT_DIFF`] describes.
fn ext_diff_files() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("Cargo.toml", CARGO_TOML.as_bytes()),
        ("src/lib.rs", RUST_NEW.as_bytes()),
        (
            "src/new_name.rs",
            b"pub fn renamed() -> u8 { 1 }\n// edit\n",
        ),
        ("src/copied.rs", RUST_NEW.as_bytes()),
        ("run.sh", b"#!/bin/sh\n"),
        ("blob.bin", b"\0\x02new\0binary\xfe"),
        ("src/fresh.rs", b"pub fn fresh(a: u8) -> bool { a > 3 }\n"),
        ("src/link.rs", b"lib.rs"),
        ("src/sp ace\u{e9}.rs", b"pub fn spaced() {}\n"),
    ]
}

/// A canonical repair receipt as `ripr receipt write` emits it.
const RECEIPT_SEED: &str = r#"{
  "canonical_gap_id": "gap:4b5fdc1a2a157b0d",
  "current_head": "e1c5d690cbe480a382e850ddf94e1ddce670227d",
  "kind": "receipt",
  "limits_note": "Static evidence only. Receipt records what was run; does not certify semantic correctness.",
  "packet_id": null,
  "packet_id_available": false,
  "schema_version": "0.1",
  "tool": "ripr",
  "verify_command": "cargo test",
  "verify_status": "passed",
  "written_at": "2026-12-08T18:20:00Z"
}
"#;

/// PR guidance from `ripr review-comments` with one policy-eligible gap.
const GUIDANCE_SEED: &str =
    include_str!("../../../fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json");

/// Structural JSON mutation for the artifact inputs: a byte edit almost
/// always yields a parse refusal, so most edits instead rewrite one node of
/// the parsed document (chosen by position) and re-serialize it, reaching
/// the typed validators behind the parser. Edit kind 6 stays a byte edit.
fn mutate_json(seed: &str, edits: &[Edit]) -> Vec<u8> {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(seed) else {
        return apply(seed.as_bytes(), edits);
    };
    let mut bytes_edits = Vec::new();
    for &(kind, position, token, repeat) in edits {
        if kind == 6 {
            bytes_edits.push((kind % 6, position, token, repeat));
            continue;
        }
        let count = json_node_count(&value);
        let mut target = position as usize % count;
        mutate_json_node(&mut value, &mut target, kind, token, repeat);
    }
    let mut rendered = serde_json::to_vec_pretty(&value).unwrap_or_default();
    rendered.truncate(MAX_INPUT_BYTES);
    apply(&rendered, &bytes_edits)
}

/// Largest array the repetition edit still grows.
const MAX_JSON_ARRAY_ITEMS: usize = 1_000;

fn json_node_count(value: &serde_json::Value) -> usize {
    1 + match value {
        serde_json::Value::Array(items) => items.iter().map(json_node_count).sum(),
        serde_json::Value::Object(map) => map.values().map(json_node_count).sum(),
        _ => 0,
    }
}

/// Leaf values that probe type, range and identity checks.
fn json_leaf(token: u8, repeat: u16) -> serde_json::Value {
    use serde_json::json;
    match token % 12 {
        0 => serde_json::Value::Null,
        1 => json!(true),
        2 => json!(u64::MAX),
        3 => json!(i64::MIN),
        4 => json!(-1),
        5 => json!(1.5e308),
        6 => json!(""),
        7 => json!("../../../etc/passwd"),
        8 => json!("gap:\u{202e}\u{e9}\u{94d}"),
        9 => json!("x".repeat(repeat as usize * 40)),
        10 => json!([]),
        _ => json!({}),
    }
}

fn mutate_json_node(
    value: &mut serde_json::Value,
    target: &mut usize,
    kind: u8,
    token: u8,
    repeat: u16,
) -> bool {
    use serde_json::Value;
    if *target == 0 {
        match (kind, &mut *value) {
            (1, Value::Object(map)) if !map.is_empty() => {
                let key = map.keys().nth(token as usize % map.len()).cloned();
                if let Some(key) = key {
                    map.remove(&key);
                }
            }
            // Repetition is skipped once the document is large, so stacked
            // edits cannot multiply it far past the input cap in memory.
            (3, Value::Array(items)) if !items.is_empty() && items.len() < MAX_JSON_ARRAY_ITEMS => {
                let item = items[token as usize % items.len()].clone();
                items.extend(std::iter::repeat_n(item, repeat as usize % 300 + 1));
            }
            (4, Value::String(text)) => {
                let cut = text
                    .char_indices()
                    .map(|(index, _)| index)
                    .nth(repeat as usize % (text.chars().count() + 1))
                    .unwrap_or(text.len());
                text.insert_str(cut, "\u{e9}\0\u{202e}");
            }
            (5, _) => {
                let mut nested = value.take();
                for _ in 0..repeat % 200 {
                    nested = Value::Array(vec![nested]);
                }
                *value = nested;
            }
            _ => *value = json_leaf(token, repeat),
        }
        return true;
    }
    *target -= 1;
    match value {
        Value::Array(items) => items
            .iter_mut()
            .any(|item| mutate_json_node(item, target, kind, token, repeat)),
        Value::Object(map) => map
            .values_mut()
            .any(|item| mutate_json_node(item, target, kind, token, repeat)),
        _ => false,
    }
}

/// Runs `args` (with `{path}` replaced by the mutated input's path) inside
/// a scratch directory holding `input` as `input.json`.
fn artifact_case(name: &str, input: &[u8], args: &[&str]) -> Result<(), TestCaseError> {
    let workspace = Workspace::create(&[("input.json", input)]).map_err(TestCaseError::fail)?;
    let path = workspace.root.join("input.json").display().to_string();
    let out = workspace.root.join("out.json").display().to_string();
    let root = workspace.root.display().to_string();
    let args = std::iter::once("ripr".to_string())
        .chain(args.iter().map(|arg| {
            arg.replace("{path}", &path)
                .replace("{out}", &out)
                .replace("{root}", &root)
        }))
        .collect();
    run_within(args, CASE_DEADLINE)
        .map(|_answer| ())
        .map_err(|error| {
            TestCaseError::fail(format!(
                "{name}: {error}\ninput: {}",
                String::from_utf8_lossy(input)
            ))
        })
}

const RECEIPT_CHECK_ARGS: &[&str] = &["receipt", "check", "--path", "{path}", "--json"];
const GATE_EVALUATE_ARGS: &[&str] = &[
    "gate",
    "evaluate",
    "--root",
    "{root}",
    "--pr-guidance",
    "{path}",
    "--mode",
    "acknowledgeable",
    "--out",
    "{out}",
];

proptest! {
    #![proptest_config(config())]

    #[test]
    fn rust_sources_never_panic_or_hang(edits in edits()) {
        source_case(("Cargo.toml", CARGO_TOML), "src/lib.rs", RUST_OLD, RUST_NEW, &edits)?;
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_sources_never_panic_or_hang(edits in edits()) {
        source_case(("pyproject.toml", PYPROJECT_TOML), "pkg/account.py", PYTHON_OLD, PYTHON_NEW, &edits)?;
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn typescript_sources_never_panic_or_hang(edits in edits()) {
        source_case(("package.json", PACKAGE_JSON), "src/index.ts", TS_OLD, TS_NEW, &edits)?;
    }

    #[test]
    fn hostile_diffs_never_panic_or_hang(edits in edits()) {
        let clean = replace_diff("src/lib.rs", RUST_OLD, RUST_NEW.as_bytes());
        let diff = apply(&clean, &edits);
        let workspace = Workspace::create(&[
            ("Cargo.toml", CARGO_TOML.as_bytes()),
            ("src/lib.rs", RUST_NEW.as_bytes()),
            ("ripr.toml", languages_toml().as_bytes()),
            ("fuzz.diff", &diff),
        ]).map_err(TestCaseError::fail)?;
        workspace
            .check_within_deadline()
            .map_err(|error| TestCaseError::fail(format!("{error}\ndiff bytes: {diff:?}")))?;
    }

    #[test]
    fn extended_header_diffs_never_panic_or_hang(edits in edits()) {
        let diff = apply(EXT_DIFF.as_bytes(), &edits);
        let mut files = ext_diff_files();
        files.push(("ripr.toml", b"[languages]\nenabled = [\"rust\"]\n"));
        files.push(("fuzz.diff", &diff));
        let workspace = Workspace::create(&files).map_err(TestCaseError::fail)?;
        workspace
            .check_within_deadline()
            .map_err(|error| TestCaseError::fail(format!("{error}\ndiff bytes: {diff:?}")))?;
    }

    #[test]
    fn hostile_receipts_never_panic_or_hang(edits in edits()) {
        artifact_case("receipt check", &mutate_json(RECEIPT_SEED, &edits), RECEIPT_CHECK_ARGS)?;
    }

    #[test]
    fn hostile_pr_guidance_never_panics_or_hangs(edits in edits()) {
        artifact_case("gate evaluate", &mutate_json(GUIDANCE_SEED, &edits), GATE_EVALUATE_ARGS)?;
    }

    #[test]
    fn hostile_config_never_panics_or_hangs(edits in edits()) {
        let config_seed = format!("{}{CONFIG_SEED_TAIL}", languages_toml());
        let config_bytes = apply(config_seed.as_bytes(), &edits);
        let diff = replace_diff("src/lib.rs", RUST_OLD, RUST_NEW.as_bytes());
        let workspace = Workspace::create(&[
            ("Cargo.toml", CARGO_TOML.as_bytes()),
            ("src/lib.rs", RUST_NEW.as_bytes()),
            ("ripr.toml", &config_bytes),
            ("fuzz.diff", &diff),
        ]).map_err(TestCaseError::fail)?;
        workspace
            .check_within_deadline()
            .map_err(|error| TestCaseError::fail(format!("{error}\nconfig bytes: {config_bytes:?}")))?;
    }
}

/// The unmutated artifact seeds must get past parsing into the typed
/// validators: the receipt checks as valid, the guidance yields a blocked
/// gate decision for its one gap, and the extended-header diff still
/// reports the `src/lib.rs` change. Otherwise the properties above could
/// pass by refusing every case at the first byte.
#[test]
fn unmutated_artifact_and_extended_diff_seeds_reach_validation() -> Result<(), String> {
    let workspace = Workspace::create(&[("input.json", RECEIPT_SEED.as_bytes())])?;
    let path = workspace.root.join("input.json").display().to_string();
    ripr::cli::run(
        ["ripr", "receipt", "check", "--path", &path]
            .iter()
            .map(|arg| (*arg).to_string())
            .collect(),
    )
    .map_err(|error| format!("receipt seed refused: {error}"))?;

    let workspace = Workspace::create(&[("input.json", GUIDANCE_SEED.as_bytes())])?;
    let out = workspace.root.join("out.json");
    let args: Vec<String> = GATE_EVALUATE_ARGS
        .iter()
        .map(|arg| {
            arg.replace(
                "{path}",
                &workspace.root.join("input.json").display().to_string(),
            )
            .replace("{out}", &out.display().to_string())
            .replace("{root}", &workspace.root.display().to_string())
        })
        .collect();
    // A blocked decision is reported as an error exit; the decision file is
    // the oracle.
    let _ = ripr::cli::run(std::iter::once("ripr".to_string()).chain(args).collect());
    let text = std::fs::read_to_string(&out).map_err(|error| format!("gate out: {error}"))?;
    let decision: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("gate out JSON: {error}"))?;
    if decision["status"] != "blocked" || decision["summary"]["blocking"] != 1 {
        return Err(format!(
            "guidance seed did not reach a blocked decision: {decision}"
        ));
    }

    let mut files = ext_diff_files();
    files.push(("ripr.toml", b"[languages]\nenabled = [\"rust\"]\n"));
    files.push(("fuzz.diff", EXT_DIFF.as_bytes()));
    let workspace = Workspace::create(&files)?;
    let artifact = workspace.root.join("artifact.json");
    let mut args = workspace.args();
    args.push("--write-artifact".to_string());
    args.push(artifact.display().to_string());
    ripr::cli::run(args).map_err(|error| format!("extended diff seed refused: {error}"))?;
    let text = std::fs::read_to_string(&artifact)
        .map_err(|error| format!("read check artifact failed: {error}"))?;
    let report: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| format!("check artifact JSON: {error}"))?;
    let reached = report["findings"].as_array().is_some_and(|findings| {
        findings.iter().any(|finding| {
            finding["probe"]["location"]["file"]
                .as_str()
                .is_some_and(|file| file.replace('\\', "/").ends_with("src/lib.rs"))
        })
    });
    if !reached {
        return Err(format!(
            "extended diff seed produced no src/lib.rs finding: {report}"
        ));
    }
    Ok(())
}

/// The structural JSON mutator must change the seed and keep it bounded.
#[test]
fn json_mutations_change_the_seed() {
    // Compare with the seed as the mutator re-renders it, so the check is
    // not satisfied by serialization alone.
    let rendered = mutate_json(RECEIPT_SEED, &[]);
    assert_ne!(
        rendered,
        RECEIPT_SEED.as_bytes(),
        "the raw seed is not the baseline"
    );
    let changed = (0u8..6)
        .filter(|&kind| mutate_json(RECEIPT_SEED, &[(kind, 3, 2, 5)]) != rendered)
        .count();
    assert!(
        changed >= 5,
        "only {changed} of 6 structural edit kinds changed the seed"
    );
    let nested = mutate_json(RECEIPT_SEED, &[(5, 0, 0, 199)]);
    assert!(nested.len() < MAX_INPUT_BYTES);
    // Five stacked repetitions of a guidance array stay under the byte cap
    // by the item cap alone, so `truncate` (which would break the JSON)
    // never has to act. The position is found, not assumed, so the edit
    // really lands on an array.
    let baseline = mutate_json(GUIDANCE_SEED, &[]);
    let position = (0..json_node_count(&serde_json::from_str(GUIDANCE_SEED).unwrap_or_default()))
        .map(|p| u32::try_from(p).unwrap_or(u32::MAX))
        .find(|&p| mutate_json(GUIDANCE_SEED, &[(3, p, 0, 299)]).len() > baseline.len());
    assert!(position.is_some(), "no array node in the guidance seed");
    let position = position.unwrap_or_default();
    let grown = mutate_json(GUIDANCE_SEED, &[(3, position, 0, 299); 5]);
    assert!(
        grown.len() > baseline.len() && grown.len() < MAX_INPUT_BYTES,
        "repetition must grow the seed and stay under the truncation cap: {} bytes",
        grown.len()
    );
    assert!(
        serde_json::from_slice::<serde_json::Value>(&grown).is_ok(),
        "the grown document must still be valid JSON"
    );
}

/// Each unmutated seed must reach its language front-end through the same
/// CLI path the properties use and produce at least one finding for that
/// language and file, and a broken config must be refused. Otherwise every
/// property above could pass by failing, or returning early, before any
/// parser ran, or without the config ever being read. Findings are read from
/// the `--write-artifact` file because the report itself goes to stdout.
#[test]
fn unmutated_seeds_reach_analysis_and_config_is_consumed() -> Result<(), String> {
    let cases: Vec<(&str, &str, &str, &str, &str, &str)> = vec![
        (
            "rust",
            "Cargo.toml",
            CARGO_TOML,
            "src/lib.rs",
            RUST_OLD,
            RUST_NEW,
        ),
        #[cfg(feature = "lang-python")]
        (
            "python",
            "pyproject.toml",
            PYPROJECT_TOML,
            "pkg/account.py",
            PYTHON_OLD,
            PYTHON_NEW,
        ),
        #[cfg(feature = "lang-typescript")]
        (
            "typescript",
            "package.json",
            PACKAGE_JSON,
            "src/index.ts",
            TS_OLD,
            TS_NEW,
        ),
    ];
    for (language, manifest, manifest_body, path, old, new) in cases {
        let diff = replace_diff(path, old, new.as_bytes());
        let workspace = Workspace::create(&[
            (manifest, manifest_body.as_bytes()),
            (path, new.as_bytes()),
            ("ripr.toml", languages_toml().as_bytes()),
            ("fuzz.diff", &diff),
        ])?;
        let artifact = workspace.root.join("artifact.json");
        let mut args = workspace.args();
        args.push("--write-artifact".to_string());
        args.push(artifact.display().to_string());
        ripr::cli::run(args).map_err(|error| format!("{path}: seed refused: {error}"))?;
        let text = std::fs::read_to_string(&artifact)
            .map_err(|error| format!("{path}: read check artifact failed: {error}"))?;
        let report: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("{path}: check artifact is not JSON: {error}"))?;
        let findings = report["findings"].as_array().ok_or_else(|| {
            format!(
                "{path}: check artifact has no findings array (schema_version {})",
                report["schema_version"]
            )
        })?;
        let reached = findings.iter().any(|finding| {
            finding["language"].as_str() == Some(language)
                && finding["probe"]["location"]["file"]
                    .as_str()
                    .is_some_and(|file| file.replace('\\', "/").ends_with(path))
        });
        if !reached {
            return Err(format!(
                "{path}: seed produced no {language} finding for the changed file ({} findings)",
                findings.len()
            ));
        }
    }

    let diff = replace_diff("src/lib.rs", RUST_OLD, RUST_NEW.as_bytes());
    let workspace = Workspace::create(&[
        ("Cargo.toml", CARGO_TOML.as_bytes()),
        ("src/lib.rs", RUST_NEW.as_bytes()),
        ("ripr.toml", b"[languages\nenabled = ["),
        ("fuzz.diff", &diff),
    ])?;
    if ripr::cli::run(workspace.args()).is_ok() {
        return Err("a malformed ripr.toml was accepted".to_string());
    }
    Ok(())
}

/// Inputs the fuzz lane found, kept as fixed cases: `(name, repeat unit,
/// repeat count, closing unit)`. Each is a function whose body is a `let`
/// followed by one very long line; the diff changes the `let` alone.
///
/// - `nested-match-one-line` (#14096): the changed-binding predicate scan
///   re-read the line once per `>`; 20,000 links (500 KB) took 18 seconds
///   in a release build and minutes in a debug build.
const LONG_LINE_REGRESSIONS: &[(&str, &str, usize, &str)] = &[(
    "nested-match-one-line",
    "match a { 0 => 0, _ => ",
    20_000,
    " }",
)];

/// A regression case must finish well inside the general case deadline:
/// each one ran in seconds once fixed and in minutes before.
const REGRESSION_DEADLINE: Duration = Duration::from_mins(1);

/// For a case whose growth another test holds and which took over half of
/// [`REGRESSION_DEADLINE`] on a busy hosted runner: this only ends a hang.
const HANG_DEADLINE: Duration = Duration::from_mins(5);

const REGRESSION_OLD_LET: &str = "    let a = amount;";
const REGRESSION_NEW_INITIALIZER: &str = "amount + u64::from(years)";

/// Each case must finish in time with the answer the slow pass exists to
/// give: the changed `let` on line 2 is reported as a predicate finding on
/// the long line 3, which the diff does not touch. A refusal, or a run that
/// skipped the changed-binding relation, would finish in time without that
/// finding.
#[test]
fn long_line_regressions_finish_within_the_deadline() -> Result<(), String> {
    for (name, unit, count, close) in LONG_LINE_REGRESSIONS {
        let source = format!(
            "pub fn price(amount: u64, years: u32) -> u64 {{\n    let a = {REGRESSION_NEW_INITIALIZER};\n    {}a{}\n}}\n",
            unit.repeat(*count),
            close.repeat(*count)
        );
        if source.lines().count() != 4 || source.len() < unit.len() * count {
            return Err(format!("{name}: fixture is not one long body line"));
        }
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-{REGRESSION_OLD_LET}\n+    let a = {REGRESSION_NEW_INITIALIZER};\n"
        );
        let workspace = Workspace::create(&[
            ("Cargo.toml", CARGO_TOML.as_bytes()),
            ("src/lib.rs", source.as_bytes()),
            ("ripr.toml", languages_toml().as_bytes()),
            ("fuzz.diff", diff.as_bytes()),
        ])?;
        let artifact = workspace.root.join("artifact.json");
        workspace
            .check_within(
                REGRESSION_DEADLINE,
                &[
                    "--write-artifact".to_string(),
                    artifact.display().to_string(),
                ],
            )
            .map_err(|error| format!("{name} ({} bytes): {error}", source.len()))?
            .map_err(|error| format!("{name}: the check refused the input: {error}"))?;
        let text = std::fs::read_to_string(&artifact)
            .map_err(|error| format!("{name}: read check artifact failed: {error}"))?;
        let report: serde_json::Value = serde_json::from_str(&text)
            .map_err(|error| format!("{name}: check artifact is not JSON: {error}"))?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("{name}: check artifact has no findings array"))?;
        let related = findings.iter().any(|finding| {
            let probe = &finding["probe"];
            probe["family"].as_str() == Some("predicate")
                && probe["location"]["line"].as_u64() == Some(3)
                && probe["after"].as_str() == Some(REGRESSION_NEW_INITIALIZER)
        });
        if !related {
            return Err(format!(
                "{name}: the changed `let` was not related to the long line ({} findings)",
                findings.len()
            ));
        }
    }
    Ok(())
}

/// The `else if` chain input the fuzz lane found (#15189): an owner whose
/// body is one `if a == 0 { 0 } else if a == 1 { 1 } ...` line of arms.
/// Every arm is a boundary seam, and each seam re-read the whole body to
/// learn that `a` is a local of `amount`, so a one-line change beside 1,900
/// arms took 8.7 seconds in a release build and far longer in debug. The
/// case keeps 1,000 arms: with the alias fix alone, 1,900 took 47 of the 60
/// deadline seconds on a hosted debug runner (merge-queue run 44677899080).
/// Each seam also re-masked the body, re-resolved the changed binding,
/// re-read the line and searched the body for its right-hand literal; those
/// passes are now answered once per owner as well, and their per-pass unit
/// tests count scans. The linear-time bound for the alias read is held by
/// `every_seam_of_a_long_owner_is_answered_in_linear_time`. This case keeps
/// the end-to-end answer bounded.
///
/// The diff changes the `let` on line 2 alone. The case must finish in time
/// with the answer the slow pass exists to give: the changed binding is
/// related to the chain on line 3 through the test that calls the owner. A
/// refusal, or a run that skipped the chain, would finish in time without
/// that finding.
#[test]
fn else_if_chain_regression_finishes_within_the_deadline() -> Result<(), String> {
    const ARMS: usize = 1_000;
    let mut chain = String::from("    if a == 0 { 0 }");
    for arm in 1..ARMS {
        chain.push_str(&format!(" else if a == {arm} {{ {arm} }}"));
    }
    chain.push_str(" else { a }");
    let source = format!(
        "pub fn price(amount: u64, years: u32) -> u64 {{\n    let a = {REGRESSION_NEW_INITIALIZER};\n{chain}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn discounts() {{\n        assert_eq!(price(5, 0), 5);\n    }}\n}}\n"
    );
    if source.lines().nth(2) != Some(chain.as_str()) {
        return Err("fixture does not hold the chain on line 3".to_string());
    }
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-{REGRESSION_OLD_LET}\n+    let a = {REGRESSION_NEW_INITIALIZER};\n"
    );
    let workspace = Workspace::create(&[
        ("Cargo.toml", CARGO_TOML.as_bytes()),
        ("src/lib.rs", source.as_bytes()),
        ("ripr.toml", languages_toml().as_bytes()),
        ("fuzz.diff", diff.as_bytes()),
    ])?;
    let artifact = workspace.root.join("artifact.json");
    workspace
        .check_within(
            REGRESSION_DEADLINE,
            &[
                "--write-artifact".to_string(),
                artifact.display().to_string(),
            ],
        )
        .map_err(|error| format!("else-if chain ({} bytes): {error}", source.len()))?
        .map_err(|error| format!("the check refused the input: {error}"))?;
    let text = std::fs::read_to_string(&artifact)
        .map_err(|error| format!("read check artifact failed: {error}"))?;
    let report: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("check artifact is not JSON: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "check artifact has no findings array".to_string())?;
    let related = findings.iter().any(|finding| {
        let probe = &finding["probe"];
        probe["family"].as_str() == Some("predicate")
            && probe["location"]["line"].as_u64() == Some(3)
            && finding["related_tests"].as_array().is_some_and(|tests| {
                tests
                    .iter()
                    .any(|test| test["name"].as_str() == Some("discounts"))
            })
    });
    if !related {
        return Err(format!(
            "the changed `let` was not related to the chain through `discounts` ({} findings)",
            findings.len()
        ));
    }
    Ok(())
}

/// The Python long-line input the fuzz lane found (#14195): a function whose
/// `return` is one comprehension with 20,000 `for` clauses (260 KB). The
/// comment-and-string lexer re-read the body for every match of a name, so
/// the check took 16 seconds in a release build and minutes in a debug build.
///
/// The lexer's growth is held by `resumed_scan_stays_linear_on_a_long_line`,
/// which leaves a slow runner far more room than this whole check can.
///
/// The diff changes the assignment on line 2 alone. The case must finish with
/// the answer the analysis exists to give: the change is reported as
/// `exposed` through the test that calls the owner. A refusal, or a run that
/// skipped the owner's body, would finish without that finding.
#[cfg(feature = "lang-python")]
#[test]
fn python_long_line_regression_finishes_within_the_deadline() -> Result<(), String> {
    const CLAUSES: usize = 20_000;
    let source = format!(
        "def price(amount, years):\n    a = amount - years\n    return [a {}]\n",
        "for _ in [1] ".repeat(CLAUSES)
    );
    if source.lines().count() != 3 || source.len() < 13 * CLAUSES {
        return Err("fixture is not one long body line".to_string());
    }
    let test =
        "from pkg.account import price\n\n\ndef test_price():\n    assert price(200, 5) == [195]\n";
    let diff = "diff --git a/pkg/account.py b/pkg/account.py\n--- a/pkg/account.py\n+++ b/pkg/account.py\n@@ -2,1 +2,1 @@\n-    a = amount\n+    a = amount - years\n";
    let workspace = Workspace::create(&[
        ("pyproject.toml", PYPROJECT_TOML.as_bytes()),
        ("pkg/account.py", source.as_bytes()),
        ("tests/test_account.py", test.as_bytes()),
        ("ripr.toml", languages_toml().as_bytes()),
        ("fuzz.diff", diff.as_bytes()),
    ])?;
    let artifact = workspace.root.join("artifact.json");
    workspace
        .check_within(
            HANG_DEADLINE,
            &[
                "--write-artifact".to_string(),
                artifact.display().to_string(),
            ],
        )
        .map_err(|error| format!("comprehension chain ({} bytes): {error}", source.len()))?
        .map_err(|error| format!("the check refused the input: {error}"))?;
    let text = std::fs::read_to_string(&artifact)
        .map_err(|error| format!("read check artifact failed: {error}"))?;
    let report: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("check artifact is not JSON: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "check artifact has no findings array".to_string())?;
    let exposed = findings.iter().any(|finding| {
        finding["class"].as_str() == Some("exposed")
            && finding["probe"]["location"]["line"].as_u64() == Some(2)
            && finding["related_tests"].as_array().is_some_and(|tests| {
                tests
                    .iter()
                    .any(|test| test["name"].as_str() == Some("test_price"))
            })
    });
    if !exposed {
        return Err(format!(
            "the changed assignment was not reported as exposed through `test_price` ({} findings)",
            findings.len()
        ));
    }
    Ok(())
}

/// A one-line change beside a large test module (#15185): tests in one
/// `#[cfg(test)]` module, each calling the changed function. Each test's name
/// scopes re-read the whole file, so 4,000 tests took 38 seconds in a release
/// build and several minutes in a debug build. Growth is judged by the text
/// the run reads, in `cli_smoke::large_test_file_work`; time is not, because
/// 2,000 tests took 48 of 60 allowed seconds on a busy hosted runner (#21393).
/// The deadline here only ends a hang.
///
/// The case must finish with the answer the analysis exists to give:
/// the changed predicate is `weakly_exposed` through the module's tests. A
/// refusal, or a run that related no tests, would finish without that finding.
#[test]
fn large_test_module_regression_finishes_within_the_deadline() -> Result<(), String> {
    const TESTS: usize = 1_000;
    let mut source = String::from(
        "pub fn price(amount: u64, years: u32) -> u64 {\n    if years > 3 { amount - 10 } else { amount }\n}\n\n#[cfg(test)]\nmod t {\n    use super::*;\n",
    );
    for at in 0..TESTS {
        source.push_str(&format!(
            "    #[test]\n    fn t{at}() {{\n        assert_eq!(price({at}, 1), {at});\n    }}\n"
        ));
    }
    source.push_str("}\n");
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if years > 2 { amount - 10 } else { amount }\n+    if years > 3 { amount - 10 } else { amount }\n";
    let workspace = Workspace::create(&[
        ("Cargo.toml", CARGO_TOML.as_bytes()),
        ("src/lib.rs", source.as_bytes()),
        ("ripr.toml", languages_toml().as_bytes()),
        ("fuzz.diff", diff.as_bytes()),
    ])?;
    let artifact = workspace.root.join("artifact.json");
    workspace
        .check_within(
            HANG_DEADLINE,
            &[
                "--write-artifact".to_string(),
                artifact.display().to_string(),
            ],
        )
        .map_err(|error| format!("large test module ({} bytes): {error}", source.len()))?
        .map_err(|error| format!("the check refused the input: {error}"))?;
    let text = std::fs::read_to_string(&artifact)
        .map_err(|error| format!("read check artifact failed: {error}"))?;
    let report: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("check artifact is not JSON: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "check artifact has no findings array".to_string())?;
    // The artifact lists the first related tests by name; the class needs
    // the tests' inputs and exact assertions, which only related tests give.
    let related = findings.iter().any(|finding| {
        finding["class"].as_str() == Some("weakly_exposed")
            && finding["probe"]["location"]["line"].as_u64() == Some(2)
            && finding["related_tests"].as_array().is_some_and(|tests| {
                ["t0", "t1", "t10"]
                    .iter()
                    .all(|name| tests.iter().any(|test| test["name"].as_str() == Some(name)))
            })
    });
    if !related {
        return Err(format!(
            "the changed line was not reported with its related tests ({} findings)",
            findings.len()
        ));
    }
    Ok(())
}

/// A change beside a large integration test file, whose tests import the owner
/// and pin its error (#21429). Each assertion parsed and walked the whole test
/// file several times: the parse memo dropped the file for the assertion's own
/// short texts. 2,000 tests took over two minutes in a debug build and take 12
/// seconds when the file is read once.
#[test]
fn large_integration_test_file_finishes_within_the_deadline() -> Result<(), String> {
    const TESTS: usize = 2_000;
    let library = "#[derive(Debug, PartialEq)]\npub enum E {\n    Minus,\n    Other,\n}\n\npub fn parse(s: &str) -> Result<u32, E> {\n    if s.starts_with('-') {\n        return Err(E::Minus);\n    }\n    if s.len() < 3 {\n        return Err(E::Other);\n    }\n    Ok(1)\n}\n";
    let mut tests = String::from("use fuzz_subject::{E, parse};\n\nconst S: &str = \"-123\";\n\n");
    for at in 0..TESTS {
        tests.push_str(&format!(
            "#[test]\nfn t{at}() {{\n    let input = S;\n    let got = parse(input);\n    assert_eq!(got, Err(E::Minus));\n}}\n"
        ));
    }
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,2 +7,5 @@\n pub fn parse(s: &str) -> Result<u32, E> {\n+    if s.starts_with('-') {\n+        return Err(E::Minus);\n+    }\n     if s.len() < 3 {\n";
    let workspace = Workspace::create(&[
        ("Cargo.toml", CARGO_TOML.as_bytes()),
        ("src/lib.rs", library.as_bytes()),
        ("tests/parse.rs", tests.as_bytes()),
        ("ripr.toml", languages_toml().as_bytes()),
        ("fuzz.diff", diff.as_bytes()),
    ])?;
    // The hosted Windows runner needs over a minute for these 2,000 tests.
    let deadline = if cfg!(windows) {
        HANG_DEADLINE
    } else {
        REGRESSION_DEADLINE
    };
    let artifact = workspace.root.join("artifact.json");
    workspace
        .check_within(
            deadline,
            &[
                "--write-artifact".to_string(),
                artifact.display().to_string(),
            ],
        )
        .map_err(|error| {
            format!(
                "large integration test file ({} bytes): {error}",
                tests.len()
            )
        })?
        .map_err(|error| format!("the check refused the input: {error}"))?;
    let text = std::fs::read_to_string(&artifact)
        .map_err(|error| format!("read check artifact failed: {error}"))?;
    let report: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("check artifact is not JSON: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "check artifact has no findings array".to_string())?;
    // Only the resolved imports relate the tests and credit their pin.
    let credited = findings.iter().any(|finding| {
        finding["class"].as_str() == Some("exposed")
            && finding["probe"]["location"]["line"].as_u64() == Some(9)
    });
    if !credited {
        return Err(format!(
            "the added error was not reported as exposed ({} findings)",
            findings.len()
        ));
    }
    Ok(())
}

/// A generated lookup the structure fuzz found: an owner whose body is one
/// `match` of thousands of literal arms, with one arm changed. In the original
/// release-build reproducer, analysis finished in well under a second, but
/// the repair-start lookup that followed it classified every arm of the file.
/// It ran outside `--timeout` and reread the match per arm, so 8,000 arms held
/// a release `ripr check --timeout 5` for 135 seconds, and 20,000 arms for
/// longer than anyone waited.
///
/// The lookup now spends only what the analysis left of the budget. The case
/// must end within the budget plus a grace for the last checkpoint, whether
/// the lookup finished or was stopped, and with the answer the analysis
/// exists to give: a finding on the changed arm. A refusal, or a run that
/// skipped the owner, would end in time without that finding.
///
/// Use 2,000 arms here: the former 6,000-arm input exhausted the analysis
/// budget on hosted debug runners before lookup began (#16613). Scaling is
/// checked separately at 5,000 arms by
/// `every_arm_of_a_long_match_is_answered_in_linear_time`; deadline enforcement
/// and withheld routes are checked by
/// `route_lookup_is_stopped_when_the_remaining_budget_runs_out` and
/// `routes_are_withheld_when_the_check_budget_stopped_their_lookup`.
/// `check_route_lookup_uses_the_remaining_budget` checks the CLI wrapper
/// directly with deterministic elapsed time and a smaller fixture.
#[test]
fn large_literal_match_ends_inside_the_check_budget() -> Result<(), String> {
    const ARMS: usize = 2_000;
    const CHANGED_ARM: usize = 7;
    const BUDGET: Duration = Duration::from_secs(25);
    const GRACE: Duration = Duration::from_secs(30);
    let mut source =
        String::from("pub fn price(amount: u64, years: u32) -> u64 {\n    match amount {\n");
    for arm in 0..ARMS {
        source.push_str(&format!("        {arm} => {},\n", arm + 2));
    }
    source.push_str("        _ => years as u64,\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn discounts() {\n        assert_eq!(price(3, 0), 5);\n    }\n}\n");
    let changed_line = CHANGED_ARM + 3;
    let new_arm = format!("        {CHANGED_ARM} => {},", CHANGED_ARM + 2);
    if source.lines().nth(changed_line - 1) != Some(new_arm.as_str()) {
        return Err(format!(
            "fixture does not hold the changed arm on line {changed_line}"
        ));
    }
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{changed_line},1 +{changed_line},1 @@\n-        {CHANGED_ARM} => {},\n+{new_arm}\n",
        CHANGED_ARM + 1
    );
    let workspace = Workspace::create(&[
        ("Cargo.toml", CARGO_TOML.as_bytes()),
        ("src/lib.rs", source.as_bytes()),
        ("ripr.toml", languages_toml().as_bytes()),
        ("fuzz.diff", diff.as_bytes()),
    ])?;
    let artifact = workspace.root.join("artifact.json");
    // The repair-start lookup runs for the human and JSON renders; `--quiet`
    // alone keeps the human render, which is the one that held the terminal.
    workspace
        .check_within(
            BUDGET + GRACE,
            &[
                "--timeout".to_string(),
                BUDGET.as_secs().to_string(),
                "--write-artifact".to_string(),
                artifact.display().to_string(),
            ],
        )
        .map_err(|error| format!("{ARMS}-arm match ({} bytes): {error}", source.len()))?
        .map_err(|error| format!("the check refused the input: {error}"))?;
    let text = std::fs::read_to_string(&artifact)
        .map_err(|error| format!("read check artifact failed: {error}"))?;
    let report: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("check artifact is not JSON: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| "check artifact has no findings array".to_string())?;
    let reported = findings
        .iter()
        .any(|finding| finding["probe"]["location"]["line"].as_u64() == Some(changed_line as u64));
    if !reported {
        return Err(format!(
            "the changed arm on line {changed_line} was not reported ({} findings)",
            findings.len()
        ));
    }
    Ok(())
}
