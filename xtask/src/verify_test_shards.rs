//! `cargo xtask verify-test-shards` (#10507): the verdict on the hosted required
//! test phase when `rust-test-shards.yml` runs it as `--partition hash:N/N`
//! jobs.
//!
//! Four green shard jobs are not yet the one unpartitioned `cargo nextest run
//! --workspace --profile ci`. This command accepts the shards only when
//! together they are conservation of that run:
//!
//! - every shard retained a status of `0`, a run context naming this repository,
//!   checkout, run, attempt, profile, partition and command with `nextest_exit=0`,
//!   with input blobs resolved independently from that expected checkout commit,
//!   and a JUnit report that is complete, reports no failure or error, and whose
//!   declared test count equals its testcase elements;
//! - every shard's JUnit testcase identities (`classname name`, the binary id and
//!   test name that `cargo nextest list --message-format oneline` prints) are
//!   exactly its own partition list, so a forged, truncated or substituted
//!   report cannot stand in for the tests the partition selects;
//! - the partition lists are pairwise disjoint and equal to the full workspace
//!   list.
//!
//! A partial "re-run failed jobs" uploads fresh artifacts only for the re-run
//! shards (#10605), so each shard's evidence is read from its latest attempt at
//! or before the verifying attempt; the run-context check binds the chosen
//! artifact to this repository, checkout, run, partition and its own attempt,
//! so a shard accepted from an earlier attempt is still exactly this run's
//! work on this checkout. The combined receipt discloses the attempts used.
//!
//! With `--by-target-kind` the shards divide the workspace by kind of test target
//! instead of by hash (`target_kind`), so no shard holds a full workspace list.
//! The cover is then proved by program: the programs the shards built must be
//! exactly the test targets of the retained `cargo metadata`. With
//! `--check-covered-by` the lists also answer the `covered_by` test selectors that
//! the gates job of the same run left to them (RIPR-SPEC-0280 Rule 12).
//!
//! It then writes one combined `junit.xml` and `run-context.txt`, the files the
//! unpartitioned step retained, so consumers of the `<artifact>-nextest-<attempt>`
//! evidence read the same shape, plus `shards-summary.txt`. Any problem is a
//! failure; a missing file is a failure, never a pass.
//!
//! The default expectation is the required shards' command. `--all-features`
//! opts into the Test Analytics variant (#12916): the same hash partitions and
//! `ci` profile, with the `--all-features` selection that lane has always run.
//! The flag changes only the expected `command` receipt (and its combined
//! echo); every other conservation check is unchanged.
//! Analytics also requires a successful doctest status from the selected
//! shard 1 artifact before publishing the combined evidence.
//!
//! The required Linux caller also supplies `--require-native-list-supervision`.
//! That expectation comes from the caller, so removing supervision metadata
//! cannot downgrade its current artifacts to the legacy command contract.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

mod target_kind;

// Whole-receipt budgets for the verifier. See docs/CI.md for the measured
// workspace reports. A shell exit status has at most three digits plus LF.
const STATUS_BYTES: usize = 4;
const FILE_POLICY_LEDGER: &str = "policy/non-rust-allowlist.toml";
const CONTEXT_BYTES: usize = 8 * 1024;
const LIST_BYTES: usize = 16 * 1024 * 1024;
const JUNIT_BYTES: usize = 32 * 1024 * 1024;
const NATIVE_ARGV_BYTES: usize = 32 * 1024;

