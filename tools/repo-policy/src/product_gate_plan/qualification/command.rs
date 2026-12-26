use super::{BTreeMap, BTreeSet, Portfolio, ProductGatePlan, Request, Scope};
use crate::qualification_scope::{Entry, capture_history, changes, text, verify_checkout};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::Path;

const VERSION: &str = "plan-v1";
const USAGE: &str = "usage: cargo policy qualification-plan --source <git-directory> --protected-main <sha> --event-base <sha> --head <sha> --constituents <json> --labels <csv> --reason <admission-reason> (--out <new-file> | --verify <file>)";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Constituent {
    pr: u64,
    head: String,
    queue_entry: String,
    // This is the admission record. It can never narrow qualification.
    docs_only: String,
}

#[derive(Serialize)]
struct Plan {
    version: &'static str,
    repository: String,
    run_id: String,
    run_attempt: String,
    event_name: String,
    reason: String,
    labels: BTreeSet<String>,
    controller_source: &'static str,
    controller_compiler: &'static str,
    scope: Scope,
    tree: String,
    config_blobs: BTreeMap<&'static str, String>,
    target: &'static str,
    pr_delta: Option<Entry>,
    pending_prs: Vec<u64>,
    constituents: Vec<Constituent>,
    #[serde(flatten)]
    portfolio: Portfolio,
}

fn env(key: &str) -> Result<String, String> {
    std::env::var(key).map_err(|error| format!("qualification requires {key}: {error}"))
}

