//! Read-only comparison of a single cut-checklist obligation with a captured PR.
//! The release owner identifies any accepted amendment. We bind that decision
//! to the row it changed without deriving authority from closure prose.
use std::path::Path;
use std::time::Duration;

use crate::publish_rehearsal::roster::read_bounded;
use crate::run::{ByteCaptureBudget, capture_bytes_in_dir_with_env_budget};
use pulldown_cmark::{Event, Parser, Tag};
use serde::Deserialize;

const CHECKLIST: &str = "docs/releases/0.11.0-cut-checklist.md";
const LIMIT: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum State {
    Open,
    Closed,
    Merged,
}

#[derive(Deserialize)]
struct Pull {
    number: u64,
    url: String,
    state: State,
}

struct Row {
    checked: bool,
    record: String,
    source: String,
}

// Recognize only the explicitly declared retention form. Never scan other
// checklist items for a plausible-looking PR number or successor.
fn row(text: &str, pr: u64) -> Result<Row, String> {
    let declaration = format!(
        "Retain PR #{pr} as historical do-not-merge evidence until the accepted successor transaction explicitly consumes or supersedes it."
    );
    let mut found = None;
    let mut depth = 0;
    for (event, span) in Parser::new(text).into_offset_iter() {
        let top_level_item = depth == 1 && matches!(event, Event::Start(Tag::Item));
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
        if !top_level_item {
            continue;
        }
        let raw = text[span].trim_end();
        let Some((checked, body)) = raw
            .strip_prefix("- [ ] ")
            .map(|s| (false, s))
            .or_else(|| raw.strip_prefix("- [x] ").map(|s| (true, s)))
        else {
            continue;
        };
        if !body.starts_with("Retain PR #") {
            continue;
        }
        let item = body.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some(record) = item.strip_prefix(&declaration) else {
            continue;
        };
        if !record.is_empty() && !record.starts_with(' ') {
            continue;
        }
        if found.is_some() {
            return Err(format!("ambiguous retention rows for PR #{pr}"));
        }
        found = Some(Row {
            checked,
            record: record.trim().to_owned(),
            source: raw.replace("\r\n", "\n"),
        });
    }
    found.ok_or_else(|| format!("no matching retention declaration for PR #{pr}"))
}

// Only recognize an affirmative statement about this linked PR in the named
// decision. A request to record a successor, or a quotation of the closer,
// is not such a statement. Unknown prose remains unverified.
fn records_discharge(record: &str, pull: &Pull) -> bool {
    let link = format!("[PR #{}]({})", pull.number, pull.url);
    let Some((lead, rest)) = record.split_once(&link) else {
        return false;
    };
    // The landed #16434 form leads with its reconciliation label, then
    // identifies the PR and frozen pin as the subjects of the decision.
    if !(lead.is_empty() || lead.starts_with("**Reconciled (") && lead.ends_with("):** ")) {
        return false;
    }
    let text = rest.replace("**", "");
    let sentence = if lead.is_empty() {
        text.trim_end_matches('.')
    } else {
        // The reconciled form carries further, separately labelled historical evidence.
        text.split(". ").next().unwrap_or_default()
    };
    for verb in [" is explicitly ", " are explicitly "] {
        let Some((identity, decision)) = sentence.split_once(verb) else {
            continue;
        };
        let identity = identity.trim();
        if !(identity.is_empty() || identity.starts_with('(') && identity.ends_with(')')) {
            continue;
        }
        let Some((action, successor)) = decision.split_once(" by ") else {
            continue;
        };
        let action = action
            .strip_suffix(" for 0.11.0 release purposes")
            .unwrap_or(action);
        if !matches!(action, "superseded" | "consumed") {
            continue;
        }
        if lead.is_empty() {
            // The entire successor must be the reference. A link followed by
            // "only if ...", or by another sentence, is not a decision.
            let successor = successor.strip_prefix("the ").unwrap_or(successor);
            return Parser::new(successor).into_offset_iter().any(|(event, span)| {
                span == (0..successor.len()) && matches!(event, Event::Start(Tag::Link { dest_url, .. }) if successor_url(&dest_url, pull))
            });
        }
        // The checklist also has a recorded transaction form (#16434). Read
        // its affirmative transaction clause and the references inside its
        // parenthesized inventory; do not search arbitrary successor prose.
        let Some(inventory) = successor.strip_prefix("the live-head 0.11.0 source-integration replacement transaction under `docs/RELEASE_TRANSACTION.md` (") else { continue };
        let Some((references, claim)) = inventory.split_once(
            "), and recorded as `historical_evidence_only` in `policy/release-selection.json` (`",
        ) else {
            continue;
        };
        let Some((id, owner)) = claim.split_once("`, owner #") else {
            continue;
        };
        let named_claim = !id.is_empty()
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && owner
                .strip_suffix(')')
                .is_some_and(|number| number.parse::<u64>().is_ok_and(|n| n > 0));
        return named_claim && Parser::new(references).any(|event|
            matches!(event, Event::Start(Tag::Link {dest_url, ..}) if successor_url(&dest_url, pull))
        );
    }
    false
}

