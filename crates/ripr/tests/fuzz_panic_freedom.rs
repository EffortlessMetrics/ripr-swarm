//! Panic and hang freedom for hostile input (#11439).
//!
//! Each test mutates a small valid seed with byte-level edits that target the
//! lexical hazards parsers get wrong (quotes, comment and string openers,
//! deep bracket runs, invalid UTF-8) and runs `ripr check --diff` as a child
//! process on the result (the CLI adapter enables the Python and TypeScript
//! preview languages, and a child contains a stack-overflow abort). An `Err` is a fine answer for
//! hostile input; a panic, an abort or a pass that exceeds the case deadline
//! is the finding. The mutation list is the proptest input, so a failure
//! shrinks to a short list of edits and prints the exact bytes.
//!
//! The default case count is small so the required test run stays cheap. The
//! scheduled and manual `fuzz.yml` workflow raises it with `PROPTEST_CASES`.
//! Run longer locally with `PROPTEST_CASES=2000 cargo test -p ripr --test
//! fuzz_panic_freedom`.

use proptest::prelude::*;
use proptest::test_runner::Config;
use ripr::ExposureClass;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// A pass over a source this small should take well under a second. Anything
/// near this deadline is a hang or a runaway pass, not a slow machine.
const CASE_DEADLINE: Duration = Duration::from_mins(1);
const MAX_INPUT_BYTES: usize = 400_000;
const DEFAULT_CASES: u32 = 12;

#[path = "common/published_schema.rs"]
mod published_schema;
#[path = "fuzz_panic_freedom/seeds.rs"]
mod seeds;
#[cfg(feature = "lang-python")]
use seeds::PYTHON_CASES;
use seeds::RUST_CASES;
#[cfg(feature = "lang-typescript")]
use seeds::TS_CASES;

const RUST_SEED: &str = r##"use std::collections::BTreeMap;

/// Doc comment with a 'quote and a "string.
pub struct Account<'a, T: Clone + Default> where T: Send {
    name: &'a str,
    balance: T,
}

macro_rules! twice { ($e:expr) => { $e + $e }; }