struct Options {
    dir: PathBuf,
    artifact: String,
    attempt: String,
    repository: String,
    sha: String,
    run_id: String,
    shards: u32,
    out: PathBuf,
    all_features: bool,
    require_native_list_supervision: bool,
    by_target_kind: bool,
    check_covered_by: bool,
    producer_id: Option<String>,
    plan_digest: Option<String>,
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let options = parse_options(args)?;
    fs::create_dir_all(&options.out)
        .map_err(|err| format!("cannot create {}: {err}", options.out.display()))?;
    // A rejected run must not leave a previous run's accepted receipts behind.
    for name in ["junit.xml", "run-context.txt", "shards-summary.txt"] {
        let path = options.out.join(name);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("cannot clear {}: {err}", path.display())),
        }
    }
    let expected_blobs = expected_input_blobs(Path::new("."), &options.sha);
    let outcome = verify(&options, expected_blobs);
    write(&options.out.join("shards-summary.txt"), &outcome.summary)?;
    println!("{}", outcome.summary);
    if outcome.problems.is_empty() {
        write(&options.out.join("junit.xml"), &outcome.junit)?;
        write(&options.out.join("run-context.txt"), &outcome.context)?;
        return Ok(());
    }
    for problem in &outcome.problems {
        println!("::error::{problem}");
    }
    Err(format!(
        "verify-test-shards: {} problem(s); the hosted shards are not a complete green run",
        outcome.problems.len()
    ))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|err| format!("cannot write {}: {err}", path.display()))
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut values: BTreeMap<&str, String> = BTreeMap::new();
    let mut all_features = false;
    let mut require_native_list_supervision = false;
    let mut packed = false;
    let mut by_target_kind = false;
    let mut check_covered_by = false;
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        if flag == "--all-features" {
            all_features = true;
            continue;
        }
        if flag == "--packed" {
            if packed {
                return Err("duplicate --packed".into());
            }
            packed = true;
            continue;
        }
        if flag == "--by-target-kind" {
            by_target_kind = true;
            continue;
        }
        if flag == "--check-covered-by" {
            check_covered_by = true;
            continue;
        }
        if flag == "--require-native-list-supervision" {
            require_native_list_supervision = true;
            continue;
        }
        let name = match flag.as_str() {
            "--dir" => "dir",
            "--artifact" => "artifact",
            "--attempt" => "attempt",
            "--repository" => "repository",
            "--sha" => "sha",
            "--run-id" => "run-id",
            "--shards" => "shards",
            "--out" => "out",
            "--producer-id" => "producer_id",
            "--plan-digest" => "plan_digest",
            other => return Err(format!("verify-test-shards: unknown argument `{other}`")),
        };
        let value = iter
            .next()
            .ok_or_else(|| format!("verify-test-shards: {flag} needs a value"))?;
        if values.insert(name, value.clone()).is_some() {
            return Err(format!("duplicate {flag}"));
        }
    }
    let take = |name: &str| {
        values
            .get(name)
            .cloned()
            .ok_or_else(|| format!("verify-test-shards: --{name} is required"))
    };
    let shards: u32 = take("shards")?
        .parse()
        .map_err(|err| format!("verify-test-shards: --shards must be a number: {err}"))?;
    if shards == 0 {
        return Err("verify-test-shards: --shards must be at least 1".to_string());
    }
    let producer_id = values.get("producer_id").cloned();
    let plan_digest = values.get("plan_digest").cloned();
    if packed != producer_id.is_some()
        || packed != plan_digest.is_some()
        || packed && !require_native_list_supervision
        || producer_id.iter().chain(plan_digest.iter()).any(|id| {
            id.len() != 64
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
    {
        return Err(
            "packed mode requires native supervision and exact plan and producer SHA-256 digests"
                .into(),
        );
    }
    if require_native_list_supervision && (all_features || shards != 2) {
        return Err("native listing supervision requires the default two-shard caller".to_string());
    }
    if by_target_kind && (packed || !require_native_list_supervision) {
        return Err("shards by target kind require the supervised two-job caller".to_string());
    }
    if check_covered_by && !by_target_kind {
        return Err("--check-covered-by requires shards by target kind".to_string());
    }
    let attempt = take("attempt")?;
    if attempt.parse::<u32>().is_err() {
        return Err(format!(
            "verify-test-shards: --attempt must be a number, got {attempt:?}"
        ));
    }
    Ok(Options {
        dir: PathBuf::from(take("dir")?),
        artifact: take("artifact")?,
        attempt,
        repository: take("repository")?,
        sha: take("sha")?,
        run_id: take("run-id")?,
        shards,
        out: PathBuf::from(take("out")?),
        all_features,
        require_native_list_supervision,
        by_target_kind,
        check_covered_by,
        producer_id,
        plan_digest,
    })
}

struct Outcome {
    problems: Vec<String>,
    summary: String,
    junit: String,
    context: String,
}

fn verify(options: &Options, expected_blobs: Result<Vec<String>, String>) -> Outcome {
    let mut problems = Vec::new();
    let expected_blobs = match expected_blobs {
        Ok(blobs) => Some(blobs),
        Err(why) => {
            problems.push(format!("expected checkout input blobs: {why}"));
            None
        }
    };
    let mut summary = String::from("### Shard cover\n");
    let mut suites = String::new();
    let mut union: Vec<String> = Vec::new();
    let mut total_tests = 0u64;
    let mut first_context = String::new();
    let mut first_environment = String::new();
    let mut first_dir = None;
    let mut used_attempts = BTreeSet::new();
    let singleton = singleton_shard(options);
    let mut cover = target_kind::Cover::default();

    for shard in 1..=options.shards {
        let tag = format!("shard {shard}");
        let (dir, shard_attempt) = match select_shard_dir(options, shard, &singleton) {
            Ok(Some(selected)) => selected,
            Ok(None) => {
                problems.push(format!(
                    "{tag}: artifact is missing for attempts 1..={}",
                    options.attempt
                ));
                summary.push_str(&format!("{tag}: no artifact\n"));
                continue;
            }
            Err(why) => {
                problems.push(format!("{tag}: {why}"));
                summary.push_str(&format!("{tag}: invalid artifact layout or attempt\n"));
                continue;
            }
        };
        if shard == 1 {
            first_dir = Some(dir.clone());
            if options.all_features
                && let Some(status) =
                    read_named(&dir, "doctest.status", STATUS_BYTES, &tag, &mut problems)
                && status.trim() != "0"
            {
                problems.push(format!("{tag}: doctest status is `{}`", status.trim()));
            }
        }
        if shard == 1
            && let Some(pin) = &options.producer_id
        {
            check_retained_producer(&dir, pin, options, &mut problems);
        }
        if options.producer_id.is_some() && shard_attempt.to_string() != options.attempt {
            problems.push(format!(
                "{tag}: packed readers require current-attempt evidence"
            ));
        }
        used_attempts.insert(shard_attempt);
        let list = read_named(
            &dir,
            &format!("list-{shard}.txt"),
            LIST_BYTES,
            &tag,
            &mut problems,
        );
        let list_lines: BTreeSet<String> = list
            .as_deref()
            .map(|text| lines_of(text).collect())
            .unwrap_or_default();
        if let Some(text) = &list {
            union.extend(lines_of(text));
        }

        let selection = if options.by_target_kind {
            cover.read_shard(&dir, shard, &tag, &list_lines, &mut problems)
        } else {
            None
        };

        let status = read_named(
            &dir,
            &format!("shard-{shard}.status"),
            STATUS_BYTES,
            &tag,
            &mut problems,
        );
        match status.as_deref().map(str::trim) {
            Some("0") => {}
            Some(raw) => {
                problems.push(format!("{tag}: nextest status is `{raw}`"));
                // Only render canonical shell exit codes from the shard artifact.
                let observation = match raw.parse::<u8>() {
                    Ok(code) if code.to_string() == raw => format!("recorded nextest exit {code}"),
                    _ => "invalid nextest status".to_string(),
                };
                summary.push_str(&format!("{tag} (attempt {shard_attempt}): {observation}\n"));
            }
            None => summary.push_str(&format!(
                "{tag} (attempt {shard_attempt}): nextest status unavailable\n"
            )),
        }

        if let Some(context) =
            read_named(&dir, "run-context.txt", CONTEXT_BYTES, &tag, &mut problems)
        {
            check_context(&context, options, shard, shard_attempt, &tag, &mut problems);
            match native_list_mode(&context, options) {
                Ok(true) => check_native_list_evidence(
                    &dir,
                    shard,
                    &tag,
                    options.producer_id.is_some(),
                    options.by_target_kind.then_some(selection.as_deref()),
                    &mut problems,
                ),
                Ok(false) => {}
                Err(error) => problems.push(format!("{tag}: {error}")),
            }
            let environment = environment_of(&context);
            check_environment(&environment, expected_blobs.as_deref(), &tag, &mut problems);
            if shard == 1 {
                first_context = context;
                first_environment = environment;
            } else if environment != first_environment {
                problems.push(format!(
                    "{tag}: run-context tool versions or input blobs differ from shard 1"
                ));
            }
        }

        let mut tests = 0u64;
        if let Some(junit) = read_named(&dir, "junit.xml", JUNIT_BYTES, &tag, &mut problems) {
            match check_junit(&junit, &list_lines, &tag) {
                Ok((count, body)) => {
                    tests = count;
                    suites.push_str(&body);
                }
                Err(found) => problems.extend(found),
            }
        }
        total_tests += tests;
        summary.push_str(&format!(
            "shard {shard}: listed {}, junit tests {tests} (attempt {shard_attempt})\n",
            list_lines.len()
        ));
    }

    // Only a selected first shard owns this list. Never turn a caller's
    // artifact prefix into a fallback path after discovery has failed.
    let full_list = match first_dir {
        // By target kind the programs prove the cover, so the shards' own lists
        // are the workspace list; a test in both is still reported below.
        _ if options.by_target_kind => Some(
            union
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Some(dir) => read_named(
            &dir,
            "list-all.txt",
            LIST_BYTES,
            "full workspace list",
            &mut problems,
        ),
        None => {
            problems.push("full workspace list: list-all.txt is missing".to_string());
            None
        }
    };
    let all_lines: BTreeSet<String> = match full_list {
        Some(text) => {
            let mut lines = BTreeSet::new();
            for line in lines_of(&text) {
                if !lines.insert(line.clone()) {
                    problems.push(format!(
                        "full workspace list repeats test identity `{line}`"
                    ));
                }
            }
            lines
        }
        None => BTreeSet::new(),
    };
    if all_lines.is_empty() {
        problems.push("the full workspace test list is empty".to_string());
    }
    union.sort();
    let mut duplicated = BTreeSet::new();
    for pair in union.windows(2) {
        if pair[0] == pair[1] {
            duplicated.insert(pair[0].clone());
        }
    }
    let union_set: BTreeSet<String> = union.iter().cloned().collect();
    let missing: Vec<&String> = all_lines.difference(&union_set).collect();
    let extra: Vec<&String> = union_set.difference(&all_lines).collect();
    summary.push_str(&format!(
        "workspace tests listed: {}\njunit tests across shards: {total_tests}\n\
         duplicated across shards: {}\nmissing from shards: {}\nnot in workspace list: {}\n",
        all_lines.len(),
        duplicated.len(),
        missing.len(),
        extra.len()
    ));
    for (what, names) in [
        (
            "duplicated across shards",
            duplicated.iter().collect::<Vec<_>>(),
        ),
        ("missing from shards", missing),
        ("not in workspace list", extra),
    ] {
        if let Some(first) = names.first() {
            problems.push(format!("{} test(s) {what}, e.g. `{first}`", names.len()));
        }
    }
    if total_tests != all_lines.len() as u64 {
        problems.push(format!(
            "shard JUnit reports total {total_tests} tests against {} workspace tests",
            all_lines.len()
        ));
    }

    if options.by_target_kind {
        summary.push_str(&cover.summary());
    }
    if options.check_covered_by {
        // The gates job left these selectors here (RIPR-SPEC-0280 Rule 12).
        match crate::policy::check_selectors_in_test_lists(FILE_POLICY_LEDGER, &union_set) {
            Ok(count) => summary.push_str(&format!("covered_by selectors checked: {count}\n")),
            Err(found) => problems.extend(found),
        }
    }
    if !problems.is_empty() {
        summary.push_str(&format!(
            "Shard verification rejected at attempt {}. Problems: {}.\n",
            options.attempt,
            problems.len()
        ));
    }

    let junit = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <testsuites name=\"nextest-run\" tests=\"{total_tests}\" failures=\"0\" errors=\"0\">\n\
         {suites}</testsuites>\n"
    );
    let context = combined_context(&first_context, options, &used_attempts);
    Outcome {
        problems,
        summary,
        junit,
        context,
    }
}

/// A partial "re-run failed jobs" uploads fresh artifacts only for the
/// re-run shards (#10605), so a shard's evidence is its latest artifact for
/// this run at or before the verifying attempt. Suffixes that are not
/// attempts, or name a future attempt, are not evidence. Eligible numeric
/// suffixes must use canonical decimal spelling: aliases would make selection
/// depend on directory enumeration order or permit fallback past newer evidence.
fn select_shard_dir(
    options: &Options,
    shard: u32,
    singleton: &Result<Option<(u32, u32)>, String>,
) -> Result<Option<(PathBuf, u32)>, String> {
    if let Some((observed_shard, attempt)) = singleton.as_ref().map_err(Clone::clone)? {
        return Ok((*observed_shard == shard).then(|| (options.dir.clone(), *attempt)));
    }

    let Ok(current) = options.attempt.parse::<u32>() else {
        return Ok(None);
    };
    let prefix = format!("{}-nextest-shard-{shard}-", options.artifact);
    let mut best: Option<(PathBuf, u32)> = None;
    for entry in artifact_entries(&options.dir)? {
        let (entry, _) = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Ok(attempt) = suffix.parse::<u32>() else {
            continue;
        };
        if attempt == 0 || attempt > current {
            continue;
        }
        if suffix != attempt.to_string() {
            return Err(format!(
                "noncanonical artifact attempt suffix `{suffix}` for attempt {attempt}"
            ));
        }
        if best
            .as_ref()
            .is_none_or(|(_, best_attempt)| attempt > *best_attempt)
        {
            best = Some((entry.path(), attempt));
        }
    }
    Ok(best)
}

/// The pinned download action extracts a single pattern match directly into
/// `--dir`, including any archive-internal nesting. Its artifact name is then
/// unavailable: the workflow download filter owns that prefix boundary. Never
/// reinterpret an artifact-named child as flat, or combine the two layouts.
/// The receipt supplies only discovery identity; all ordinary checks below
/// still validate its context, status, inputs, XML and complete partition cover.
fn singleton_shard(options: &Options) -> Result<Option<(u32, u32)>, String> {
    check_download_root(&options.dir)?;
    let mut contexts = Vec::new();
    let mut named = false;
    for entry in artifact_entries(&options.dir)? {
        let (entry, kind) = entry?;
        let path = entry.path();
        if kind.is_dir()
            && entry
                .file_name()
                .to_string_lossy()
                .contains("-nextest-shard-")
        {
            named = true;
        } else if kind.is_dir() {
            find_files(&path, "run-context.txt", &mut contexts)?;
        } else if entry.file_name() == "run-context.txt" {
            contexts.push(path);
        }
    }
    if contexts.is_empty() {
        return Ok(None);
    }
    if named {
        return Err("mixed singleton and artifact-named shard layouts".to_string());
    }
    let [context_path] = contexts.as_slice() else {
        return Err(format!(
            "singleton layout has {} run contexts",
            contexts.len()
        ));
    };
    let context = read_receipt(context_path, CONTEXT_BYTES)
        .map_err(|err| format!("cannot read singleton run context: {err}"))?;
    let identity = |key: &str| -> Result<&str, String> {
        let values: Vec<_> = context
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(name, _)| name.trim() == key)
            .collect();
        match values.as_slice() {
            [(name, value)] if *name == key => Ok(*value),
            _ => Err(format!(
                "singleton run context needs one canonical `{key}` assignment"
            )),
        }
    };
    let positive = |value: &str| -> Result<u32, String> {
        match value.parse::<u32>() {
            Ok(value_number) if value_number > 0 && value_number.to_string() == value => {
                Ok(value_number)
            }
            _ => Err(format!(
                "singleton identity `{value}` is not a canonical positive integer"
            )),
        }
    };
    let attempt = positive(identity("run_attempt")?)?;
    let current = options
        .attempt
        .parse::<u32>()
        .map_err(|err| err.to_string())?;
    if attempt > current {
        return Err(format!(
            "singleton attempt {attempt} is later than verifying attempt {current}"
        ));
    }
    let partition = identity("shard")?;
    let (number, count) = partition
        .split_once('/')
        .ok_or_else(|| "singleton shard identity needs a partition".to_string())?;
    let shard = positive(number)?;
    let count = positive(count)?;
    if count != options.shards || shard > count {
        return Err(format!(
            "singleton partition `{partition}` does not name an expected shard"
        ));
    }
    Ok(Some((shard, attempt)))
}