fn successor_url(url: &str, pull: &Pull) -> bool {
    let Some(path) = url.strip_prefix("https://github.com/EffortlessMetrics/") else {
        return false;
    };
    let mut parts = path.split('/');
    matches!(parts.next(), Some("ripr" | "ripr-swarm"))
        && matches!(parts.next(), Some("issues" | "pull"))
        && parts.next().is_some_and(|n| {
            n.parse::<u64>()
                .is_ok_and(|id| id > 0 && !(path.starts_with("ripr-swarm/") && id == pull.number))
        })
        && parts.next().is_none()
}

fn git(args: &[&str]) -> Result<String, String> {
    let args = ["--no-lazy-fetch", "--no-replace-objects"]
        .into_iter()
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let output = capture_bytes_in_dir_with_env_budget(
        Path::new("git"),
        &args,
        Path::new("."),
        (
            &[],
            &[
                "GIT_DIR",
                "GIT_COMMON_DIR",
                "GIT_WORK_TREE",
                "GIT_INDEX_FILE",
            ],
        ),
        ByteCaptureBudget {
            timeout: Duration::from_secs(10),
            stdout_bytes: LIMIT,
            stderr_bytes: 4096,
        },
        "retention amendment",
    )?;
    if output.timed_out || !output.status.is_some_and(|s| s.success()) {
        return Err(
            "cannot verify accepted amendment against local origin/main and checklist history"
                .into(),
        );
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

pub(crate) fn check(path: &str, amendment: Option<&str>) -> Result<(), String> {
    let bytes = read_bounded(Path::new(path), 16 * 1024)
        .map_err(|e| format!("PR observation {path}: {e}"))?;
    let pull: Pull =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid PR observation: {e}"))?;
    let pr = pull.number;
    if pr == 0 || pull.url != format!("https://github.com/EffortlessMetrics/ripr-swarm/pull/{pr}") {
        return Err("PR observation does not bind a ripr-swarm PR number and URL".into());
    }
    let text =
        read_bounded(Path::new(CHECKLIST), LIMIT).map_err(|e| format!("{CHECKLIST}: {e}"))?;
    let current = row(std::str::from_utf8(&text).map_err(|e| e.to_string())?, pr)?;
    if matches!(pull.state, State::Open) {
        println!("PR #{pr} observed open; no closed-item mismatch.");
        return Ok(());
    }
    if !current.checked {
        return Err(format!(
            "PR #{pr} observed closed while {CHECKLIST} still declares retention"
        ));
    }
    let sha = amendment.filter(|sha| super::is_sha(sha)).ok_or_else(|| format!(
        "PR #{pr} observed closed; checked row requires the release owner's accepted amendment (full commit SHA)"
    ))?;
    if git(&["cat-file", "-t", sha])?.trim() != "commit" {
        return Err("accepted amendment must name a commit object".into());
    }
    git(&[
        "merge-base",
        "--is-ancestor",
        sha,
        "refs/remotes/origin/main",
    ])?;
    let before = row(
        &git(&["cat-file", "blob", &format!("{sha}^:{CHECKLIST}")])?,
        pr,
    )?;
    let after = row(
        &git(&["cat-file", "blob", &format!("{sha}:{CHECKLIST}")])?,
        pr,
    )?;
    if before.checked
        || !after.checked
        || after.record == before.record
        || !records_discharge(&after.record, &pull)
        || after.source != current.source
    {
        return Err(format!(
            "{sha} does not bind PR #{pr}'s current reconciliation to a distinct amendment of its retention row"
        ));
    }
    println!(
        "PR #{pr} observed closed; checklist reconciliation matches named accepted amendment {sha}."
    );
    Ok(())
}