impl<'a, T: Clone + Default> Account<'a, T> {
    pub fn price(&self, amount: u64, years: u32) -> u64 {
        let c = 'x';
        let r = r#"raw "quoted" text"#;
        let _ = (c, r, b'a', '\n', '\'');
        /* block /* nested */ comment */
        if years >= 5 && amount > 100 {
            amount - amount * 5 / 100
        } else {
            match amount { 0 => 0, 1..=9 => 1, _ => twice!(amount) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn five_years_discounts() {
        assert_eq!(Account::<u8> { name: "a", balance: 0 }.price(200, 5), 190);
    }
}
"##;

const RUST_EDITED: &str = r##"use std::collections::BTreeMap;

/// Doc comment with a 'quote and a "string.
pub struct Account<'a, T: Clone + Default> where T: Send {
    name: &'a str,
    balance: T,
}

macro_rules! twice { ($e:expr) => { $e + $e }; }

impl<'a, T: Clone + Default> Account<'a, T> {
    pub fn price(&self, amount: u64, years: u32) -> u64 {
        let c = 'x';
        let r = r#"raw "quoted" text"#;
        let _ = (c, r, b'a', '\n', '\'');
        /* block /* nested */ comment */
        if years >= 4 && amount >= 100 {
            amount - amount * 6 / 100
        } else {
            match amount { 0 => 0, 1..=9 => 2, _ => twice!(amount) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn five_years_discounts() {
        assert_eq!(Account::<u8> { name: "a", balance: 0 }.price(200, 5), 190);
    }
}
"##;

#[cfg(feature = "lang-python")]
const PYTHON_SEED: &str = r#"import re
from dataclasses import dataclass

@dataclass
class Account:
    name: str
    balance: int = 0

    def price(self, amount: int, years: int) -> int:
        label = f"{self.name!r:>10} {amount:,}"
        pattern = re.compile(r'(\d+)\s*"x"')
        if years >= 5 and amount > 100:
            return amount - amount * 5 // 100
        return sum(x for x in [amount, 1, 2] if x) + len(label + str(pattern))

async def grab(session, url):
    async with session.get(url) as response:
        return [line async for line in response if line.strip()]
"#;

#[cfg(feature = "lang-python")]
const PYTHON_EDITED: &str = r#"import re
from dataclasses import dataclass

@dataclass
class Account:
    name: str
    balance: int = 0

    def price(self, amount: int, years: int) -> int:
        label = f"{self.name!r:>10} {amount:,}"
        pattern = re.compile(r'(\d+)\s*"x"')
        if years >= 4 and amount >= 100:
            return amount - amount * 6 // 100
        return sum(x for x in [amount, 1, 2] if x) + len(label + str(pattern))

async def grab(session, url):
    async with session.get(url) as response:
        return [line async for line in response if line.strip()]
"#;

#[cfg(feature = "lang-typescript")]
const TS_SEED: &str = r#"interface Account { name: string; balance: number }

export function price(account: Account, years: number): number {
  const label = `${account.name} ${account.balance > 100 ? "rich" : 'poor'}`;
  const pattern = /(\d+)\s*["']x["']/g;
  if (years >= 5 && account.balance > 100) {
    return account.balance - account.balance * 0.05;
  }
  return [1, 2, 3].map((x) => x * 2).length + label.length + String(pattern).length;
}

export const load = async (url: string): Promise<string[]> => {
  const response = await grab(url);
  return (await response.text()).split("\n").filter(Boolean);
};
"#;

#[cfg(feature = "lang-typescript")]
const TS_EDITED: &str = r#"interface Account { name: string; balance: number }

export function price(account: Account, years: number): number {
  const label = `${account.name} ${account.balance > 100 ? "rich" : 'poor'}`;
  const pattern = /(\d+)\s*["']x["']/g;
  if (years >= 4 && account.balance >= 100) {
    return account.balance - account.balance * 0.06;
  }
  return [1, 2, 3].map((x) => x * 2).length + label.length + String(pattern).length;
}

export const load = async (url: string): Promise<string[]> => {
  const response = await grab(url);
  return (await response.text()).split("\n").filter(Boolean);
};
"#;

const CONFIG_SEED: &str = r#"[analysis]
include_unchanged_tests = true

[suppressions]
paths = ["target/**", "**/generated/**"]

[output]
format = "human"
"#;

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
    b"'a",
    b"b'",
    b"\xe2\x80\xae",
    b"f\"{",
    b"${",
    b"\"\"\"",
    b"'''",
    b"@@ -1,1 +1,1 @@",
    b"\n+++ b/x\n",
    b"\n--- a/x\n",
    b"\\ No newline at end of file\n",
];

/// One edit: `(kind, position, token, repeat)`, all reduced modulo the input.
type Edit = (u8, u32, u8, u16);

fn edits() -> impl Strategy<Value = Vec<Edit>> {
    prop::collection::vec((0u8..7, any::<u32>(), any::<u8>(), 0u16..2_500), 1..6)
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
                    .take(token.len() * (repeat as usize % 2_000 + 50))
                    .collect();
                data.splice(at..at, run);
            }
            _ => {
                let run = vec![b'('; repeat as usize % 4_000 + 100];
                data.splice(at..at, run);
            }
        }
        data.truncate(MAX_INPUT_BYTES);
    }
    data
}

/// Unified diff that replaces every line of `old` with every line of `new`.
fn replace_diff(path: &str, old: &str, new: &[u8]) -> Vec<u8> {
    let old_lines: Vec<&str> = old.lines().collect();
    let mut new_lines: Vec<&[u8]> = new.split(|byte| *byte == b'\n').collect();
    // A trailing newline ends the last line; it does not start an empty added
    // line past the end of the file, which no real diff carries.
    if new_lines.len() > 1 && new_lines.last().is_some_and(|last| last.is_empty()) {
        new_lines.pop();
    }
    let mut diff = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n",
        old_lines.len(),
        new_lines.len()
    )
    .into_bytes();
    for line in &old_lines {
        diff.push(b'-');
        diff.extend_from_slice(line.as_bytes());
        diff.push(b'\n');
    }
    for line in &new_lines {
        diff.push(b'+');
        diff.extend_from_slice(line);
        diff.push(b'\n');
    }
    diff
}

struct Workspace {
    root: PathBuf,
    out: PathBuf,
    /// Whether this case reruns for determinism; decided once from the case
    /// input so a shrink attempt on the same input decides the same way.
    rerun: bool,
}

impl Workspace {
    fn create(files: &[(&str, &[u8])]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-fuzz-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (name, bytes) in files {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
            }
            std::fs::write(&path, bytes)
                .map_err(|error| format!("write {} failed: {error}", path.display()))?;
        }
        let out = root.with_extension("out");
        std::fs::create_dir_all(&out)
            .map_err(|error| format!("create {} failed: {error}", out.display()))?;
        let rerun = rerun_for_determinism(files);
        Ok(Self { root, out, rerun })
    }

    fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"));
        command
            .args([
                "check", "--quiet", "--format", "json", "--mode", "ready", "--root",
            ])
            .arg(&self.root)
            .arg("--diff")
            .arg(self.root.join("fuzz.diff"));
        command
    }