/// List lines with terminal colour escapes removed: the hosted job sets
/// `CARGO_TERM_COLOR=always`, which nextest honours when it lists.
fn lines_of(text: &str) -> impl Iterator<Item = String> + '_ {
    text.lines()
        .map(strip_ansi)
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
}

fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        if chars.next() == Some('[') {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

/// Read one extra byte to distinguish an exact fit from a truncated receipt.
/// The bound applies to the open stream even when the file grows during a read.
fn read_receipt(path: &Path, limit: usize) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|err| err.to_string())?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    if bytes.len() > limit {
        return Err(format!("receipt exceeds {limit} bytes"));
    }
    String::from_utf8(bytes).map_err(|err| err.to_string())
}

/// The archive root moves with the optional report paths a shard also uploads,
/// so files are found by name below the shard's artifact directory. Two members
/// with one name are ambiguous, so neither is trusted.
fn read_named(
    dir: &Path,
    name: &str,
    limit: usize,
    tag: &str,
    problems: &mut Vec<String>,
) -> Option<String> {
    let mut found = Vec::new();
    if let Err(err) = find_files(dir, name, &mut found) {
        problems.push(format!("{tag}: cannot locate {name}: {err}"));
        return None;
    }
    match found.as_slice() {
        [path] => match read_receipt(path, limit) {
            Ok(text) => Some(text),
            Err(err) => {
                problems.push(format!("{tag}: cannot read {name}: {err}"));
                None
            }
        },
        [] => {
            problems.push(format!("{tag}: {name} is missing"));
            None
        }
        _ => {
            problems.push(format!(
                "{tag}: {name} is ambiguous ({} members)",
                found.len()
            ));
            None
        }
    }
}

/// Inspect components in lookup order, before reading through them. Rebuilding
/// the prefix also removes trailing separators that would dereference a link.
/// The caller supplies a stable download and a separate trusted output. These
/// metadata checks are not atomic with later directory reads or file opens.
fn check_download_root(dir: &Path) -> Result<(), String> {
    let mut prefix = PathBuf::new();
    for part in dir.components() {
        if part == Component::ParentDir {
            return Err("artifact directory contains `..`".into());
        }
        prefix.push(part);
        if !matches!(part, Component::Prefix(_)) && !artifact_kind(&prefix)?.is_dir() {
            return Err("artifact path component is not a directory".into());
        }
    }
    Ok(())
}

fn artifact_kind(path: &Path) -> Result<fs::FileType, String> {
    let metadata =
        fs::symlink_metadata(path).map_err(|err| format!("cannot inspect artifact path: {err}"))?;
    let kind = metadata.file_type();
    if kind.is_symlink() {
        return Err("symlink in shard artifact path".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("reparse point in shard artifact path".into());
        }
    }
    if !kind.is_dir() && !kind.is_file() {
        return Err("special file in shard artifact".into());
    }
    Ok(kind)
}

/// A skipped entry could hide a second receipt or a newer attempt. Require
/// ordinary members throughout every directory we inspect, even for extras.
fn artifact_entries(
    dir: &Path,
) -> Result<impl Iterator<Item = Result<(fs::DirEntry, fs::FileType), String>>, String> {
    let entries = fs::read_dir(dir).map_err(|err| format!("cannot list shard artifact: {err}"))?;
    Ok(entries.map(|entry| {
        let entry = entry.map_err(|err| format!("cannot inspect artifact layout: {err}"))?;
        let kind = artifact_kind(&entry.path())?;
        Ok((entry, kind))
    }))
}