fn positive(value: &str) -> bool {
    !value.starts_with('0') && !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn repository_name(value: &str) -> bool {
    let Some((owner, repo)) = value.split_once('/') else {
        return false;
    };
    [owner, repo].iter().all(|s| {
        !matches!(*s, "" | "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    })
}

fn sha(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && value.bytes().any(|b| b != b'0')
}

// The full tree binds the source and runtime closure, including absent paths.
// Name the independent build/selector inputs explicitly as well. Tree entries
// suffice here; allocation must work without fetching product blobs.
fn config(root: &Path, head: &str) -> Result<BTreeMap<&'static str, String>, String> {
    const PATHS: [&str; 9] = [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        ".config/nextest.toml",
        ".github/workflows/routed-rust.yml",
        ".github/workflows/rust-gates.yml",
        ".github/workflows/rust-test-shards.yml",
        ".github/workflows/vscode-e2e.yml",
    ];
    let mut args = vec!["ls-tree", "-z", "--full-tree", head, "--"];
    args.extend(PATHS);
    let output = text(root, &args)?;
    let mut config = BTreeMap::new();
    for row in output.split_terminator('\0') {
        let (metadata, path) = row.split_once('\t').ok_or("invalid build input")?;
        let oid = metadata
            .strip_prefix("100644 blob ")
            .filter(|hash| sha(hash))
            .ok_or("build input is not a regular blob")?;
        let path = PATHS
            .into_iter()
            .find(|name| *name == path)
            .ok_or("unexpected build input")?;
        if config.insert(path, oid.to_owned()).is_some() {
            return Err("duplicate build input".into());
        }
    }
    if let Some(missing) = PATHS.iter().find(|p| !config.contains_key(**p)) {
        return Err(format!("missing required build input {missing}"));
    }
    Ok(config)
}

// Admission authenticates event members (live H, queue entry, merge tree).
// Prefixes before Be are still part of selection, not additional claims of
// live review. Preserve their ordered squash identities and PR numbers.
fn queue(root: &Path, scope: &Scope, members: &[Constituent]) -> Result<Vec<u64>, String> {
    let first = scope
        .entries
        .iter()
        .position(|entry| entry.base == scope.event_base)
        .ok_or("no pending event entry")?;
    if members.len() != scope.entries.len() - first {
        return Err("constituent count disagrees with event history".into());
    }
    let mut pending = Vec::new();
    let mut queue_entries = BTreeSet::new();
    for (i, entry) in scope.entries.iter().enumerate() {
        let record = text(
            root,
            &[
                "show",
                "--no-patch",
                "--no-show-signature",
                "--format=%P%n%s",
                &entry.head,
                "--",
            ],
        )?;
        let (parents, subject) = record
            .trim_end()
            .split_once('\n')
            .ok_or("missing queue subject")?;
        if parents != entry.base {
            return Err("queue commits require exactly one parent".into());
        }
        let pr = subject
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once("(#"))
            .map(|(_, n)| n)
            .filter(|n| positive(n))
            .and_then(|n| n.parse::<u64>().ok())
            .ok_or("missing queue PR identity")?;
        if pending.contains(&pr) {
            return Err("duplicate pending PR".into());
        }
        pending.push(pr);
        if i < first {
            continue;
        }
        let member = &members[i - first];
        if member.pr != pr {
            return Err("constituent order disagrees with queue history".into());
        }
        if !sha(&member.head) || !matches!(member.docs_only.as_str(), "true" | "false") {
            return Err("invalid constituent identity".into());
        }
        if member.queue_entry.is_empty()
            || !member.queue_entry.bytes().all(|c| c.is_ascii_graphic())
            || !queue_entries.insert(&member.queue_entry)
        {
            return Err("invalid or repeated queue entry".into());
        }
    }
    Ok(pending)
}

fn pull_request(root: &Path, scope: &Scope) -> Result<Entry, String> {
    let parents = text(root, &["rev-list", "--parents", "-n", "1", &scope.head])?;
    let fields: Vec<_> = parents.split_whitespace().collect();
    let [merge, base, head] = fields.as_slice() else {
        return Err("expected two-parent PR preview".into());
    };
    if *merge != scope.head || *base != scope.event_base || scope.event_base != scope.accepted_base
    {
        return Err("PR preview is not based on the admitted protected commit".into());
    }
    let anchors = text(root, &["merge-base", "--all", base, head])?;
    let anchor = anchors.trim();
    if !sha(anchor) {
        return Err("ambiguous PR comparison".into());
    }
    Ok(Entry {
        base: anchor.to_owned(),
        head: (*head).to_owned(),
        changes: changes(root, anchor, head)?,
    })
}

fn observe(args: &BTreeMap<&str, &str>) -> Result<Plan, String> {
    let repository = env("GITHUB_REPOSITORY")?;
    let run_id = env("GITHUB_RUN_ID")?;
    let run_attempt = env("GITHUB_RUN_ATTEMPT")?;
    let event_name = env("GITHUB_EVENT_NAME")?;
    let head = args["--head"];
    if !repository_name(&repository)
        || !positive(&run_id)
        || !positive(&run_attempt)
        || !sha(head)
        || env("GITHUB_SHA")? != head
    {
        return Err("invalid qualification repository, run, attempt or event head".into());
    }
    let protected = args["--protected-main"];
    verify_checkout(Path::new("."), protected).map_err(|e| format!("controller checkout: {e}"))?;
    let root = Path::new(args["--source"]);
    if text(root, &["rev-parse", "--is-shallow-repository"])?.trim() != "false" {
        return Err("incomplete qualification history".into());
    }
    let scope = capture_history(root, protected, args["--event-base"], head)?;
    // The independent editor detector may fetch main after a prefix lands.
    // A revert to any such tree gives it an empty diff, which selects proof.
    let mut revisions = vec![format!("{head}^{{tree}}")];
    if event_name == "merge_group" && scope.entries.len() > 1 {
        revisions.extend(scope.entries.iter().map(|e| format!("{}^{{tree}}", e.base)));
    }
    let mut args_tree = vec!["rev-parse"];
    args_tree.extend(revisions.iter().map(String::as_str));
    let raw = text(root, &args_tree)?;
    let trees: Vec<_> = raw.lines().collect();
    if trees.len() != revisions.len() || trees.iter().any(|t| !sha(t)) {
        return Err("missing qualification tree".into());
    }
    let tree = trees[0].to_owned();
    let constituents: Vec<Constituent> = serde_json::from_str(args["--constituents"])
        .map_err(|e| format!("invalid constituents: {e}"))?;
    let reason = args["--reason"];
    let labels: BTreeSet<_> = args["--labels"]
        .split(',')
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect();
    let mut pending_prs = Vec::new();
    let mut pr_delta = None;
    match (event_name.as_str(), reason) {
        ("merge_group", "candidate_current_unique_bounded" | "mechanical_relocation_admitted") => {
            pending_prs = queue(root, &scope, &constituents)?;
            if reason == "mechanical_relocation_admitted" && pending_prs.len() != 1 {
                return Err("mechanical relocation requires an isolated queue composition".into());
            }
        }
        (
            "pull_request",
            "candidate_current_unique_bounded"
            | "history_sync_admitted"
            | "mechanical_relocation_admitted",
        ) if constituents.is_empty() => {
            pr_delta = Some(pull_request(root, &scope)?);
        }
        ("workflow_dispatch", "" | "non_pull_request_invocation")
            if constituents.is_empty()
                && scope.entries.is_empty()
                && scope.event_base == head
                && scope.accepted_base == head => {}
        _ => {
            return Err(
                "unsupported or contradictory qualification event, reason or membership".into(),
            );
        }
    }
    let portfolio = ProductGatePlan::qualification(Request {
        event: &event_name,
        reason,
        labels: &labels,
        scope: &scope,
        pr_delta: pr_delta.as_ref(),
        repeats_tree: trees[1..].contains(&trees[0]),
        docs_eligible: constituents.len() <= 1
            && constituents.iter().all(|m| m.docs_only == "true"),
        transaction: &format!("{repository}/{head}/{run_id}/{run_attempt}"),
    })?;
    let config_blobs = config(root, head)?;
    verify_checkout(Path::new("."), protected).map_err(|e| format!("controller checkout: {e}"))?;
    Ok(Plan {
        version: VERSION,
        repository,
        run_id,
        run_attempt,
        event_name,
        reason: reason.to_owned(),
        labels,
        controller_source: env!("REPO_POLICY_SOURCE_ID"),
        controller_compiler: env!("REPO_POLICY_COMPILER_ID"),
        scope,
        tree,
        config_blobs,
        target: "x86_64-unknown-linux-gnu",
        pr_delta,
        pending_prs,
        constituents,
        portfolio,
    })
}

pub fn command(args: &[String]) -> Result<(), String> {
    let mut values = BTreeMap::new();
    for pair in args.chunks(2) {
        let [key, value] = pair else {
            return Err(USAGE.into());
        };
        if values.insert(key.as_str(), value.as_str()).is_some() {
            return Err(USAGE.into());
        }
    }
    if values.len() != 8
        || ![
            "--source",
            "--protected-main",
            "--event-base",
            "--head",
            "--constituents",
            "--labels",
            "--reason",
        ]
        .iter()
        .all(|key| values.contains_key(key))
        || !(values.contains_key("--out") || values.contains_key("--verify"))
    {
        return Err(USAGE.into());
    }
    let plan = observe(&values)?;
    let bytes = serde_json::to_vec(&plan).map_err(|e| e.to_string())?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let expected =
        serde_json::to_string(&plan.portfolio.expected_results).map_err(|e| e.to_string())?;
    if let Some(path) = values.get("--verify") {
        if fs::read(path).map_err(|e| format!("cannot read plan: {e}"))? != bytes {
            return Err("qualification plan differs from the exact current transaction".into());
        }
    } else {
        fs::File::create_new(values["--out"])
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(|e| format!("cannot create plan: {e}"))?;
    }
    let selected = plan.portfolio.selection;
    // Only closed projections and validated identifiers reach GITHUB_OUTPUT.
    println!("plan_version={VERSION}");
    println!("plan_sha256={digest}");
    println!("plan_tree={}", plan.tree);
    println!(
        "plan_identity={VERSION}:{}:{}:{}:{}:{}:{}:{digest}",
        plan.repository,
        plan.scope.protected_main,
        plan.scope.head,
        plan.tree,
        plan.run_id,
        plan.run_attempt
    );
    println!("expected_results={expected}");
    println!("rust={}", selected.rust);
    println!("docs_only={}", selected.docs_only);
    println!("vscode={}", selected.vscode);
    println!("docs_markdown={}", selected.docs_markdown);
    println!("docs_capability={}", selected.docs_capability);
    Ok(())
}