    /// Runs one `ripr check` as a child process and returns its exit status
    /// and stdout. The CLI adapter is what enables the Python and TypeScript
    /// preview languages, and a child turns a stack overflow or abort into a
    /// reportable signal instead of killing the test binary. A signal, a Rust
    /// panic exit (101) or a missed deadline is a finding; any other refusal
    /// is an acceptable answer to hostile input. Stdout goes to a file so a
    /// large report cannot block the child while the deadline loop polls.
    fn run_once(&self, run: u8) -> Result<(std::process::ExitStatus, Vec<u8>), String> {
        let stdout_path = self.out.join(format!("stdout-{run}.json"));
        let stdout = std::fs::File::create(&stdout_path)
            .map_err(|error| format!("create {} failed: {error}", stdout_path.display()))?;
        let mut child = self
            .command()
            .stdout(stdout)
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|error| format!("spawn ripr failed: {error}"))?;
        let started = std::time::Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() >= CASE_DEADLINE => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("no answer within {CASE_DEADLINE:?}"));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(error) => return Err(format!("wait failed: {error}")),
            }
        };
        let bytes = std::fs::read(&stdout_path)
            .map_err(|error| format!("read {} failed: {error}", stdout_path.display()))?;
        Ok((status, bytes))
    }

    /// Crash-freedom (`judge`), then output invariants (`judge_output`), then
    /// determinism on a second run over the same bytes (#12924).
    fn check_within_deadline(&self) -> Result<(), String> {
        let (status, stdout) = self.run_once(0)?;
        judge(status)?;
        judge_output(status.code(), &stdout)?;
        if self.rerun {
            let (second_status, second_stdout) = self.run_once(1)?;
            judge_repeat(
                (status.code(), &stdout),
                (second_status.code(), &second_stdout),
            )?;
        }
        Ok(())
    }
}

/// Exit codes `ripr check` may use for a run that ended normally
/// (`docs/EXIT_CODES.md`): 0 completed, 2 could not complete, 3 declined,
/// 130 interrupted.
const DOCUMENTED_EXIT_CODES: [i32; 4] = [0, 2, 3, 130];

/// Words that would claim a runtime mutation outcome. `ripr check` is static
/// evidence only (CLAUDE.md product contract).
const RUNTIME_MUTATION_WORDS: [&str; 3] = ["killed", "survived", "mutant"]; // ripr-allow: static-language: forbidden-term list the oracle rejects

/// Renderer-owned string values the boundary check reads, as JSON pointers
/// (`*` walks an array). Echoed source, expressions, paths and ids are
/// excluded on purpose: mutated input may legitimately spell these words.
/// No seed or mutation token in this file contains them.
const RENDERER_OWNED_VALUES: [&str; 11] = [
    "/analysis_outcome/outcome/kind",
    "/analysis_outcome/outcome/claim_boundary",
    "/canonical_next_action/action_class",
    "/canonical_next_action/non_claim",
    "/findings/*/classification",
    "/findings/*/severity",
    "/findings/*/oracle_kind",
    "/findings/*/oracle_strength",
    "/findings/*/recommended_next_step",
    "/findings/*/suggested_next_action",
    "/findings/*/stop_reasons/*",
];

fn collect_strings<'a>(value: &'a serde_json::Value, path: &[&str], out: &mut Vec<&'a str>) {
    let Some((head, rest)) = path.split_first() else {
        if let Some(text) = value.as_str() {
            out.push(text);
        }
        return;
    };
    if *head == "*" {
        if let Some(items) = value.as_array() {
            for item in items {
                collect_strings(item, rest, out);
            }
        }
    } else if let Some(child) = value.get(*head) {
        collect_strings(child, rest, out);
    }
}

/// The class vocabulary comes from the domain owner's `ExposureClass::ALL`
/// (kept complete by an owner-side exhaustiveness test).
fn class_vocabulary() -> Vec<ExposureClass> {
    ExposureClass::ALL.to_vec()
}