fn find_files(dir: &Path, name: &str, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in artifact_entries(&dir)? {
            let (entry, kind) = entry?;
            if entry.file_name() == name {
                if !kind.is_file() {
                    return Err(format!("{name} is a directory"));
                }
                found.push(entry.path());
            } else if kind.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

const PARTITION_KEYS: [&str; 9] = [
    "repository=",
    "checkout_sha=",
    "run_id=",
    "run_attempt=",
    "profile=",
    "shard=",
    "command=",
    "test_targets=",
    "nextest_exit=",
];

/// The tool-version and blob-identity lines, which every shard must share.
fn environment_of(context: &str) -> String {
    context
        .lines()
        .filter(|line| !PARTITION_KEYS.iter().any(|key| line.starts_with(key)))
        .map(|line| format!("{line}\n"))
        .collect()
}

const INPUT_PATHS: [&str; 4] = [
    "Cargo.lock",
    ".config/nextest.toml",
    ".github/workflows/rust-gates.yml",
    ".github/workflows/rust-test-shards.yml",
];
const INPUT_HEADER: &str =
    "input_blobs (Cargo.lock, nextest.toml, rust-gates.yml, rust-test-shards.yml):";

fn is_blob_id(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Resolve the immutable expected inputs independently of the shard receipts.
/// The workflow supplies its checkout SHA; dirty files, the index and receipt
/// consensus cannot replace the four ordinary files at that commit.
fn expected_input_blobs(root: &Path, sha: &str) -> Result<Vec<String>, String> {
    if !is_blob_id(sha) {
        return Err("--sha must name a full 40-hex checkout commit".to_string());
    }
    let git = |args: Vec<String>| crate::run::run_output_owned_in("git", &args, root);
    let commit = git(vec![
        "--no-replace-objects".to_string(),
        "rev-parse".to_string(),
        "--verify".to_string(),
        format!("{sha}^{{commit}}"),
    ])?;
    if commit.trim() != sha {
        return Err("--sha does not name the expected checkout commit".to_string());
    }
    let mut args = vec![
        "--no-replace-objects".to_string(),
        "ls-tree".to_string(),
        "--full-tree".to_string(),
        "-r".to_string(),
        sha.to_string(),
        "--".to_string(),
    ];
    args.extend(INPUT_PATHS.map(str::to_string));
    let tree = git(args)?;
    parse_input_tree(&tree)
}

fn parse_input_tree(tree: &str) -> Result<Vec<String>, String> {
    let mut blobs = BTreeMap::new();
    for row in tree.lines() {
        let (metadata, path) = row.split_once('\t').ok_or("malformed input tree row")?;
        let fields: Vec<&str> = metadata.split_whitespace().collect();
        if fields.len() != 3
            || !matches!(fields[0], "100644" | "100755")
            || fields[1] != "blob"
            || !is_blob_id(fields[2])
            || !INPUT_PATHS.contains(&path)
            || blobs.insert(path, fields[2]).is_some()
        {
            return Err(format!("expected an ordinary input blob at `{path}`"));
        }
    }
    INPUT_PATHS
        .iter()
        .map(|path| {
            blobs
                .get(path)
                .map(|blob| (*blob).to_string())
                .ok_or_else(|| format!("checkout has no input blob at `{path}`"))
        })
        .collect()
}

/// Require the producer's exact ordered block, anchored to the expected commit.
/// Agreement between shards remains necessary, but is not input authority.
fn check_environment(
    environment: &str,
    expected_blobs: Option<&[String]>,
    tag: &str,
    problems: &mut Vec<String>,
) {
    for tool in ["cargo-nextest ", "rustc ", "cargo "] {
        if !environment.lines().any(|line| line.starts_with(tool)) {
            problems.push(format!(
                "{tag}: run-context has no `{}` version",
                tool.trim()
            ));
        }
    }
    let lines: Vec<&str> = environment.lines().collect();
    let headers: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.starts_with("input_blobs").then_some(index))
        .collect();
    let [header] = headers.as_slice() else {
        problems.push(format!(
            "{tag}: run-context must have one input_blobs header"
        ));
        return;
    };
    if lines[*header] != INPUT_HEADER {
        problems.push(format!(
            "{tag}: run-context input_blobs header is not canonical"
        ));
        return;
    }
    let blobs = &lines[*header + 1..];
    if blobs.len() != INPUT_PATHS.len() || blobs.iter().any(|blob| !is_blob_id(blob)) {
        problems.push(format!(
            "{tag}: run-context must name exactly four ordered input blobs"
        ));
        return;
    }
    if let Some(expected) = expected_blobs {
        for ((path, got), want) in INPUT_PATHS.iter().zip(blobs).zip(expected) {
            if got != want {
                problems.push(format!(
                    "{tag}: input blob `{path}` is `{got}`, expected `{want}`"
                ));
            }
        }
    }
}

fn check_context(
    context: &str,
    options: &Options,
    shard: u32,
    attempt: u32,
    tag: &str,
    problems: &mut Vec<String>,
) {
    // Check the original receipt before environment_of removes partition keys.
    // Every scalar assignment is a singleton, including extension keys and
    // identical duplicates. Tool-version prose and verbose colon metadata are
    // not assignments; values may themselves contain '='.
    let mut values = BTreeMap::new();
    for (name, value) in context.lines().filter_map(|line| line.split_once('=')) {
        let key = name.trim();
        if !key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            continue;
        }
        if name != key {
            problems.push(format!("{tag}: run-context key `{name}` is not canonical"));
        }
        if values.insert(key, value.trim()).is_some() {
            problems.push(format!("{tag}: run-context has duplicate key `{key}`"));
        }
    }
    for key in ["shards", "verified_attempts"] {
        if values.contains_key(key) {
            problems.push(format!(
                "{tag}: run-context key `{key}` is reserved for the combined receipt"
            ));
        }
    }
    if let Some(expected) = &options.producer_id
        && values.get("producer_sha256").copied() != Some(expected.as_str())
    {
        problems.push(format!("{tag}: missing or foreign producer_sha256"));
    }
    let command = if options.by_target_kind {
        "cargo nextest run --workspace --profile ci".to_string()
    } else if options.all_features {
        format!(
            "cargo nextest run --workspace --all-features --profile ci --partition hash:{shard}/{}",
            options.shards
        )
    } else {
        format!(
            "cargo nextest run --workspace --profile ci --partition hash:{shard}/{}",
            options.shards
        )
    };
    let mut expected = vec![
        ("repository", options.repository.clone()),
        ("checkout_sha", options.sha.clone()),
        ("run_id", options.run_id.clone()),
        ("run_attempt", attempt.to_string()),
        ("profile", "ci".to_string()),
        ("shard", format!("{shard}/{}", options.shards)),
        ("command", command),
        ("nextest_exit", "0".to_string()),
    ];
    if options.by_target_kind {
        expected.push(("test_targets", target_kind::name(shard).to_string()));
    } else if values.contains_key("test_targets") {
        problems.push(format!(
            "{tag}: run-context names test_targets in a hash partition"
        ));
    }
    for (key, want) in expected {
        match values.get(key).copied() {
            Some(got) if got == want => {}
            Some(got) => problems.push(format!(
                "{tag}: run-context {key} is `{got}`, expected `{want}`"
            )),
            None => problems.push(format!("{tag}: run-context has no {key}")),
        }
    }
}

/// The opted-in producer reports normalized selection, not the complete argv.
/// Its ephemeral tool-config path is evidence, not cross-shard input identity.
/// The literal is supplied by the already authenticated shard-workflow blob.
const NATIVE_LIST_CONFIG: &str = r#"[scripts.wrapper."@tool:ripr-ci:list-deadline"]
command = { command-line = ["target/debug/xtask", "native-libtest", "nextest-list", "--"], relative-to = "workspace-root" }
target-runner = "within-wrapper"

[[profile.ci.scripts]]
platform = { host = 'cfg(target_os = "linux")', target = 'cfg(target_os = "linux")' }
filter = 'all()'
list-wrapper = "@tool:ripr-ci:list-deadline"
"#;

fn native_list_mode(context: &str, options: &Options) -> Result<bool, String> {
    let get = |name| {
        context
            .lines()
            .filter_map(|line| line.split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    };
    match (get("command_semantics"), get("native_list_supervision")) {
        (None, None) if options.require_native_list_supervision => {
            Err("required native listing supervision context is missing".to_string())
        }
        (None, None) => Ok(false),
        (Some("normalized-test-selection"), Some("native-list-v1"))
            if !options.all_features && options.shards == 2 =>
        {
            Ok(true)
        }
        _ => Err("unsupported or incomplete native listing supervision context".to_string()),
    }
}

fn check_retained_producer(
    dir: &Path,
    expected: &str,
    options: &Options,
    problems: &mut Vec<String>,
) {
    use sha2::{Digest, Sha256};
    // The producing job retains the manifest and native inputs. Their hashes bind
    // the compiler output inventory to the digest independently supplied by Actions.
    const MAX_BYTES: usize = 32 * 1024 * 1024;
    let tag = "packed producer";
    let Some(manifest) = read_named(dir, "producer.json", MAX_BYTES, tag, problems) else {
        return;
    };
    if format!("{:x}", Sha256::digest(manifest.as_bytes())) != expected {
        problems.push("packed producer: retained manifest digest differs".into());
        return;
    }
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&manifest) else {
        problems.push("packed producer: invalid manifest".into());
        return;
    };
    for (key, value) in [
        ("repository", &options.repository),
        ("run", &options.run_id),
        ("attempt", &options.attempt),
        ("checkout", &options.sha),
    ] {
        if parsed["subject"][key].as_str() != Some(value.as_str()) {
            problems.push(format!("packed producer: foreign {key}"));
        }
    }
    if parsed["subject"]["plan_digest"].as_str() != options.plan_digest.as_deref() {
        problems.push("packed producer: missing or foreign plan digest".into());
    }
    if parsed["subject"]["build_settings"]["RIPR_LIB_TEST_AREAS"].as_str() != Some("")
        || !parsed["ripr_library_cfgs"].as_array().is_some_and(|cfgs| {
            cfgs.iter()
                .all(|c| c.as_str().is_some_and(|v| !v.starts_with("ripr_lib_test")))
        })
    {
        problems.push("packed producer: missing or narrowed library build".into());
    }
    let cli = &parsed["package_cli"];
    let expected = serde_json::json!([
        "build",
        "--locked",
        "--offline",
        "-p",
        "ripr",
        "--bin",
        "ripr",
        "--message-format=json-render-diagnostics"
    ]);
    if cli["cargo_argv"] != expected
        || cli["cargo_exit"].as_u64() != Some(0)
        || !cli["sha256"].as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        || !cli["units"].as_array().is_some_and(|units| {
            units
                .iter()
                .all(|u| u["profile"]["test"].as_bool() == Some(false) && u["fresh"].is_boolean())
                && units.iter().filter(|u| u["executable"].is_string()).count() == 1
                && units.iter().any(|u| {
                    u["target"]["name"] == "ripr"
                        && u["executable"].is_string()
                        && u["executable"] == parsed["cli"]
                })
        })
    {
        problems.push("packed producer: missing or invalid package-only CLI".into());
    }
    let Some(graph) = read_named(dir, "cargo.json", MAX_BYTES, tag, problems) else {
        return;
    };
    let digest = format!("{:x}", Sha256::digest(graph.as_bytes()));
    if parsed["files"]["target/nextest/ci/prepared/cargo.json"]["sha256"].as_str() != Some(&digest)
    {
        problems.push("packed producer: Cargo graph digest differs".into());
        return;
    }
    let Some(units) = read_named(dir, "compiler-artifacts.json", MAX_BYTES, tag, problems) else {
        return;
    };
    let digest = format!("{:x}", Sha256::digest(units.as_bytes()));
    if parsed["compiler_artifacts_sha256"].as_str() != Some(digest.as_str()) {
        problems.push("packed producer: compiler artifact digest differs".into());
        return;
    }
    let Some(binaries) = read_named(dir, "binaries.json", MAX_BYTES, tag, problems) else {
        return;
    };
    let digest = format!("{:x}", Sha256::digest(binaries.as_bytes()));
    let files = &parsed["files"];
    if files["target/nextest/ci/prepared/binaries.json"]["sha256"].as_str() != Some(&digest) {
        problems.push("packed producer: binary inventory digest differs".into());
        return;
    }
    if let Err(reason) = check_compiled_test_binaries(&units, &binaries, files) {
        problems.push(format!("packed producer: {reason}"));
    }
}

// Cargo can emit many dependency units without executables. Only test-mode
// outputs establish the provenance of binaries selected by Nextest.
fn check_compiled_test_binaries(
    units: &str,
    binaries: &str,
    files: &serde_json::Value,
) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    struct Profile {
        test: bool,
    }
    #[derive(serde::Deserialize)]
    struct Unit {
        package_id: String,
        profile: Profile,
        executable: Option<String>,
        #[serde(rename = "fresh")]
        _fresh: bool,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "kebab-case")]
    struct Binary {
        binary_id: String,
        package_id: String,
        binary_path: String,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "kebab-case")]
    struct Inventory {
        rust_binaries: BTreeMap<String, Binary>,
    }

    struct TestOutputs;
    impl<'de> serde::de::Visitor<'de> for TestOutputs {
        type Value = BTreeSet<(String, String)>;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("an array of Cargo compiler artifacts")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut rows: A,
        ) -> Result<Self::Value, A::Error> {
            let mut outputs = BTreeSet::new();
            while let Some(unit) = rows.next_element::<Unit>()? {
                if unit.profile.test
                    && let Some(path) = unit.executable
                {
                    outputs.insert((unit.package_id, path));
                }
            }
            Ok(outputs)
        }
    }
    // Keep only selected test-mode paths, not all dependency units and profiles.
    let mut parser = serde_json::Deserializer::from_str(units);
    let mut outputs = serde::Deserializer::deserialize_seq(&mut parser, TestOutputs)
        .map_err(|e| format!("invalid compiler units: {e}"))?;
    parser
        .end()
        .map_err(|e| format!("invalid compiler units: {e}"))?;
    let inventory: Inventory =
        serde_json::from_str(binaries).map_err(|e| format!("invalid binary inventory: {e}"))?;
    if inventory.rust_binaries.is_empty() {
        return Err("empty Nextest binary inventory".into());
    }
    for (id, binary) in inventory.rust_binaries {
        if id.is_empty()
            || binary.binary_id != id
            || binary.package_id.is_empty()
            || !binary.binary_path.starts_with('/')
        {
            return Err(format!("invalid Nextest binary identity: {id}"));
        }
        let hash = files[&binary.binary_path]["sha256"]
            .as_str()
            .unwrap_or_default();
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(format!("missing prepared file digest for {id}"));
        }
        if !outputs.remove(&(binary.package_id, binary.binary_path)) {
            return Err(format!("no matching Cargo test executable for {id}"));
        }
    }
    if !outputs.is_empty() {
        return Err("Nextest omitted compiled workspace test binaries".into());
    }
    Ok(())
}

