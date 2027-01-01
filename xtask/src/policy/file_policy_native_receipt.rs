//! Same-attempt native listings for the two required Linux qualification jobs.
//! An inventory has authority only together with the independent job results,
//! the controller's plan and the pinned workspace producer.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    CoverageEnumeration, CoveredBySpawn, FilePolicyHost, FilePolicyTestCommand,
    PACKET_COMMON_COMMAND, PACKET_COMMON_SUBJECTS, PACKET_NATIVE_COMMAND, PACKET_NATIVE_SUBJECTS,
    TEST_COVERED_BY_LIST_TIMEOUT, TestCoverageObservation, announce_cargo_child,
    capture_past_lock_wait, covered_by_listing_args, enumeration_result, validate_packet_subjects,
    validate_source_selector, validate_test_covered_by_with,
};

#[path = "file_policy_prepared.rs"]
mod prepared;
pub(crate) use prepared::native_compiler_probe;
use prepared::{Prepared, ripr_target};

#[cfg(test)]
#[path = "file_policy_native_receipt_tests.rs"]
mod tests;

const RECEIPT_NAME: &str = "file-policy-native-receipt.json";
const SCHEMA: &str = "ripr.file-policy-native-receipt.v3";
const LEDGER: &str = "policy/non-rust-allowlist.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Gate,
    Ripr,
}
impl Side {
    fn name(self) -> &'static str {
        match self {
            Self::Gate => "gate",
            Self::Ripr => "ripr",
        }
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct Row {
    line: usize,
    command: String,
    declared_host: &'static str,
    selected: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    listing: Option<String>,
}

fn declaration(selector: &FilePolicyTestCommand) -> (usize, &str, &'static str) {
    (
        selector.line,
        &selector.command,
        selector.host.map_or("all", FilePolicyHost::name),
    )
}

fn declaration_digest(selectors: &[FilePolicyTestCommand]) -> Result<String, String> {
    let identities: Vec<_> = selectors.iter().map(declaration).collect();
    Ok(hash(
        &serde_json::to_vec(&identities).map_err(|e| e.to_string())?,
    ))
}

struct Partition {
    gate: Vec<FilePolicyTestCommand>,
    ripr: Vec<FilePolicyTestCommand>,
}

fn partition(commands: &[FilePolicyTestCommand]) -> Result<Partition, String> {
    let mut gate = Vec::new();
    let mut ripr = Vec::new();
    let mut seen = BTreeSet::new();
    for selector in commands {
        validate_source_selector(LEDGER, selector)?;
        let argv = covered_by_listing_args(LEDGER, selector)?;
        if !seen.insert((selector.line, argv.clone(), declaration(selector).2)) {
            return Err(format!(
                "duplicate native declaration at {LEDGER}:{}",
                selector.line
            ));
        }
        let target = ripr_target(&argv);
        if target
            .as_ref()
            .is_some_and(|(_, name)| name == "portable_consumer_packet")
        {
            return Err("obsolete standalone packet target".into());
        }
        if selector
            .host
            .is_none_or(|h| h.applies_to(FilePolicyHost::Linux))
            && target.is_some()
        {
            ripr.push(selector.clone());
        } else {
            // Other packages, excluded hosts and unrecognized forms (including
            // doctests and custom selections) retain the complete Cargo path.
            gate.push(selector.clone());
        }
    }
    for (list, selector, host) in [
        (&gate, PACKET_COMMON_COMMAND, None),
        (&ripr, PACKET_NATIVE_COMMAND, Some(FilePolicyHost::Unix)),
    ] {
        if commands
            .iter()
            .filter(|s| super::same_packet_selection(&s.command, selector))
            .count()
            != 1
            || !list.iter().any(|s| s.command == selector && s.host == host)
        {
            return Err(format!(
                "missing or ambiguous native packet coverage: {selector}"
            ));
        }
    }
    Ok(Partition { gate, ripr })
}

fn rows(
    side: Side,
    expected: &[FilePolicyTestCommand],
    observations: &[TestCoverageObservation],
) -> Result<Vec<Row>, String> {
    if observations.len() != expected.len() {
        return Err("incomplete native declaration inventory".into());
    }
    let (packet, subjects) = match side {
        Side::Gate => (PACKET_COMMON_COMMAND, PACKET_COMMON_SUBJECTS.as_slice()),
        Side::Ripr => (PACKET_NATIVE_COMMAND, PACKET_NATIVE_SUBJECTS.as_slice()),
    };
    let mut rows = Vec::new();
    let mut packet_seen = false;
    for (selector, observation) in expected.iter().zip(observations) {
        let (line, command, declared_host) = declaration(selector);
        if declaration(&observation.selector) != declaration(selector)
            || observation.host != FilePolicyHost::Linux
            || observation.resolved_in_source
            || observation.package_unreached
            || observation.left_to_test_shards
            || observation.listing.is_some() != observation.selected.is_some()
            || observation.selected.is_some()
                != selector
                    .host
                    .is_none_or(|h| h.applies_to(FilePolicyHost::Linux))
        {
            return Err(format!(
                "missing or mismatched native declaration at {LEDGER}:{line}"
            ));
        }
        if let Some(selected) = &observation.selected
            && (selected.is_empty()
                || selected.iter().any(|s| s.trim().is_empty())
                || selected.iter().collect::<BTreeSet<_>>().len() != selected.len())
        {
            return Err(format!(
                "empty or ambiguous native subjects at {LEDGER}:{line}"
            ));
        }
        if command == packet {
            validate_packet_subjects(observation, subjects)?;
            packet_seen = true;
        }
        rows.push(Row {
            line,
            command: command.to_string(),
            declared_host,
            selected: observation.selected.clone(),
            listing: if side == Side::Gate {
                observation.listing.clone()
            } else {
                None
            },
        });
    }
    if !packet_seen {
        return Err(format!("native inventory lacks {packet}"));
    }
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingReceipt {
    pub(super) deadline: NativeDeadline,
    gate_sha256: String,
    ripr_sha256: String,
    rows: Arc<OnceLock<Vec<Row>>>,
}

impl PendingReceipt {
    fn new(split: &Partition, deadline: NativeDeadline) -> Result<Self, String> {
        Ok(Self {
            deadline,
            gate_sha256: declaration_digest(&split.gate)?,
            ripr_sha256: declaration_digest(&split.ripr)?,
            rows: Arc::new(OnceLock::new()),
        })
    }

    pub(super) fn enumerate(
        &self,
        commands: &[FilePolicyTestCommand],
        enumerate: impl FnOnce(&[FilePolicyTestCommand]) -> Result<Vec<TestCoverageObservation>, String>,
    ) -> Result<Vec<TestCoverageObservation>, String> {
        let split = partition(commands)?;
        if self.rows.get().is_some()
            || self.gate_sha256 != declaration_digest(&split.gate)?
            || self.ripr_sha256 != declaration_digest(&split.ripr)?
        {
            return Err("repeated gate or changed native declarations".into());
        }
        self.deadline.remaining()?;
        let observations = enumerate(&split.gate)?;
        self.rows
            .set(rows(Side::Gate, &split.gate, &observations)?)
            .map_err(|duplicate| {
                format!(
                    "duplicate native gate invocation ({} rows)",
                    duplicate.len()
                )
            })?;
        Ok(observations)
    }
}

fn required(name: &str) -> Result<String, String> {
    std::env::var(name)
        .map_err(|error| format!("missing native qualification input {name}: {error}"))
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn authorized(event: &str, body: &Value, sha: &str) -> bool {
    match event {
        "merge_group" => {
            body["merge_group"]["head_sha"] == sha
                && body["merge_group"]["base_ref"] == "refs/heads/main"
        }
        "workflow_dispatch" => matches!(
            body["ref"].as_str(),
            Some("main" | "refs/heads/main" | "master" | "refs/heads/master")
        ),
        "pull_request" => {
            let pr = &body["pull_request"];
            let labeled = |name: &str| {
                pr["labels"]
                    .as_array()
                    .is_some_and(|labels| labels.iter().any(|label| label["name"] == name))
            };
            // Only history sync and explicit requests against a non-main
            // base use full PR qualification. Ordinary main H stays cheap.
            let repo = &body["repository"]["full_name"];
            let stacked = body["action"] == "labeled"
                && body["label"]["name"] == "merge-ready"
                && pr["base"]["ref"].as_str().is_some_and(|r| {
                    !r.is_empty()
                        && r != "main"
                        && !r.starts_with("refs/")
                        && !r.contains(char::is_whitespace)
                })
                && repo.as_str().is_some_and(|r| !r.is_empty())
                && pr["base"]["repo"]["full_name"] == *repo
                && pr["head"]["repo"]["full_name"] == *repo;
            labeled("merge-ready") && (labeled("history-sync") || stacked)
        }
        _ => false,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    summary: Value,
    event: String,
    cargo: String,
    rustc: String,
}

fn snapshot(side: Side, split: &Partition, deadline: &NativeDeadline) -> Result<Snapshot, String> {
    let repository = required("GITHUB_REPOSITORY")?;
    let checkout = required("GITHUB_SHA")?;
    let run = required("GITHUB_RUN_ID")?;
    let attempt = required("GITHUB_RUN_ATTEMPT")?;
    let event = required("GITHUB_EVENT_NAME")?;
    let plan = required("RIPR_PLAN_DIGEST")?;
    let producer = if side == Side::Ripr {
        required("PACKED_PRODUCER")?
    } else {
        String::new()
    };
    if FilePolicyHost::current()? != FilePolicyHost::Linux
        || required("GITHUB_ACTIONS")? != "true"
        || !required("RIPR_LIB_TEST_AREAS")?.is_empty()
        || !hex(&checkout, 40)
        || !hex(&plan, 64)
        || side == Side::Ripr && !hex(&producer, 64)
        || !repository
            .split_once('/')
            .is_some_and(|(org, repo)| !org.is_empty() && !repo.is_empty() && !repo.contains('/'))
        || [&run, &attempt].iter().any(|s| {
            s.parse::<u64>().is_err()
                || s.starts_with('0')
                || !s.bytes().all(|b| b.is_ascii_digit())
        })
    {
        return Err(
            "native policy requires current Linux qualification and an unrestricted build".into(),
        );
    }
    let body: Value =
        serde_json::from_slice(&read_input(Path::new(&required("GITHUB_EVENT_PATH")?))?)
            .map_err(|e| e.to_string())?;
    if !authorized(&event, &body, &checkout) || body["repository"]["full_name"] != repository {
        return Err("native policy refused an unqualified event or foreign repository".into());
    }
    let git = |args: &[&str]| -> Result<String, String> {
        let mut command = vec!["--no-replace-objects"];
        command.extend_from_slice(args);
        deadline.probe("git", &command).map(|s| s.trim().to_owned())
    };
    if git(&["rev-parse", "--verify", "HEAD"])? != checkout
        || !git(&["status", "--porcelain=v1", "--untracked-files=all"])?.is_empty()
    {
        return Err("native policy requires a clean exact qualification checkout".into());
    }
    let tree = git(&["rev-parse", "--verify", "HEAD^{tree}"])?;
    let digest = |path: &str| -> Result<String, String> {
        let bytes = deadline.capture(PROBE_TIMEOUT, |timeout| {
            bounded_probe(
                "git",
                &[
                    "--no-replace-objects",
                    "show",
                    &format!("{checkout}:{path}"),
                ],
                timeout,
            )
        })?;
        let expected = hash(&bytes);
        if file_hash(path)? != expected {
            return Err(format!("native policy source changed: {path}"));
        }
        Ok(expected)
    };
    let summary = json!({
        "schema":SCHEMA,"repository":repository,"checkout":checkout,"tree":tree,
        "run":run,"attempt":attempt,"plan_digest":plan,"ledger_sha256":digest(LEDGER)?,"lock_sha256":digest("Cargo.lock")?,
        "gate_count":split.gate.len(),"ripr_count":split.ripr.len(),
        "gate_sha256":declaration_digest(&split.gate)?,"ripr_sha256":declaration_digest(&split.ripr)?,
        "side":side.name(),"producer":producer,"status":if side==Side::Gate {"full_proof_pending"} else {"prepared_verified"}
    });
    Ok(Snapshot {
        summary,
        event,
        cargo: deadline.probe("cargo", &["--version"])?.trim().to_string(),
        rustc: deadline.probe("rustc", &["-vV"])?.trim().to_string(),
    })
}

pub(crate) fn run_native_policy(
    args: &[String],
    gate: impl FnOnce(CoverageEnumeration) -> Result<(), String>,
) -> Result<(), String> {
    let side = match args {
        [side] if side == "gate" => Side::Gate,
        [side] if side == "ripr" => Side::Ripr,
        _ => return Err("ci-policy-native expects gate or ripr".into()),
    };
    let output = crate::reports_dir().join(format!("file-policy-native-{}.json", side.name()));
    prepare_output(&output)?;
    let deadline = NativeDeadline::start();
    let split = partition(&crate::read_file_policy_test_commands(LEDGER)?)?;
    let before = snapshot(side, &split, &deadline)?;
    let github_output = required("GITHUB_OUTPUT")?;
    validate_components(Path::new(&github_output), true)?;
    let (observations, products) = match side {
        Side::Gate => {
            let pending = PendingReceipt::new(&split, deadline.clone())?;
            gate(CoverageEnumeration::HostedGate(pending.clone()))?;
            (
                Arc::into_inner(pending.rows)
                    .ok_or("native gate still running")?
                    .into_inner()
                    .ok_or("hosted policy omitted its native obligations")?,
                Value::Null,
            )
        }
        Side::Ripr => {
            let prepared = Prepared::load(&before, &split.ripr, &deadline)?;
            let observed = validate_test_covered_by_with(
                LEDGER,
                &split.ripr,
                FilePolicyHost::Linux,
                |argv| prepared.list(argv, &deadline),
            )?;
            (rows(side, &split.ripr, &observed)?, prepared.inventory())
        }
    };
    deadline.remaining()?;
    if snapshot(side, &split, &deadline)? != before {
        return Err(
            "native policy source, producer or toolchain changed during enumeration".into(),
        );
    }
    let mut summary = before.summary;
    let bytes = serde_json::to_vec(
        &json!({"context":summary,"host":"linux","cargo":before.cargo,"rustc":before.rustc,
        "rows":observations,"products":products}),
    )
    .map_err(|e| e.to_string())?;
    summary["inventory_sha256"] = json!(hash(&bytes));
    deadline.remaining()?;
    publish_receipt_with(&output, &bytes, |file, bytes| file.write_all(bytes))?;
    let publish = || -> Result<(), String> {
        deadline.remaining()?;
        if read_input(&output)? != bytes {
            return Err("native receipt changed before publication".into());
        }
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(github_output)
            .map_err(|e| e.to_string())?;
        writeln!(file, "native_inventory={summary}").map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())
    };
    if let Err(error) = publish() {
        return match clear_output(&output) {
            Ok(()) => Err(error),
            Err(cleanup) => Err(format!("{error}; {cleanup}")),
        };
    }
    println!(
        "file-policy native {}: {} declarations, {} ({:?})",
        side.name(),
        observations.len(),
        summary["status"],
        deadline.started.elapsed()
    );
    Ok(())
}

/// Receipt producer leaves 30 seconds of its 1,200-second envelope for the
/// owned-process termination/drain path and final fail-closed cleanup. This is
/// cooperative with ordinary filesystem/scheduler behavior, not a hard OS deadline.
const NATIVE_RECEIPT_WORK_BUDGET: Duration = Duration::from_secs(1_170);
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NativeDeadline {
    started: std::time::Instant,
}
impl NativeDeadline {
    fn start() -> Self {
        Self {
            started: std::time::Instant::now(),
        }
    }
    fn remaining(&self) -> Result<Duration, String> {
        remaining_native_budget(NATIVE_RECEIPT_WORK_BUDGET, self.started.elapsed())
    }
    pub(super) fn capture<T>(
        &self,
        nominal: Duration,
        capture: impl FnOnce(Duration) -> Result<T, String>,
    ) -> Result<T, String> {
        let timeout = nominal.min(self.remaining()?);
        let captured = capture(timeout);
        match (captured, self.remaining()) {
            (Ok(value), Ok(_)) => Ok(value),
            (Err(error), Ok(_)) | (Ok(_), Err(error)) => Err(error),
            (Err(error), Err(deadline)) => Err(format!("{error}; {deadline}")),
        }
    }
    fn probe(&self, program: &str, args: &[&str]) -> Result<String, String> {
        let bytes = self.capture(PROBE_TIMEOUT, |timeout| {
            bounded_probe(program, args, timeout)
        })?;
        String::from_utf8(bytes)
            .map_err(|error| format!("native receipt {program} probe output is not UTF-8: {error}"))
    }
    #[cfg(test)]
    fn timeout(&self, nominal: Duration) -> Result<Duration, String> {
        Ok(nominal.min(self.remaining()?))
    }
}
fn remaining_native_budget(budget: Duration, elapsed: Duration) -> Result<Duration, String> {
    budget
        .checked_sub(elapsed)
        .filter(|left| !left.is_zero())
        .ok_or_else(|| "native receipt aggregate deadline exhausted".to_string())
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

fn bounded_probe(program: &str, args: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
    bounded_probe_with_limit(program, args, timeout, 8 * 1024 * 1024)
}

fn bounded_probe_with_limit(
    program: &str,
    args: &[&str],
    timeout: Duration,
    stdout_limit: usize,
) -> Result<Vec<u8>, String> {
    let args: Vec<String> = args.iter().map(|value| (*value).to_string()).collect();
    let output = crate::run::capture_bytes_in_dir_with_budget(
        Path::new(program),
        &args,
        (Path::new("."), None),
        &[],
        crate::run::ByteCaptureBudget {
            timeout,
            stdout_bytes: stdout_limit,
            stderr_bytes: 64 * 1024,
        },
        "file-policy native receipt probe",
    )?;
    if output.timed_out {
        return Err(format!("native receipt {program} probe timed out"));
    }
    if !output.status.is_some_and(|status| status.success()) {
        return Err(format!("native receipt {program} probe failed"));
    }
    Ok(output.stdout)
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
const INPUT_LIMIT: u64 = 64 * 1024 * 1024;
/// Refuses symlinks and special files before opening. This check and the later
/// open are not atomic against a concurrent hostile filesystem mutation.
/// Build each path to inspect, never probing a Windows drive/UNC prefix
/// without its root. Drive-relative and root-without-drive paths are refused.
fn inspection_paths(path: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    #[cfg(windows)]
    if path.has_root() && !path.is_absolute() {
        return Err("rooted path without drive is unsupported".into());
    }
    let mut current = std::path::PathBuf::new();
    let mut parts = path.components();
    let mut paths = Vec::new();
    while let Some(part) = parts.next() {
        if matches!(part, std::path::Component::ParentDir) {
            return Err("path contains parent traversal".into());
        }
        if matches!(part, std::path::Component::Prefix(_)) {
            current.push(part.as_os_str());
            match parts.next() {
                Some(std::path::Component::RootDir) => {
                    current.push(std::path::Component::RootDir.as_os_str())
                }
                _ => return Err("drive-relative path is unsupported".into()),
            }
        } else {
            current.push(part.as_os_str());
        }
        paths.push(current.clone());
    }
    if paths.is_empty() {
        return Err("native input path is empty".into());
    }
    Ok(paths)
}

fn validate_components(path: &Path, final_file: bool) -> Result<(), String> {
    let paths = inspection_paths(path)?;
    for (index, current) in paths.iter().enumerate() {
        let metadata = fs::symlink_metadata(current)
            .map_err(|e| format!("cannot inspect {}: {e}", current.display()))?;
        let kind = metadata.file_type();
        if kind.is_symlink() {
            return Err(format!(
                "native input path contains symlink: {}",
                current.display()
            ));
        }
        let last = index + 1 == paths.len();
        if (last && final_file && !kind.is_file()) || ((!last || !final_file) && !kind.is_dir()) {
            return Err(format!(
                "native input path is not an expected regular file/directory: {}",
                current.display()
            ));
        }
    }
    Ok(())
}

fn read_input(path: &Path) -> Result<Vec<u8>, String> {
    validate_components(path, true)?;
    let file = fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(INPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    check_input_budget(path, &bytes)?;
    Ok(bytes)
}

fn check_input_budget(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > INPUT_LIMIT {
        return Err(format!("{} exceeds input budget", path.display()));
    }
    Ok(())
}

fn file_hash(path: &str) -> Result<String, String> {
    read_input(Path::new(path)).map(|bytes| hash(&bytes))
}

/// Check existing output ancestors without following symlinks. Missing
/// directories are permitted for later creation. This is not atomic with
/// removal, directory creation, or publication against concurrent mutation.
fn validate_output_parent(output: &Path) -> Result<(), String> {
    let parent = output.parent().ok_or("receipt has no parent")?;
    if parent.as_os_str().is_empty() {
        return Ok(());
    }
    for current in inspection_paths(parent)? {
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "receipt output parent contains symlink: {}",
                    current.display()
                ));
            }
            Ok(metadata) if !metadata.file_type().is_dir() => {
                return Err(format!(
                    "receipt output parent is not a directory: {}",
                    current.display()
                ));
            }
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => {
                return Err(format!(
                    "cannot inspect receipt output parent {}: {error}",
                    current.display()
                ));
            }
        }
    }
    Ok(())
}

fn prepare_output(output: &Path) -> Result<(), String> {
    validate_output_parent(output)?;
    clear_output(output)
}
fn clear_output(output: &Path) -> Result<(), String> {
    match fs::remove_file(output) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot clear receipt: {error}")),
    }
}

/// Publish only complete bytes. The temporary path is owned only after an
/// exclusive create; a preexisting path is never overwritten or removed.
fn publish_receipt_with(
    output: &Path,
    bytes: &[u8],
    write: impl FnOnce(&mut fs::File, &[u8]) -> std::io::Result<()>,
) -> Result<(), String> {
    // v2 writes exactly the encoded document. Include any trailing bytes
    // in the same budget as the post-publication readback.
    check_input_budget(output, bytes)?;
    validate_output_parent(output)?;
    let parent = output.parent().ok_or("receipt has no parent")?;
    fs::create_dir_all(parent).map_err(|e| format!("cannot create receipt directory: {e}"))?;
    validate_output_parent(output)?;
    // Different publications in one process must not share an owned temporary
    // path. This does not relax the fixed output's single-producer requirement.
    static TEMP_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = TEMP_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = parent.join(format!(
        ".{RECEIPT_NAME}.{}.{sequence}.tmp",
        std::process::id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| format!("cannot exclusively create receipt temporary file: {e}"))?;
    let written = write(&mut file, bytes).and_then(|()| file.flush());
    drop(file);
    let result = written.and_then(|()| {
        validate_output_parent(output).map_err(std::io::Error::other)?;
        fs::rename(&temp, output)
    });
    if let Err(error) = result {
        return match fs::remove_file(&temp) {
            Ok(()) => Err(format!("cannot publish receipt: {error}")),
            Err(cleanup) => Err(format!(
                "cannot publish receipt: {error}; cannot remove owned temporary file: {cleanup}"
            )),
        };
    }
    Ok(())
}