/// Invariants on whatever a normally ending `ripr check --format json`
/// printed: documented exit code, and for a completed run schema-valid JSON whose
/// finding classes are in the vocabulary (unknown classes carry a stop
/// reason) with no runtime-mutation claim.
fn judge_output(code: Option<i32>, stdout: &[u8]) -> Result<(), String> {
    let Some(code) = code else {
        return Err("ripr check ended without an exit code or signal".to_string());
    };
    if !DOCUMENTED_EXIT_CODES.contains(&code) {
        return Err(format!(
            "exit code {code} is not in docs/EXIT_CODES.md {DOCUMENTED_EXIT_CODES:?}"
        ));
    }
    if code != 0 {
        return Ok(());
    }
    let text =
        std::str::from_utf8(stdout).map_err(|error| format!("stdout is not UTF-8: {error}"))?;
    let report: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("stdout is not JSON: {error}"))?;
    let findings = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "`findings` is not an array".to_string())?;
    let vocabulary = class_vocabulary();
    for (index, finding) in findings.iter().enumerate() {
        let label = finding
            .get("classification")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("finding {index} has no string classification"))?;
        let Some(class) = vocabulary.iter().find(|class| class.as_str() == label) else {
            return Err(format!(
                "finding {index} classification `{label}` is not in the exposure vocabulary"
            ));
        };
        if class.requires_stop_reason() {
            let has_reason = finding
                .get("stop_reasons")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|reasons| !reasons.is_empty());
            if !has_reason {
                return Err(format!(
                    "finding {index} is `{label}` but carries no stop reason"
                ));
            }
        }
    }
    for pointer in RENDERER_OWNED_VALUES {
        let path: Vec<&str> = pointer.split('/').skip(1).collect();
        let mut values = Vec::new();
        collect_strings(&report, &path, &mut values);
        for value in values {
            let lowered = value.to_ascii_lowercase();
            for word in RUNTIME_MUTATION_WORDS {
                if lowered.contains(word) {
                    return Err(format!(
                        "`{pointer}` contains runtime-mutation term `{word}` (static-language boundary)"
                    ));
                }
            }
        }
    }
    static SCHEMA: std::sync::LazyLock<Result<serde_json::Value, String>> =
        std::sync::LazyLock::new(|| {
            let schema = published_schema::read("schemas/ripr/check.schema.json")?;
            let unsupported = published_schema::unsupported_keywords(&schema);
            if !unsupported.is_empty() {
                return Err(format!(
                    "unsupported check schema keywords: {unsupported:?}"
                ));
            }
            Ok(schema)
        });
    let schema = SCHEMA.as_ref().map_err(Clone::clone)?;
    published_schema::check(&report, schema, schema, "$")
}

/// Two runs over the same bytes must agree on exit code and stdout.
fn judge_repeat(first: (Option<i32>, &[u8]), second: (Option<i32>, &[u8])) -> Result<(), String> {
    if first.0 != second.0 {
        return Err(format!(
            "nondeterministic exit code: {:?} then {:?}",
            first.0, second.0
        ));
    }
    if first.1 != second.1 {
        return Err(format!(
            "nondeterministic stdout: {} bytes then {} bytes",
            first.1.len(),
            second.1.len()
        ));
    }
    Ok(())
}

/// The determinism rerun doubles a case's child time. The weekly lane
/// (`PROPTEST_CASES` set) reruns every case; the default lane reruns one case
/// in eight, chosen from a hash of the case input (file names and contents)
/// so the choice is stable across processes and shrink attempts and stays
/// cheap (#12924 asks for at most +20% default-lane runtime).
fn rerun_for_determinism(files: &[(&str, &[u8])]) -> bool {
    if std::env::var_os("PROPTEST_CASES").is_some() {
        return true;
    }
    let mut hash: u32 = 2_166_136_261;
    for (name, bytes) in files {
        for byte in name
            .bytes()
            .chain([0])
            .chain(bytes.iter().copied())
            .chain([0])
        {
            hash = (hash ^ u32::from(byte)).wrapping_mul(16_777_619);
        }
    }
    hash.is_multiple_of(8)
}