fn native_argv(
    text: &str,
    phase: &str,
    shard: u32,
    packed: bool,
    targets: Option<&[String]>,
) -> Result<(Vec<String>, String), String> {
    if text.len() > NATIVE_ARGV_BYTES || !text.ends_with('\0') {
        return Err("native argv is oversized or lacks its terminal NUL".to_string());
    }
    let actual: Vec<String> = text.split_terminator('\0').map(str::to_string).collect();
    // This receipt describes a Linux invocation, even when verified on another host.
    let config = actual
        .get(3)
        .and_then(|value| value.strip_prefix("ripr-ci:"))
        .filter(|value| value.starts_with('/'))
        .ok_or("native argv has no absolute scoped tool configuration")?;
    let mut expected = vec![
        (if packed { "cargo-nextest" } else { "cargo" }).to_string(),
        "nextest".to_string(),
        "--tool-config-file".to_string(),
        format!("ripr-ci:{config}"),
        if phase == "run" { "run" } else { "list" }.to_string(),
    ];
    if packed {
        expected.extend(
            [
                "--cargo-metadata",
                "target/nextest/ci/prepared/cargo.json",
                "--binaries-metadata",
                "target/nextest/ci/prepared/binaries.json",
            ]
            .map(str::to_string),
        );
    } else {
        expected.push("--workspace".to_string());
        expected.extend_from_slice(targets.unwrap_or_default());
    }
    expected.extend(["--profile", "ci"].map(str::to_string));
    if phase != "full" && targets.is_none() {
        expected.extend(["--partition".to_string(), format!("hash:{shard}/2")]);
    }
    if packed {
        expected.extend([
            "--config".to_string(),
            format!("target/nextest/ci/packed-partition-{shard}.toml"),
        ]);
    }
    if phase != "run" {
        expected.extend(["--color", "never"].map(str::to_string));
        expected.extend(
            if phase == "binaries" {
                &["--list-type", "binaries-only", "--message-format", "json"][..]
            } else {
                &["--message-format", "oneline"][..]
            }
            .iter()
            .map(|argument| argument.to_string()),
        );
    }
    if actual != expected {
        return Err(format!(
            "native {phase} argv changes the required selection or supervision"
        ));
    }
    let config = config.to_string();
    Ok((actual, config))
}

fn check_native_list_evidence(
    dir: &Path,
    shard: u32,
    tag: &str,
    packed: bool,
    // By target kind: the arguments recomputed from the retained metadata, or
    // `Some(None)` when that metadata was refused and nothing can match.
    by_kind: Option<Option<&[String]>>,
    problems: &mut Vec<String>,
) {
    if let Some(config) = read_named(
        dir,
        "nextest-list-tool-config.toml",
        NATIVE_LIST_CONFIG.len(),
        tag,
        problems,
    ) && config != NATIVE_LIST_CONFIG
    {
        problems.push(format!(
            "{tag}: native listing configuration is not canonical"
        ));
    }
    let mut config_path = None;
    let targets = by_kind.map(Option::unwrap_or_default);
    let phases = if by_kind.is_some() {
        ["binaries", "tests", "run"]
    } else {
        ["partition", "full", "run"]
    };
    for phase in phases {
        if phase == "full" && shard != 1 {
            continue;
        }
        let name = format!("native-argv-{phase}.bin");
        let Some(text) = read_named(dir, &name, NATIVE_ARGV_BYTES, tag, problems) else {
            continue;
        };
        match native_argv(&text, phase, shard, packed, targets) {
            Ok((_, path)) => {
                if config_path
                    .as_ref()
                    .is_some_and(|previous| previous != &path)
                {
                    problems.push(format!(
                        "{tag}: native calls use different tool configurations"
                    ));
                }
                config_path = Some(path);
            }
            Err(error) => problems.push(format!("{tag}: {error}")),
        }
    }
}

struct Suite {
    tag: BTreeMap<String, String>,
    cases: u64,
}

struct Parsed {
    root: BTreeMap<String, String>,
    suites: Vec<Suite>,
    body: String,
    identities: Vec<String>,
    forbidden: BTreeSet<String>,
}

/// Elements whose presence means a test did not simply pass.
const OUTCOME_ELEMENTS: [&str; 7] = [
    "failure",
    "error",
    "flakyFailure",
    "flakyError",
    "rerunFailure",
    "rerunError",
    "skipped",
];

/// Validate XML before extracting parser-bounded direct-child suites. Keeping
/// each suite's original bytes preserves its properties, stdout and CDATA;
/// tokens inside comments or attributes cannot become extraction boundaries.
fn parse_junit(junit: &str) -> Result<Parsed, String> {
    let document = roxmltree::Document::parse(junit).map_err(|err| err.to_string())?;
    let root = document.root_element();
    if root.tag_name().name() != "testsuites" {
        return Err("expected one `<testsuites>` root".to_string());
    }
    let attributes = |node: roxmltree::Node<'_, '_>| {
        node.attributes()
            .map(|attribute| (attribute.name().to_string(), attribute.value().to_string()))
            .collect()
    };
    let mut parsed = Parsed {
        root: attributes(root),
        suites: Vec::new(),
        body: String::new(),
        identities: Vec::new(),
        forbidden: BTreeSet::new(),
    };
    for node in root.descendants().filter(roxmltree::Node::is_element) {
        // The native nextest vocabulary has no namespaces. A detached suite
        // must not depend on namespace or xml:* declarations at the old root.
        if node.tag_name().namespace().is_some()
            || node
                .attributes()
                .any(|attribute| attribute.namespace().is_some())
        {
            return Err("namespaced JUnit is unsupported".to_string());
        }
        if node == root {
            continue;
        }
        let name = node.tag_name().name();
        let parent = node.parent_element().map(|parent| parent.tag_name().name());
        match (name, parent) {
            ("testsuites", _) => return Err("nested `<testsuites>` root".to_string()),
            ("testsuite", Some("testsuites")) => {
                parsed.suites.push(Suite {
                    tag: attributes(node),
                    cases: node
                        .children()
                        .filter(|child| child.has_tag_name("testcase"))
                        .count() as u64,
                });
                parsed.body.push_str(&junit[node.range()]);
                parsed.body.push('\n');
            }
            ("testsuite", _) => return Err("`<testsuite>` outside `<testsuites>`".to_string()),
            ("testcase", Some("testsuite")) => parsed.identities.push(format!(
                "{} {}",
                node.attribute("classname").unwrap_or_default(),
                node.attribute("name").unwrap_or_default()
            )),
            ("testcase", _) => return Err("`<testcase>` outside a `<testsuite>`".to_string()),
            (other, _) if OUTCOME_ELEMENTS.contains(&other) => {
                parsed.forbidden.insert(other.to_string());
            }
            _ => {}
        }
    }
    Ok(parsed)
}

/// A count attribute that is present must be a number; absent is `None`.
fn count_attribute(tag: &BTreeMap<String, String>, name: &str) -> Result<Option<u64>, String> {
    match tag.get(name) {
        None => Ok(None),
        Some(value) => value
            .parse::<u64>()
            .map(Some)
            .map_err(|err| format!("{name}=\"{value}\" is not a number: {err}")),
    }
}

/// Returns the number of testcases and the report's `<testsuite>` elements, or
/// every reason the report is not an acceptable record of the partition.
fn check_junit(
    junit: &str,
    listed: &BTreeSet<String>,
    tag: &str,
) -> Result<(u64, String), Vec<String>> {
    let parsed = match parse_junit(junit) {
        Ok(parsed) => parsed,
        Err(why) => {
            return Err(vec![format!(
                "{tag}: junit.xml is not a complete report: {why}"
            )]);
        }
    };
    let mut problems = Vec::new();
    let cases = parsed.identities.len() as u64;
    match count_attribute(&parsed.root, "tests") {
        Ok(Some(declared)) if declared == cases && cases > 0 => {}
        Ok(declared) => problems.push(format!(
            "{tag}: junit.xml declares {} tests but holds {cases} testcases",
            declared.map_or_else(|| "no".to_string(), |count| count.to_string())
        )),
        Err(why) => problems.push(format!("{tag}: junit.xml root {why}")),
    }
    for name in ["failures", "errors", "skipped"] {
        match count_attribute(&parsed.root, name) {
            Ok(Some(0) | None) => {}
            Ok(Some(count)) => problems.push(format!("{tag}: junit.xml reports {count} {name}")),
            Err(why) => problems.push(format!("{tag}: junit.xml root {why}")),
        }
    }
    for suite in &parsed.suites {
        match count_attribute(&suite.tag, "tests") {
            Ok(Some(declared)) if declared == suite.cases => {}
            Ok(declared) => problems.push(format!(
                "{tag}: a testsuite declares {} tests but holds {} testcases",
                declared.map_or_else(|| "no".to_string(), |count| count.to_string()),
                suite.cases
            )),
            Err(why) => problems.push(format!("{tag}: a testsuite {why}")),
        }
        for name in ["failures", "errors", "skipped"] {
            match count_attribute(&suite.tag, name) {
                Ok(Some(0) | None) => {}
                Ok(Some(count)) => {
                    problems.push(format!("{tag}: a testsuite reports {count} {name}"));
                }
                Err(why) => problems.push(format!("{tag}: a testsuite {why}")),
            }
        }
    }
    for element in &parsed.forbidden {
        problems.push(format!("{tag}: junit.xml contains a <{element}> element"));
    }
    let mut identities = BTreeSet::new();
    for identity in &parsed.identities {
        if !identities.insert(identity.clone()) {
            problems.push(format!("{tag}: junit.xml repeats testcase `{identity}`"));
        }
    }
    if &identities != listed {
        let absent = listed.difference(&identities).count();
        let unlisted = identities.difference(listed).count();
        let example = listed
            .difference(&identities)
            .chain(identities.difference(listed))
            .next()
            .map_or(String::new(), |name| format!(", e.g. `{name}`"));
        problems.push(format!(
            "{tag}: junit.xml testcases are not the partition list ({absent} listed but not reported, {unlisted} reported but not listed{example})"
        ));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok((cases, parsed.body))
}

/// The unpartitioned step's `run-context.txt` shape, from shard 1's tool
/// versions and blob identities, with the partition-specific lines replaced.
/// `verified_attempts` discloses when any accepted shard's evidence comes from
/// an attempt other than the verifying attempt (a partial re-run, #10605):
/// `run_attempt` stays the verifying attempt, and the line names the attempts
/// the shard evidence came from — including a single distinct earlier attempt,
/// so reused results are never presented as fresh.
fn combined_context(first: &str, options: &Options, used_attempts: &BTreeSet<u32>) -> String {
    let features = if options.all_features {
        " --all-features"
    } else {
        ""
    };
    let mut out = format!(
        "repository={}\ncheckout_sha={}\nrun_id={}\nrun_attempt={}\nprofile=ci\n\
         shards={}/{} verified\ncommand=cargo nextest run --workspace{features} --profile ci \
         (as {} {})\n",
        options.repository,
        options.sha,
        options.run_id,
        options.attempt,
        options.shards,
        options.shards,
        options.shards,
        if options.by_target_kind {
            "target kinds"
        } else {
            "partitions"
        }
    );
    if used_attempts.len() > 1
        || used_attempts
            .iter()
            .any(|attempt| attempt.to_string() != options.attempt)
    {
        let attempts: Vec<String> = used_attempts.iter().map(u32::to_string).collect();
        out.push_str(&format!("verified_attempts={}\n", attempts.join(",")));
    }
    out.push_str(&environment_of(first));
    out.push_str("nextest_exit=0\n");
    if options.all_features {
        out.push_str("doctest_command=cargo test --workspace --doc\ndoctest_exit=0\n");
    }
    out
}

// The OS temp prefix may itself be an alias (for example /var on macOS).
// Resolve only the test harness's own parent, never a supplied artifact path.
#[cfg(test)]
fn fixture_input(root: &Path) -> PathBuf {
    root.canonicalize().as_deref().unwrap_or(root).join("in")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "abc123";
    const BLOB: &str = "0123456789abcdef0123456789abcdef01234567";

    fn options(dir: &Path, shards: u32) -> Options {
        options_attempt(dir, shards, "1")
    }

    fn options_attempt(dir: &Path, shards: u32, attempt: &str) -> Options {
        Options {
            dir: fixture_input(dir),
            artifact: "art".to_string(),
            attempt: attempt.to_string(),
            repository: "o/r".to_string(),
            sha: SHA.to_string(),
            run_id: "7".to_string(),
            shards,
            out: dir.join("out"),
            all_features: false,
            require_native_list_supervision: false,
            by_target_kind: false,
            check_covered_by: false,
            producer_id: None,
            plan_digest: None,
        }
    }

    fn options_all_features(dir: &Path, shards: u32) -> Options {
        let mut options = options_attempt(dir, shards, "1");
        options.all_features = true;
        options
    }

    fn case(identity: &str) -> String {
        let (class, name) = identity.split_once(' ').unwrap_or((identity, ""));
        format!("<testcase name=\"{name}\" classname=\"{class}\" time=\"0.1\"/>\n")
    }

    fn junit(identities: &[&str]) -> String {
        let cases: String = identities.iter().map(|id| case(id)).collect();
        format!(
            "<?xml version=\"1.0\"?>\n<testsuites name=\"nextest-run\" tests=\"{}\" failures=\"0\" errors=\"0\">\n<testsuite name=\"b\" tests=\"{}\">\n{cases}</testsuite>\n</testsuites>\n",
            identities.len(),
            identities.len()
        )
    }

    fn context(shard: u32, shards: u32) -> String {
        context_attempt(shard, shards, 1)
    }

    fn context_attempt(shard: u32, shards: u32, attempt: u32) -> String {
        format!(
            "repository=o/r\ncheckout_sha={SHA}\nrun_id=7\nrun_attempt={attempt}\nprofile=ci\nshard={shard}/{shards}\ncommand=cargo nextest run --workspace --profile ci --partition hash:{shard}/{shards}\ncargo-nextest 0.9\nrustc 1.95.0\ncargo 1.95.0\n{INPUT_HEADER}\n{BLOB}\n{BLOB}\n{BLOB}\n{BLOB}\nnextest_exit=0\n"
        )
    }

    fn context_all_features(shard: u32, shards: u32) -> String {
        context(shard, shards).replace(
            "cargo nextest run --workspace --profile ci",
            "cargo nextest run --workspace --all-features --profile ci",
        )
    }

    /// Lays out one shard attempt; `nested` mimics an archive rooted above
    /// `nextest/ci`, the other layout `upload-artifact` can produce.
    fn lay_out_shard(
        root: &Path,
        nested: bool,
        shard: u32,
        shards: u32,
        attempt: u32,
        ids: &[&str],
    ) -> Result<(), String> {
        let mut dir = root
            .join("in")
            .join(format!("art-nextest-shard-{shard}-{attempt}"));
        if nested {
            dir = dir.join("nextest/ci");
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let put =
            |name: &str, text: String| fs::write(dir.join(name), text).map_err(|e| e.to_string());
        put(&format!("shard-{shard}.status"), "0\n".to_string())?;
        put("run-context.txt", context_attempt(shard, shards, attempt))?;
        put("junit.xml", junit(ids))?;
        put(&format!("list-{shard}.txt"), ids.join("\n") + "\n")?;
        if shard == 1 {
            put("list-all.txt", "b one\nb three\nb two\n".to_string())?;
        }
        Ok(())
    }

    /// Lays out two good shards; `nested` mimics an archive rooted above
    /// `nextest/ci`, the other layout `upload-artifact` can produce.
    fn lay_out(root: &Path, nested: bool) -> Result<(), String> {
        let shards: [(u32, &[&str]); 2] = [(1, &["b one", "b two"]), (2, &["b three"])];
        for (shard, ids) in shards {
            lay_out_shard(root, nested, shard, 2, 1, ids)?;
        }
        Ok(())
    }

    fn shard_dir(root: &Path, shard: u32) -> PathBuf {
        root.join("in").join(format!("art-nextest-shard-{shard}-1"))
    }

    fn problems_for(
        label: &str,
        nested: bool,
        tweak: impl Fn(&Path),
    ) -> Result<Vec<String>, String> {
        let root = crate::tests::temp_dir(&format!("verify-shards-{label}"));
        lay_out(&root, nested)?;
        tweak(&root);
        let outcome = verify(&options(&root, 2), Ok(vec![BLOB.to_string(); 4]));
        let _ = fs::remove_dir_all(&root);
        Ok(outcome.problems)
    }

    #[test]
    fn good_shards_pass_in_either_archive_layout() -> Result<(), String> {
        for nested in [false, true] {
            let problems = problems_for("good", nested, |_| {})?;
            assert!(problems.is_empty(), "nested={nested}: {problems:?}");
        }
        Ok(())
    }

    /// A partial "re-run failed jobs" uploads fresh artifacts only for the
    /// re-run shards (#10605): shard 1 keeps its attempt-1 evidence while
    /// shard 2 is read from attempt 2, and the combined receipt discloses
    /// both attempts.
    #[test]
    fn partial_rerun_reads_each_shards_latest_attempt() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-shards-partial-rerun");
        // Attempt 1: shard 1 green, shard 2 red (its status is overwritten by
        // the attempt-2 artifact below, which selection must prefer).
        lay_out_shard(&root, false, 1, 2, 1, &["b one", "b two"])?;
        lay_out_shard(&root, false, 2, 2, 1, &["b three"])?;
        let _ = fs::write(shard_dir(&root, 2).join("shard-2.status"), "1\n");
        lay_out_shard(&root, false, 2, 2, 2, &["b three"])?;
        let outcome = verify(
            &options_attempt(&root, 2, "2"),
            Ok(vec![BLOB.to_string(); 4]),
        );
        assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
        assert!(
            outcome
                .summary
                .contains("shard 1: listed 2, junit tests 2 (attempt 1)"),
            "{}",
            outcome.summary
        );
        assert!(
            outcome
                .summary
                .contains("shard 2: listed 1, junit tests 1 (attempt 2)"),
            "{}",
            outcome.summary
        );
        assert!(
            outcome.context.contains("verified_attempts=1,2"),
            "{}",
            outcome.context
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    /// An artifact from an attempt after the verifying attempt is not
    /// evidence: it cannot exist for this run, so the shard reads as missing
    /// rather than passing on a future artifact.
    #[test]
    fn a_future_attempt_is_not_evidence() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-shards-future-attempt");
        lay_out_shard(&root, false, 1, 2, 1, &["b one", "b two"])?;
        lay_out_shard(&root, false, 2, 2, 3, &["b three"])?;
        let outcome = verify(
            &options_attempt(&root, 2, "2"),
            Ok(vec![BLOB.to_string(); 4]),
        );
        assert!(
            outcome
                .problems
                .iter()
                .any(|problem| problem.contains("artifact is missing")),
            "{:?}",
            outcome.problems
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    /// When only the verification job re-runs, every shard is reused from an
    /// earlier attempt. A single distinct earlier attempt must still be
    /// disclosed: without the line, the combined receipt would present
    /// attempt-1 test results as attempt-2 results (#10669 review).
    #[test]
    fn reused_shards_disclose_the_single_earlier_attempt() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-shards-reused-single-attempt");
        lay_out_shard(&root, false, 1, 2, 1, &["b one", "b two"])?;
        lay_out_shard(&root, false, 2, 2, 1, &["b three"])?;
        let outcome = verify(
            &options_attempt(&root, 2, "2"),
            Ok(vec![BLOB.to_string(); 4]),
        );
        assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
        assert!(
            outcome.context.contains("run_attempt=2"),
            "{}",
            outcome.context
        );
        assert!(
            outcome.context.contains("verified_attempts=1"),
            "{}",
            outcome.context
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn combined_artifacts_keep_the_unpartitioned_shape() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-shards-combined");
        lay_out(&root, false)?;
        let outcome = verify(&options(&root, 2), Ok(vec![BLOB.to_string(); 4]));
        let _ = fs::remove_dir_all(&root);
        assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
        assert!(
            outcome
                .junit
                .contains("tests=\"3\" failures=\"0\" errors=\"0\"")
        );
        assert!(outcome.junit.contains("name=\"three\""));
        assert!(outcome.context.contains(&format!("checkout_sha={SHA}")));
        assert!(outcome.context.contains("nextest_exit=0"));
        assert!(outcome.context.contains("cargo-nextest 0.9"));
        assert!(!outcome.context.contains("shard=1/2"));
        Ok(())
    }

    fn rewrite(root: &Path, shard: u32, name: &str, text: &str) {
        let _ = fs::write(shard_dir(root, shard).join(name), text);
    }

    /// Test Analytics (#12916) runs the same partitions with `--all-features`;
    /// its receipts must verify under `--all-features` and fail without it.
    #[test]
    fn all_features_shards_pass_and_combine() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-shards-all-features");
        lay_out(&root, false)?;
        for shard in 1..=2 {
            rewrite(
                &root,
                shard,
                "run-context.txt",
                &context_all_features(shard, 2),
            );
        }
        let analytics_options = options_all_features(&root, 2);
        let replay = || verify(&analytics_options, Ok(vec![BLOB.to_string(); 4]));
        assert!(
            replay()
                .problems
                .iter()
                .any(|why| why.contains("doctest.status is missing"))
        );
        for status in ["", "101"] {
            rewrite(&root, 1, "doctest.status", status);
            assert!(
                replay()
                    .problems
                    .iter()
                    .any(|why| why.contains("doctest status is"))
            );
        }
        rewrite(&root, 1, "doctest.status", "0\n");
        let outcome = replay();
        assert!(outcome.context.contains("doctest_exit=0\n"));
        let without_flag = verify(&options(&root, 2), Ok(vec![BLOB.to_string(); 4]));
        let _ = fs::remove_dir_all(&root);
        assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
        assert!(
            outcome
                .context
                .contains("command=cargo nextest run --workspace --all-features --profile ci"),
            "{}",
            outcome.context
        );
        assert!(
            without_flag
                .problems
                .iter()
                .any(|problem| problem.contains("command")),
            "{:?}",
            without_flag.problems
        );
        Ok(())
    }

    #[test]
    fn all_features_flag_rejects_default_feature_receipts() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-shards-all-features-mismatch");
        lay_out(&root, false)?;
        let outcome = verify(
            &options_all_features(&root, 2),
            Ok(vec![BLOB.to_string(); 4]),
        );
        let _ = fs::remove_dir_all(&root);
        assert!(
            outcome
                .problems
                .iter()
                .any(|problem| problem.contains("command")),
            "{:?}",
            outcome.problems
        );
        Ok(())
    }

    #[test]
    fn missing_or_unproven_shard_evidence_fails() -> Result<(), String> {
        type Tweak = Box<dyn Fn(&Path)>;
        let cases: Vec<(&str, Tweak, &str)> = vec![
            (
                "no-shard",
                Box::new(|r| {
                    let _ = fs::remove_dir_all(shard_dir(r, 2));
                }),
                "missing",
            ),
            (
                "no-status",
                Box::new(|r| {
                    let _ = fs::remove_file(shard_dir(r, 2).join("shard-2.status"));
                }),
                "shard-2.status is missing",
            ),
            (
                "no-xml",
                Box::new(|r| {
                    let _ = fs::remove_file(shard_dir(r, 2).join("junit.xml"));
                }),
                "junit.xml is missing",
            ),
            (
                "no-context",
                Box::new(|r| {
                    let _ = fs::remove_file(shard_dir(r, 2).join("run-context.txt"));
                }),
                "run-context.txt is missing",
            ),
            (
                "red-status",
                Box::new(|r| rewrite(r, 1, "shard-1.status", "1\n")),
                "nextest status",
            ),
            (
                "stale-sha",
                Box::new(|r| rewrite(r, 2, "run-context.txt", &context(2, 2).replace(SHA, "old"))),
                "checkout_sha",
            ),
            (
                "wrong-run",
                Box::new(|r| {
                    rewrite(
                        r,
                        2,
                        "run-context.txt",
                        &context(2, 2).replace("run_id=7", "run_id=6"),
                    )
                }),
                "run_id",
            ),
            (
                "wrong-attempt",
                Box::new(|r| {
                    rewrite(
                        r,
                        2,
                        "run-context.txt",
                        &context(2, 2).replace("run_attempt=1", "run_attempt=2"),
                    )
                }),
                "run_attempt",
            ),
            (
                "wrong-profile",
                Box::new(|r| {
                    rewrite(
                        r,
                        2,
                        "run-context.txt",
                        &context(2, 2).replace("profile=ci", "profile=default"),
                    )
                }),
                "profile",
            ),
            (
                "wrong-shard",
                Box::new(|r| rewrite(r, 2, "run-context.txt", &context(1, 2))),
                "shard",
            ),
            (
                "exit-nonzero",
                Box::new(|r| {
                    rewrite(
                        r,
                        2,
                        "run-context.txt",
                        &context(2, 2).replace("nextest_exit=0", "nextest_exit=100"),
                    )
                }),
                "nextest_exit",
            ),
            (
                "unrelated-case",
                Box::new(|r| rewrite(r, 1, "junit.xml", &junit(&["x unrelated"]))),
                "not the partition list",
            ),
            (
                "truncated-xml",
                Box::new(|r| rewrite(r, 2, "junit.xml", "<testsuites tests=\"1\"")),
                "not a complete report",
            ),
            (
                "failures-attr",
                Box::new(|r| {
                    rewrite(
                        r,
                        2,
                        "junit.xml",
                        &junit(&["b three"]).replace("failures=\"0\"", "failures=\"1\""),
                    )
                }),
                "reports 1 failures",
            ),
            (
                "failure-element",
                Box::new(|r| {
                    rewrite(
                        r,
                        2,
                        "junit.xml",
                        &junit(&["b three"]).replace("time=\"0.1\"/>", "><failure/></testcase>"),
                    )
                }),
                "<failure",
            ),
            (
                "count-lies",
                Box::new(|r| {
                    rewrite(
                        r,
                        1,
                        "junit.xml",
                        &junit(&["b one", "b two"]).replace(
                            "testsuites name=\"nextest-run\" tests=\"2\"",
                            "testsuites name=\"nextest-run\" tests=\"5\"",
                        ),
                    )
                }),
                "holds",
            ),
            (
                "duplicate-case",
                Box::new(|r| rewrite(r, 1, "junit.xml", &junit(&["b one", "b one"]))),
                "repeats",
            ),
            (
                "overlap",
                Box::new(|r| rewrite(r, 2, "list-2.txt", "b one\nb three\n")),
                "duplicated",
            ),
            (
                "dropped-test",
                Box::new(|r| rewrite(r, 1, "list-all.txt", "b one\nb three\nb two\nb four\n")),
                "missing from shards",
            ),
            (
                "empty-all",
                Box::new(|r| rewrite(r, 1, "list-all.txt", "")),
                "empty",
            ),
        ];
        for (label, tweak, expect) in cases {
            let problems = problems_for(label, false, tweak)?;
            assert!(
                problems.iter().any(|p| p.contains(expect)),
                "{label}: expected `{expect}` in {problems:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn duplicate_full_workspace_identity_is_rejected() -> Result<(), String> {
        let problems = problems_for("duplicate-full", false, |r| {
            rewrite(r, 1, "list-all.txt", "b one\nb three\nb two\nb three\n");
        })?;
        assert!(
            problems
                .iter()
                .any(|p| p == "full workspace list repeats test identity `b three`"),
            "{problems:?}"
        );
        Ok(())
    }

    #[test]
    fn a_rejected_run_clears_the_previous_accepted_receipts() -> Result<(), String> {
        let _cwd_guard = crate::acquire_test_cwd_read_guard();
        let root = crate::tests::temp_dir("verify-shards-supersede")
            .canonicalize()
            .map_err(|err| err.to_string())?;
        lay_out(&root, false)?;
        let sha = crate::run::run_output_owned_in(
            "git",
            &["rev-parse".to_string(), "HEAD".to_string()],
            Path::new("."),
        )?
        .trim()
        .to_string();
        let blobs = expected_input_blobs(Path::new("."), &sha)?.join("\n") + "\n";
        for shard in 1..=2 {
            rewrite(
                &root,
                shard,
                "run-context.txt",
                &context(shard, 2)
                    .replace(SHA, &sha)
                    .replace(&format!("{BLOB}\n").repeat(4), &blobs),
            );
        }
        let args: Vec<String> = [
            "--dir",
            "in",
            "--artifact",
            "art",
            "--attempt",
            "1",
            "--repository",
            "o/r",
            "--sha",
            &sha,
            "--run-id",
            "7",
            "--shards",
            "2",
            "--out",
            "out",
        ]
        .iter()
        .map(|arg| {
            if matches!(*arg, "in" | "out") {
                root.join(arg).display().to_string()
            } else {
                (*arg).to_string()
            }
        })
        .collect();
        run(&args)?;
        assert!(root.join("out/junit.xml").exists());
        assert!(root.join("out/run-context.txt").exists());
        rewrite(&root, 1, "shard-1.status", "100\n");
        assert!(run(&args).is_err());
        assert!(!root.join("out/junit.xml").exists());
        assert!(!root.join("out/run-context.txt").exists());
        rewrite(&root, 1, "shard-1.status", "0\n");
        run(&args)?;
        let mut unknown_commit = args.clone();
        for value in &mut unknown_commit {
            if value == &sha {
                *value = "f".repeat(40);
            }
        }
        assert!(run(&unknown_commit).is_err());
        let left = ["junit.xml", "run-context.txt"]
            .iter()
            .filter(|name| root.join("out").join(name).exists())
            .count();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(left, 0, "a rejected run left accepted receipts behind");
        Ok(())
    }

    #[test]
    fn coloured_list_lines_match_their_plain_testcases() {
        let coloured = "\u{1b}[35;1mb\u{1b}[0m \u{1b}[34mone\u{1b}[0m\nb two\n";
        let lines: Vec<String> = lines_of(coloured).collect();
        assert_eq!(lines, ["b one", "b two"]);
    }

    #[test]
    fn xml_escapes_in_identities_are_resolved() -> Result<(), String> {
        let xml = junit(&["b a &lt;b&gt; &amp; c &#x31;"]);
        let parsed = parse_junit(&xml)?;
        assert_eq!(parsed.identities, ["b a <b> & c 1"]);
        Ok(())
    }

    #[test]
    fn options_require_every_flag() {
        assert!(parse_options(&[]).is_err());
        assert!(parse_options(&["--bogus".to_string(), "x".to_string()]).is_err());
    }

    fn supervised_options(root: &Path) -> Options {
        let mut options = options(root, 2);
        options.require_native_list_supervision = true;
        options
    }

    fn supervised_fixture(root: &Path) -> Result<(), String> {
        lay_out(root, false)?;
        for shard in 1..=2 {
            let dir = shard_dir(root, shard);
            let context = context(shard, 2).replacen(
                "profile=ci\n",
                "profile=ci\ncommand_semantics=normalized-test-selection\n\
                 native_list_supervision=native-list-v1\n",
                1,
            );
            write(&dir.join("run-context.txt"), &context)?;
            write(
                &dir.join("nextest-list-tool-config.toml"),
                NATIVE_LIST_CONFIG,
            )?;
            for phase in ["partition", "full", "run"] {
                if phase == "full" && shard != 1 {
                    continue;
                }
                let mut args = vec![
                    "cargo".to_string(),
                    "nextest".to_string(),
                    "--tool-config-file".to_string(),
                    format!("ripr-ci:/runner-temp/shard-{shard}.toml"),
                    if phase == "run" { "run" } else { "list" }.to_string(),
                    "--workspace".to_string(),
                    "--profile".to_string(),
                    "ci".to_string(),
                ];
                if phase != "full" {
                    args.extend(["--partition".to_string(), format!("hash:{shard}/2")]);
                }
                if phase != "run" {
                    args.extend(
                        ["--color", "never", "--message-format", "oneline"].map(str::to_string),
                    );
                }
                write(
                    &dir.join(format!("native-argv-{phase}.bin")),
                    &format!("{}\0", args.join("\0")),
                )?;
            }
        }
        Ok(())
    }

    #[test]
    fn supervised_selection_retains_exact_argv_and_four_inputs() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-supervised-shards");
        supervised_fixture(&root)?;
        let outcome = verify(&supervised_options(&root), Ok(vec![BLOB.to_string(); 4]));
        assert!(outcome.problems.is_empty(), "{:?}", outcome.problems);
        assert!(
            outcome
                .context
                .contains("command_semantics=normalized-test-selection")
        );
        assert!(
            outcome
                .context
                .contains("native_list_supervision=native-list-v1")
        );
        assert!(!outcome.context.contains("/runner-temp/"));
        assert_eq!(INPUT_PATHS.len(), 4);
        fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn supervised_receipts_enforce_their_byte_budgets_before_parsing() -> Result<(), String> {
        let root = crate::tests::temp_dir("supervised-receipt-limits");
        println!("Using temporary directory: {root:?}");
        supervised_fixture(&root)?;
        let dir = shard_dir(&root, 1);
        let partition = dir.join("native-argv-partition.bin");
        let longest = fs::read(&partition).map_err(|err| err.to_string())?.len();
        // Use the same config path in all three calls. The partition list has
        // the longest argv and fits exactly at the existing semantic limit.
        let path_prefix = format!("/runner-temp/{}", "p".repeat(32 * 1024 - longest));
        for phase in ["partition", "full", "run"] {
            let path = dir.join(format!("native-argv-{phase}.bin"));
            let original = fs::read_to_string(&path).map_err(|err| err.to_string())?;
            write(&path, &original.replace("/runner-temp/", &path_prefix))?;
        }
        let check = || verify(&supervised_options(&root), Ok(vec![BLOB.to_string(); 4]));
        let accepted = check();
        assert!(accepted.problems.is_empty(), "{:?}", accepted.problems);
        for (name, limit) in [
            ("native-argv-partition.bin", 32 * 1024),
            ("native-argv-full.bin", 32 * 1024),
            ("native-argv-run.bin", 32 * 1024),
            ("nextest-list-tool-config.toml", NATIVE_LIST_CONFIG.len()),
        ] {
            let path = dir.join(name);
            let original = fs::read(&path).map_err(|err| err.to_string())?;
            let mut oversized = original.clone();
            oversized.resize(limit + 1, b' ');
            fs::write(&path, oversized).map_err(|err| err.to_string())?;
            let expected = format!("shard 1: cannot read {name}: receipt exceeds {limit} bytes");
            assert_eq!(check().problems, [expected]);
            fs::write(path, original).map_err(|err| err.to_string())?;
        }
        fs::remove_dir_all(root).map_err(|err| err.to_string())
    }

    #[test]
    fn supervised_selection_refuses_missing_or_changed_invocations() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-supervised-argv-controls");
        for phase in ["partition", "full", "run"] {
            for mutation in [
                "missing",
                "flag",
                "selection",
                "terminator",
                "path",
                "relative",
            ] {
                supervised_fixture(&root)?;
                let path = shard_dir(&root, 1).join(format!("native-argv-{phase}.bin"));
                if mutation == "missing" {
                    fs::remove_file(&path).map_err(|error| error.to_string())?;
                } else {
                    let original = fs::read_to_string(&path).map_err(|error| error.to_string())?;
                    let changed = match mutation {
                        "flag" => original.replace("--tool-config-file\0", ""),
                        "selection" => original.replace("--workspace\0", "--package\0ripr\0"),
                        "terminator" => original.trim_end_matches('\0').to_string(),
                        "relative" => {
                            original.replace("ripr-ci:/runner-temp/", "ripr-ci:relative/")
                        }
                        _ => original.replace("shard-1.toml", "different.toml"),
                    };
                    assert_ne!(changed, original);
                    write(&path, &changed)?;
                }
                let outcome = verify(&supervised_options(&root), Ok(vec![BLOB.to_string(); 4]));
                assert!(!outcome.problems.is_empty(), "{phase}/{mutation}");
            }
        }
        fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn required_supervision_refuses_removed_markers_on_both_shards() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-supervised-downgrade");
        for mutation in [
            "intact",
            "missing-argv",
            "changed-argv",
            "missing-config",
            "changed-config",
        ] {
            supervised_fixture(&root)?;
            for shard in 1..=2 {
                let dir = shard_dir(&root, shard);
                let context_path = dir.join("run-context.txt");
                let original =
                    fs::read_to_string(&context_path).map_err(|error| error.to_string())?;
                let changed = original
                    .replace("command_semantics=normalized-test-selection\n", "")
                    .replace("native_list_supervision=native-list-v1\n", "");
                assert_ne!(changed, original);
                write(&context_path, &changed)?;
                match mutation {
                    "missing-argv" => fs::remove_file(dir.join("native-argv-run.bin"))
                        .map_err(|error| error.to_string())?,
                    "changed-argv" => write(&dir.join("native-argv-run.bin"), "unrelated\0")?,
                    "missing-config" => fs::remove_file(dir.join("nextest-list-tool-config.toml"))
                        .map_err(|error| error.to_string())?,
                    "changed-config" => {
                        write(&dir.join("nextest-list-tool-config.toml"), "unrelated")?;
                    }
                    _ => {}
                }
            }
            // Both receipts still agree on every original identity and all four input blobs.
            let outcome = verify(&supervised_options(&root), Ok(vec![BLOB.to_string(); 4]));
            assert_eq!(
                outcome.problems.len(),
                2,
                "{mutation}: {:?}",
                outcome.problems
            );
            assert!(outcome.problems.iter().all(|problem| {
                problem.contains("required native listing supervision context is missing")
            }));
        }
        let args = [
            "--dir",
            "in",
            "--artifact",
            "art",
            "--attempt",
            "1",
            "--repository",
            "o/r",
            "--sha",
            SHA,
            "--run-id",
            "7",
            "--shards",
            "2",
            "--out",
            "out",
            "--require-native-list-supervision",
        ]
        .map(str::to_string)
        .to_vec();
        assert!(parse_options(&args)?.require_native_list_supervision);
        let mut legacy = args.clone();
        let _ = legacy.pop();
        assert!(!parse_options(&legacy)?.require_native_list_supervision);
        for unsupported in [
            args.iter()
                .cloned()
                .chain(["--all-features".to_string()])
                .collect::<Vec<_>>(),
            args.iter()
                .map(|value| {
                    if value == "2" {
                        "1".to_string()
                    } else {
                        value.clone()
                    }
                })
                .collect::<Vec<_>>(),
        ] {
            let error = parse_options(&unsupported)
                .err()
                .ok_or("required supervision accepted an unsupported caller")?;
            assert!(error.contains("default two-shard caller"));
        }
        fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn supervised_selection_refuses_changed_scope_or_partial_mode() -> Result<(), String> {
        let root = crate::tests::temp_dir("verify-supervised-config-controls");
        for replacement in [
            NATIVE_LIST_CONFIG.replace("list-wrapper =", "run-wrapper ="),
            NATIVE_LIST_CONFIG.replace("filter = 'all()'", "filter = 'package(ripr)'"),
            NATIVE_LIST_CONFIG.replace("target_os = \"linux\"", "target_os = \"windows\""),
            NATIVE_LIST_CONFIG.replace("native-libtest", "other-command"),
        ] {
            supervised_fixture(&root)?;
            write(
                &shard_dir(&root, 1).join("nextest-list-tool-config.toml"),
                &replacement,
            )?;
            let outcome = verify(&supervised_options(&root), Ok(vec![BLOB.to_string(); 4]));
            let expected = if replacement.len() > NATIVE_LIST_CONFIG.len() {
                "cannot read nextest-list-tool-config.toml: receipt exceeds"
            } else {
                "native listing configuration is not canonical"
            };
            assert!(outcome.problems.iter().any(|p| p.contains(expected)));
        }
        for extension in [
            "command_semantics=normalized-test-selection\n",
            "native_list_supervision=native-list-v1\n",
            "command_semantics=exact-argv\nnative_list_supervision=native-list-v1\n",
            "command_semantics=normalized-test-selection\nnative_list_supervision=other\n",
        ] {
            let context = format!("{}{extension}", context(1, 2));
            let error = native_list_mode(&context, &options(&root, 2))
                .err()
                .ok_or("incomplete supervision context was accepted")?;
            assert!(error.contains("unsupported or incomplete"));
        }
        let selected = "command_semantics=normalized-test-selection\n\
                        native_list_supervision=native-list-v1\n";
        for unsupported in [options_all_features(&root, 2), options(&root, 1)] {
            let error = native_list_mode(selected, &unsupported)
                .err()
                .ok_or("supervision mode was accepted for an unsupported caller")?;
            assert!(error.contains("unsupported or incomplete"));
        }
        assert_eq!(
            native_list_mode(&context(1, 2), &options(&root, 2)),
            Ok(false)
        );
        fs::remove_dir_all(root).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
#[path = "verify_test_shards/tests.rs"]
mod contract_tests;