fn judge(status: std::process::ExitStatus) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return Err(format!("ripr check died from signal {signal}"));
        }
    }
    #[cfg(windows)]
    {
        // Windows has no signals: a stack overflow or abort surfaces as an
        // NTSTATUS exit code (0xC00000FD stack overflow, 0xC0000409 fast-fail).
        if let Some(code) = status.code() {
            let code = u32::from_ne_bytes(code.to_ne_bytes());
            if code & 0xF000_0000 == 0xC000_0000 {
                return Err(format!("ripr check crashed with status {code:#x}"));
            }
        }
    }
    if status.code() == Some(101) {
        return Err("ripr check panicked (exit 101)".to_string());
    }
    Ok(())
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.out);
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

fn source_case(
    manifest: &str,
    manifest_name: &str,
    ripr_toml: &str,
    path: &str,
    seed: &str,
    edited: &str,
    edits: &[Edit],
) -> Result<(), TestCaseError> {
    let mutated = apply(edited.as_bytes(), edits);
    let diff = replace_diff(path, seed, &mutated);
    let workspace = Workspace::create(&[
        (manifest_name, manifest.as_bytes()),
        (path, &mutated),
        ("ripr.toml", ripr_toml.as_bytes()),
        ("fuzz.diff", &diff),
    ])
    .map_err(TestCaseError::fail)?;
    workspace
        .check_within_deadline()
        .map_err(|error| TestCaseError::fail(format!("{error}\nsource bytes: {mutated:?}")))
}

// Preview languages analyze only when enabled; without this the Python and
// TypeScript suites would exercise nothing.
const RUST_TOML: &str = "[languages]\nenabled = [\"rust\"]\n";
#[cfg(feature = "lang-python")]
const PYTHON_TOML: &str = "[languages]\nenabled = [\"python\"]\n";
#[cfg(feature = "lang-typescript")]
const TS_TOML: &str = "[languages]\nenabled = [\"typescript\"]\n";

const CARGO_TOML: &str =
    "[package]\nname = \"fuzz-subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

proptest! {
    #![proptest_config(config())]

    #[test]
    fn rust_sources_never_panic_or_hang(seed_index in 0usize..RUST_CASES.len(), edits in edits()) {
        let (seed, edited) = RUST_CASES[seed_index];
        source_case(CARGO_TOML, "Cargo.toml", RUST_TOML, "src/lib.rs", seed, edited, &edits)?;
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn python_sources_never_panic_or_hang(seed_index in 0usize..PYTHON_CASES.len(), edits in edits()) {
        let (seed, edited) = PYTHON_CASES[seed_index];
        source_case(
            "[project]\nname = \"fuzz-subject\"\nversion = \"0.0.0\"\n",
            "pyproject.toml",
            PYTHON_TOML,
            "pkg/account.py",
            seed,
            edited,
            &edits,
        )?;
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn typescript_sources_never_panic_or_hang(seed_index in 0usize..TS_CASES.len(), edits in edits()) {
        let (seed, edited) = TS_CASES[seed_index];
        source_case(
            "{\"name\":\"fuzz-subject\",\"version\":\"0.0.0\"}",
            "package.json",
            TS_TOML,
            "src/account.ts",
            seed,
            edited,
            &edits,
        )?;
    }

    #[test]
    fn hostile_diffs_never_panic_or_hang(edits in edits()) {
        let clean = replace_diff("src/lib.rs", RUST_SEED, RUST_EDITED.as_bytes());
        let diff = apply(&clean, &edits);
        let workspace = Workspace::create(&[
            ("Cargo.toml", CARGO_TOML.as_bytes()),
            ("src/lib.rs", RUST_EDITED.as_bytes()),
            ("fuzz.diff", &diff),
        ])
        .map_err(TestCaseError::fail)?;
        workspace
            .check_within_deadline()
            .map_err(|error| TestCaseError::fail(format!("{error}\ndiff bytes: {diff:?}")))?;
    }

    #[test]
    fn hostile_config_never_panics_or_hangs(edits in edits()) {
        let config_bytes = apply(CONFIG_SEED.as_bytes(), &edits);
        let diff = replace_diff("src/lib.rs", RUST_SEED, RUST_EDITED.as_bytes());
        let workspace = Workspace::create(&[
            ("Cargo.toml", CARGO_TOML.as_bytes()),
            ("src/lib.rs", RUST_EDITED.as_bytes()),
            ("ripr.toml", &config_bytes),
            ("fuzz.diff", &diff),
        ])
        .map_err(TestCaseError::fail)?;
        workspace
            .check_within_deadline()
            .map_err(|error| TestCaseError::fail(format!("{error}\nconfig bytes: {config_bytes:?}")))?;
    }
}

/// The mutation operator must actually change the seed and stay bounded.
/// Without this, an inert `apply` would let the suites above pass while
/// testing the unmodified seed.
#[test]
fn mutations_change_the_input_and_stay_bounded() {
    let seed = RUST_EDITED.as_bytes();
    let deep = apply(seed, &[(6, 0, 0, 3_999)]);
    assert!(
        deep.len() > seed.len() + 4_000,
        "bracket run was not inserted"
    );
    assert_ne!(
        apply(seed, &[(0, 10, 9, 0)]),
        seed,
        "substitution changed nothing"
    );
    assert!(
        apply(seed, &[(4, 5, 0, 0)]).len() <= 5,
        "truncate kept the tail"
    );
    let huge = apply(
        seed,
        &[(5, 0, 0, 1_999), (5, 1, 1, 1_999), (5, 2, 2, 1_999)],
    );
    assert!(huge.len() <= MAX_INPUT_BYTES, "input exceeded the size cap");
}

/// Canary: every unmutated seed must analyze successfully with findings.
/// Without this, a permanent early refusal would let every suite above pass
/// without reaching analysis.
#[test]
fn unmutated_seeds_reach_analysis() -> Result<(), String> {
    let cases = vec![
        (
            CARGO_TOML,
            "Cargo.toml",
            RUST_TOML,
            "src/lib.rs",
            &RUST_CASES[..],
        ),
        #[cfg(feature = "lang-python")]
        (
            "[project]\nname = \"fuzz-subject\"\nversion = \"0.0.0\"\n",
            "pyproject.toml",
            PYTHON_TOML,
            "pkg/account.py",
            &PYTHON_CASES[..],
        ),
        #[cfg(feature = "lang-typescript")]
        (
            "{\"name\":\"fuzz-subject\",\"version\":\"0.0.0\"}",
            "package.json",
            TS_TOML,
            "src/account.ts",
            &TS_CASES[..],
        ),
    ];
    for (manifest, manifest_name, ripr_toml, path, seeds) in cases {
        for (seed_index, (seed, edited)) in seeds.iter().enumerate() {
            let diff = replace_diff(path, seed, edited.as_bytes());
            let workspace = Workspace::create(&[
                (manifest_name, manifest.as_bytes()),
                (path, edited.as_bytes()),
                ("ripr.toml", ripr_toml.as_bytes()),
                ("fuzz.diff", &diff),
            ])?;
            let output = workspace
                .command()
                .output()
                .map_err(|error| format!("spawn ripr failed: {error}"))?;
            if !output.status.success() {
                return Err(format!(
                    "{path}: baseline refused: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            judge_output(output.status.code(), &output.stdout)?;
            let report: serde_json::Value = serde_json::from_slice(&output.stdout)
                .map_err(|error| format!("{path} seed {seed_index}: invalid JSON: {error}"))?;
            if report["findings"]
                .as_array()
                .is_none_or(|rows| rows.is_empty())
            {
                return Err(format!(
                    "{path} seed {seed_index}: baseline produced no findings"
                ));
            }
        }
    }
    Ok(())
}

fn good_report() -> Result<serde_json::Value, String> {
    serde_json::from_str(include_str!(
        "../../../fixtures/rust_proptest_quickcheck_tests/expected/check.json"
    ))
    .map_err(|error| error.to_string())
}

/// Each planted fault changes one property of a known-good producer report.
#[test]
fn output_oracle_rejects_planted_faults() -> Result<(), String> {
    use serde_json::json;
    let good = good_report()?;
    judge_output(Some(0), good.to_string().as_bytes())?;
    for (pointer, value, expected) in [
        (
            "/findings/0/classification",
            json!("mostly_exposed"),
            "not in the exposure vocabulary",
        ),
        (
            "/findings/0/stop_reasons",
            json!([]),
            "carries no stop reason",
        ),
        (
            "/findings/0/recommended_next_step",
            json!("the mutant was killed"), // ripr-allow: static-language: planted fault
            "runtime-mutation term",
        ),
    ] {
        let mut wrong = good.clone();
        *wrong
            .pointer_mut(pointer)
            .ok_or_else(|| format!("fixture lacks {pointer}"))? = value;
        let verdict = judge_output(Some(0), wrong.to_string().as_bytes());
        assert!(
            verdict.is_err_and(|error| error.contains(expected)),
            "{pointer}: expected {expected}"
        );
    }
    let mut missing = good;
    missing
        .as_object_mut()
        .ok_or("fixture must be an object")?
        .remove("summary");
    let missing = missing.to_string();
    for (code, bytes, expected) in [
        (
            Some(0),
            missing.as_bytes(),
            "missing required field `summary`",
        ),
        (Some(0), &b"{"[..], "not JSON"),
        (Some(0), &[0xff][..], "not UTF-8"),
        (Some(1), &b""[..], "not in docs/EXIT_CODES.md"),
        (None, &b""[..], "without an exit code"),
    ] {
        let verdict = judge_output(code, bytes);
        assert!(
            verdict.is_err_and(|error| error.contains(expected)),
            "expected {expected}"
        );
    }
    judge_output(Some(2), b"not json at all")
}

#[test]
fn determinism_oracle_rejects_differing_runs() -> Result<(), String> {
    let report = good_report()?.to_string();
    let first = format!("{report} ");
    let second = format!("{report}\n");
    let a = first.as_bytes();
    let b = second.as_bytes();
    judge_output(Some(0), a)?;
    judge_output(Some(0), b)?;
    assert_eq!(a.len(), b.len());
    assert_eq!(judge_repeat((Some(0), a), (Some(0), a)), Ok(()));
    assert!(judge_repeat((Some(0), a), (Some(0), b)).is_err());
    assert!(judge_repeat((Some(0), a), (Some(2), a)).is_err());
    Ok(())
}

/// The vocabulary the oracle checks against is the domain owner's, not a
/// second spelling.
#[test]
fn class_vocabulary_matches_domain_owner() {
    let vocabulary = class_vocabulary();
    let labels: Vec<&str> = vocabulary.iter().map(ExposureClass::as_str).collect();
    assert_eq!(labels.len(), 7);
    assert!(labels.contains(&"static_unknown"));
    let needing_reason = vocabulary
        .iter()
        .filter(|class| class.requires_stop_reason())
        .count();
    assert_eq!(needing_reason, 3);
}

/// Echoed source may spell a runtime-mutation word; only renderer-owned
/// values are judged.
#[test]
fn output_oracle_ignores_echoed_source() -> Result<(), String> {
    let mut report = good_report()?;
    report["findings"][0]["probe"]["expression"] = "survived".into(); // ripr-allow: static-language: echoed source fixture
    judge_output(Some(0), report.to_string().as_bytes())
}

#[test]
fn renderer_owned_pointers_resolve_and_each_one_is_judged() -> Result<(), String> {
    let mut report = good_report()?;
    // The CLI adds navigation context to the generic producer report.
    report["canonical_next_action"] = serde_json::json!({
        "schema_version": "canonical_next_action.v1", "producer": "ripr check",
        "subject": {"root": ".", "diff_source": {}},
        "action_class": "unsupported_or_limited", "non_claim": "advisory"
    });
    judge_output(Some(0), report.to_string().as_bytes())?;
    for pointer in RENDERER_OWNED_VALUES {
        let path: Vec<&str> = pointer.split('/').skip(1).collect();
        let mut values = Vec::new();
        collect_strings(&report, &path, &mut values);
        assert!(!values.is_empty(), "pointer {pointer} resolves to nothing");

        let mut planted = report.clone();
        let concrete = pointer.replace('*', "0");
        assert!(
            planted.pointer(&concrete).is_some(),
            "pointer {pointer} is absent from the fixture"
        );
        if let Some(slot) = planted.pointer_mut(&concrete) {
            *slot = serde_json::Value::String("the mutant was killed".to_string()); // ripr-allow: static-language: planted fault
        }
        let verdict = judge_output(Some(0), planted.to_string().as_bytes());
        assert!(
            verdict.is_err(),
            "a runtime-mutation term was not rejected under {pointer}"
        );
        let error = verdict.err().unwrap_or_default();
        // `classification` is also vocabulary-checked first, so it is
        // rejected for that reason instead.
        if !pointer.ends_with("/classification") {
            assert!(
                error.contains(pointer),
                "rejected for the wrong reason under {pointer}: {error}"
            );
        }
    }
    Ok(())
}

#[test]
fn output_oracle_checks_nested_report_schema() -> Result<(), String> {
    let bytes =
        include_bytes!("../../../fixtures/rust_verification_ghost_only_edit/expected/check.json");
    judge_output(Some(0), bytes)?;
    let mut wrong: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    wrong["summary"]["probes"] = serde_json::json!("zero");
    let verdict = judge_output(Some(0), wrong.to_string().as_bytes());
    assert!(
        matches!(&verdict, Err(error) if error.contains("$.summary.probes")),
        "expected a probe-count type error, got {verdict:?}"
    );
    Ok(())
}

/// Fields of real reports exercise each check-schema constraint added to the
/// integration-test validator. Each control changes a single emitted value.
#[test]
fn output_oracle_checks_conditional_and_dictionary_fields() -> Result<(), String> {
    use serde_json::json;
    let mut report = good_report()?;
    report["evidence_legend"] = json!({"E1": "example"});
    report["related_test_table"] = json!([{"name": "example"}]);
    report["observed_value_table"] = json!([{"line": 1, "value": "x", "context": "example"}]);
    report["flow_sink_table"] = json!([{"kind": "return_value"}]);
    report["finding_routes"] = json!([{
        "finding_id": "example", "explain_command": "ripr explain",
        "repair": {"status": "ready", "command": "ripr repair", "seam_id": "example"}
    }]);
    judge_output(Some(0), report.to_string().as_bytes())?;
    for (field, wrong_value, reason) in [
        ("evidence_legend", json!({"E1": 7}), "$.evidence_legend.E1"),
        ("related_test_table", json!([{}]), "fewer than 1 properties"),
        (
            "observed_value_table",
            json!([{}]),
            "missing required field `line`",
        ),
        ("flow_sink_table", json!([{}]), "fewer than 1 properties"),
        (
            "analysis_outcome",
            {
                let mut projection = report["analysis_outcome"].clone();
                projection["findings_rendered"] = json!(1);
                projection
            },
            "requires `document_complete`",
        ),
        (
            "finding_routes",
            {
                let mut routes = report["finding_routes"].clone();
                let repair = routes[0]["repair"]
                    .as_object_mut()
                    .ok_or("missing repair")?;
                repair.remove("seam_id");
                routes
            },
            "matched none of 2 anyOf branches",
        ),
        (
            "finding_routes",
            {
                let mut routes = report["finding_routes"].clone();
                routes[0]["repair"]["uncommitted_file"] = json!("src/lib.rs");
                routes
            },
            "matched a `not` schema",
        ),
    ] {
        let mut wrong = report.clone();
        wrong[field] = wrong_value;
        let verdict = judge_output(Some(0), wrong.to_string().as_bytes());
        assert!(
            matches!(&verdict, Err(error) if error.contains(reason)),
            "{field}: expected {reason}, got {verdict:?}"
        );
    }
    Ok(())
}

/// `pattern` is evaluated, not skipped: a string that does not match the
/// published `generated_at` / `snapshot_identity` patterns is rejected. These
/// fields exist only in the check-findings artifact envelope, so the control
/// resolves each one's real published sub-schema.
#[test]
fn schema_validator_rejects_strings_that_miss_a_published_pattern() -> Result<(), String> {
    use serde_json::json;
    let root = published_schema::read("schemas/ripr/check.schema.json")?;
    let envelope = "#/$defs/check_findings_artifact/properties";
    let verdict = |field: &str, text: &str| {
        let schema = json!({"$ref": format!("{envelope}/{field}")});
        published_schema::check(&json!(text), &schema, &root, field)
    };
    for (field, text) in [
        ("generated_at", "unix_ms:0"),
        ("generated_at", "unix_ms:1735689600000"),
        ("generated_at", "unavailable"),
        ("snapshot_identity", "snapshot:abc"),
    ] {
        verdict(field, text)?;
    }
    for (field, text) in [
        ("generated_at", "unix_ms:"),
        ("generated_at", "unix_ms:12x"),
        ("generated_at", "xunix_ms:1"),
        ("generated_at", "now"),
        ("generated_at", "unavailable\n"),
        ("snapshot_identity", "not-a-snapshot"),
        ("snapshot_identity", "xsnapshot:abc"),
    ] {
        let result = verdict(field, text);
        assert!(
            matches!(&result, Err(error) if error.contains("does not match")),
            "{field}={text:?}: expected a pattern rejection, got {result:?}"
        );
    }
    Ok(())
}
