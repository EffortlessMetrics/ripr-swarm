//! Repository guard for automatic workflows.
//!
//! A fast-forward promotion makes the frozen ripr-swarm tree the public
//! `EffortlessMetrics/ripr` tree byte for byte, so every workflow file in this
//! repository also lands in public ripr. A workflow that starts on its own
//! (a schedule, pull request, merge queue or push event) would then run in
//! both repositories. This check makes that a recorded decision:
//!
//! * every job of an automatic workflow opens its `if:` with the ripr-swarm
//!   guard, exactly `guard` or `guard && (...)` with the parenthesis closing
//!   at the end, so the guard binds the whole condition; or
//! * the file is listed in `runs_in_both` with a reason; or
//! * the file is a source-only workflow (`.github/workflows/source-only-*`)
//!   whose jobs carry the source repository guard instead.
//!
//! The guard is an exact text match. In ripr-swarm it is true, so a guarded
//! job runs exactly when it ran before: `guard && (E)` equals `E` there, and
//! the status functions in `E` are unchanged. A misspelled guard is refused
//! rather than silently skipping a required swarm job, which GitHub would
//! report as passing. A guarded job on a pull request or merge queue event
//! may not produce one of public ripr's required contexts either, because in
//! public ripr that job is skipped and a skipped required job also passes.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::workflow_lifecycle::event_declarations;

pub const LEDGER: &str = "policy/repository-guard.toml";

const MANUAL_EVENTS: [&str; 2] = ["workflow_dispatch", "workflow_call"];
const REQUEST_EVENTS: [&str; 3] = ["pull_request", "pull_request_target", "merge_group"];
const SOURCE_ONLY_PREFIX: &str = ".github/workflows/source-only-";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub schema_version: String,
    pub swarm_repository: String,
    pub guard: String,
    pub source_guard: String,
    pub public_required_settings: String,
    #[serde(default)]
    pub runs_in_both: Vec<RunsInBoth>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunsInBoth {
    pub path: String,
    pub reason: String,
}

pub fn parse_ledger(text: &str) -> Result<Ledger, String> {
    toml::from_str(text).map_err(|error| format!("{LEDGER}: {error}"))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub name: Option<String>,
    pub condition: Option<String>,
}

impl Job {
    fn context(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }
}

/// Every violation for the ledger against the given workflow texts and, when
/// present, public ripr's settings contract.
pub fn violations(
    ledger: &Ledger,
    workflows: &[(String, String)],
    public_settings: Option<&str>,
) -> Vec<String> {
    let mut violations = Vec::new();
    if ledger.schema_version != "1.0" {
        violations.push(format!(
            "{LEDGER}: schema_version must be \"1.0\", found {:?}",
            ledger.schema_version
        ));
    }
    if ledger.guard != format!("github.repository == '{}'", ledger.swarm_repository) {
        violations.push(format!(
            "{LEDGER}: guard must be exactly `github.repository == '{}'`",
            ledger.swarm_repository
        ));
    }
    let required: BTreeSet<String> = public_settings
        .map(required_contexts)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let mut exempt = BTreeMap::new();
    for entry in &ledger.runs_in_both {
        if entry.reason.trim().is_empty() {
            violations.push(format!(
                "{LEDGER}: runs_in_both {} needs a reason",
                entry.path
            ));
        }
        if exempt.insert(entry.path.as_str(), entry).is_some() {
            violations.push(format!("{LEDGER}: runs_in_both lists {} twice", entry.path));
        }
    }
    let present: BTreeSet<&str> = workflows.iter().map(|(path, _)| path.as_str()).collect();
    for path in exempt.keys() {
        if !present.contains(path) {
            violations.push(format!(
                "{LEDGER}: runs_in_both names {path}, which is not a workflow file"
            ));
        }
    }
    for (path, text) in workflows {
        let events = match event_declarations(text) {
            Ok(events) => events,
            // workflow_lifecycle reports unreadable event blocks.
            Err(_) => continue,
        };
        let automatic: Vec<&str> = events
            .keys()
            .map(String::as_str)
            .filter(|event| !MANUAL_EVENTS.contains(event))
            .collect();
        if exempt.contains_key(path.as_str()) {
            if automatic.is_empty() {
                violations.push(format!(
                    "{LEDGER}: runs_in_both names {path}, which starts no automatic event; remove the entry"
                ));
            }
            continue;
        }
        if automatic.is_empty() {
            continue;
        }
        let requests = automatic.iter().any(|event| REQUEST_EVENTS.contains(event));
        let source_only = path.starts_with(SOURCE_ONLY_PREFIX);
        let jobs = jobs(text);
        if jobs.is_empty() {
            violations.push(format!(
                "{path}: starts on {} but no job could be read, so its repository guard is unchecked",
                automatic.join(", ")
            ));
        }
        for job in jobs {
            let condition = job.condition.as_deref().map(normalize);
            let swarm_guarded = condition
                .as_deref()
                .is_some_and(|condition| opens_with(condition, &ledger.guard));
            let source_guarded = source_only
                && condition
                    .as_deref()
                    .is_some_and(|condition| opens_with(condition, &ledger.source_guard));
            if !swarm_guarded && !source_guarded {
                violations.push(format!(
                    "{path}: job `{}` starts on {} but its `if:` does not open with `{}` (exactly, or `{} && (...)`); a fast-forward would run it in public ripr. Guard it, or list the file under runs_in_both in {LEDGER} with a reason",
                    job.id,
                    automatic.join(", "),
                    ledger.guard,
                    ledger.guard
                ));
                continue;
            }
            if swarm_guarded && requests && required.contains(job.context()) {
                violations.push(format!(
                    "{path}: guarded job `{}` produces `{}`, a required context in {}; in public ripr the job is skipped and a skipped required job passes",
                    job.id,
                    job.context(),
                    ledger.public_required_settings
                ));
            }
        }
    }
    violations
}

/// `guard` alone, or `guard && (...)` whose opening parenthesis closes only
/// at the very end, so the guard binds the whole condition.
fn opens_with(condition: &str, guard: &str) -> bool {
    if condition == guard {
        return true;
    }
    condition
        .strip_prefix(guard)
        .and_then(|rest| rest.strip_prefix(" && ("))
        .is_some_and(closes_only_at_end)
}

/// Strips a whole-expression `${{ }}` wrapper and collapses whitespace.
pub fn normalize(condition: &str) -> String {
    let trimmed = condition.trim();
    let inner = trimmed
        .strip_prefix("${{")
        .and_then(|rest| rest.strip_suffix("}}"))
        .unwrap_or(trimmed);
    inner.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// True when `rest` (the text after an opening parenthesis) closes that
/// parenthesis at its last character and nowhere earlier. Parentheses inside
/// single-quoted expression strings do not count.
fn closes_only_at_end(rest: &str) -> bool {
    let mut depth = 1usize;
    let mut quoted = false;
    let chars: Vec<char> = rest.chars().collect();
    for (index, character) in chars.iter().enumerate() {
        match character {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return index + 1 == chars.len();
                }
            }
            _ => {}
        }
    }
    false
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner.to_string();
        }
    }
    value.to_string()
}

/// Jobs under the top-level `jobs:` mapping, with their `name:` and `if:`.
/// A block scalar `if:` (`>-`, `>`, `|`, `|-`) is joined with spaces. Every
/// key line at job depth counts as a job, whatever follows the colon, so a
/// trailing comment or an inline mapping cannot hide a job from the check.
pub fn jobs(text: &str) -> Vec<Job> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let Some(start) = lines.iter().position(|line| {
        line.strip_prefix("jobs:")
            .is_some_and(|rest| rest.trim().is_empty() || rest.trim_start().starts_with('#'))
    }) else {
        return found;
    };
    let mut index = start + 1;
    while index < lines.len() {
        let line = lines[index];
        if !line.trim().is_empty() && indent(line) == 0 && !line.starts_with('#') {
            break;
        }
        let is_job = indent(line) == 2 && !line.trim_start().starts_with('#') && line.contains(':');
        if !is_job {
            index += 1;
            continue;
        }
        let id = unquote(line.trim().split(':').next().unwrap_or_default());
        let mut job = Job {
            id,
            name: None,
            condition: None,
        };
        index += 1;
        while index < lines.len() {
            let inner = lines[index];
            if !inner.trim().is_empty()
                && indent(inner) <= 2
                && !inner.trim_start().starts_with('#')
            {
                break;
            }
            if indent(inner) == 4 {
                let trimmed = inner.trim();
                if let Some(value) = trimmed.strip_prefix("name:") {
                    job.name = Some(unquote(value));
                } else if let Some(value) = trimmed.strip_prefix("if:") {
                    let value = value.trim();
                    if matches!(value, ">-" | ">" | "|" | "|-") {
                        let mut parts = Vec::new();
                        while index + 1 < lines.len()
                            && (lines[index + 1].trim().is_empty() || indent(lines[index + 1]) > 4)
                        {
                            index += 1;
                            parts.push(lines[index].trim());
                        }
                        job.condition = Some(parts.join(" "));
                    } else {
                        job.condition = Some(unquote(value));
                    }
                }
            }
            index += 1;
        }
        found.push(job);
    }
    found
}

/// The `contexts:` list of a Settings-app file.
pub fn required_contexts(settings: &str) -> Vec<String> {
    let mut contexts = Vec::new();
    let mut active: Option<usize> = None;
    for line in settings.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let depth = indent(line);
        match active {
            Some(base) if depth >= base => {
                if let Some(item) = line.trim().strip_prefix("- ") {
                    contexts.push(unquote(item));
                    continue;
                }
                active = None;
            }
            _ => active = None,
        }
        if line.trim() == "contexts:" {
            active = Some(depth);
        }
    }
    contexts
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUARD: &str = "github.repository == 'EffortlessMetrics/ripr-swarm'";
    const SOURCE_GUARD: &str = "(github.repository == 'EffortlessMetrics/ripr' || (github.event_name == 'workflow_dispatch' && inputs.rehearse_in_swarm))";
    const SETTINGS: &str = "branches:\n  - name: main\n    protection:\n      required_status_checks:\n        contexts:\n          - rust\n          - cargo-deny\n      enforce_admins: true\n";

    fn ledger(runs_in_both: &str) -> Result<Ledger, String> {
        parse_ledger(&format!(
            "schema_version = \"1.0\"\nswarm_repository = \"EffortlessMetrics/ripr-swarm\"\nguard = \"{GUARD}\"\nsource_guard = \"{SOURCE_GUARD}\"\npublic_required_settings = \".github/source-settings.yml\"\n{runs_in_both}"
        ))
    }

    fn workflow(events: &str, jobs: &str) -> String {
        format!("name: W\non:\n  workflow_dispatch:\n{events}permissions: {{}}\njobs:\n{jobs}")
    }

    fn check(ledger: &Ledger, path: &str, text: &str) -> Vec<String> {
        violations(
            ledger,
            &[(path.to_string(), text.to_string())],
            Some(SETTINGS),
        )
    }

    const SCHEDULE: &str = "  schedule:\n    - cron: '1 2 * * *'\n";
    const PATH: &str = ".github/workflows/nightly.yml";

    #[test]
    fn guarded_automatic_jobs_pass_in_every_spelling() -> Result<(), String> {
        let ledger = ledger("")?;
        let text = workflow(
            SCHEDULE,
            &format!(
                "  bare:\n    if: {GUARD}\n    runs-on: x\n  wrapped:\n    if: {GUARD} && (always() && github.ref == 'refs/heads/main')\n    runs-on: x\n  expr:\n    if: ${{{{ {GUARD} && (!cancelled()) }}}}\n    runs-on: x\n  folded:\n    name: Folded\n    if: >-\n      {GUARD} && (\n      !cancelled() &&\n      needs.a.result == 'success'\n      )\n    runs-on: x\n"
            ),
        );
        let parsed = jobs(&text);
        assert_eq!(parsed.len(), 4, "fixture must parse four jobs: {parsed:#?}");
        assert_eq!(parsed[3].name.as_deref(), Some("Folded"));
        let found = check(&ledger, PATH, &text);
        assert!(found.is_empty(), "{found:#?}");
        Ok(())
    }

    #[test]
    fn unguarded_misspelled_or_loose_guards_are_refused() -> Result<(), String> {
        let ledger = ledger("")?;
        for (condition, why) in [
            (None, "no if"),
            (Some("github.event_name == 'schedule'"), "no guard"),
            (
                Some("github.repository == 'EffortlessMetrics/ripr-swam' && (always())"),
                "misspelled repository",
            ),
            (
                Some(&*format!("{GUARD} && always() || failure()")),
                "guard does not bind an ||",
            ),
            (
                Some(&*format!("{GUARD} && (a) || (b)")),
                "parenthesis closes early",
            ),
            (Some(&*format!("always() && {GUARD}")), "guard not first"),
        ] {
            let job = match condition {
                Some(condition) => format!("  job:\n    if: {condition}\n    runs-on: x\n"),
                None => "  job:\n    runs-on: x\n".to_string(),
            };
            let found = check(&ledger, PATH, &workflow(SCHEDULE, &job));
            assert!(
                found
                    .iter()
                    .any(|v| v.contains("job `job`") && v.contains("does not open with")),
                "{why}: {found:#?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_job_the_reader_could_miss_is_refused() -> Result<(), String> {
        let ledger = ledger("")?;
        for job in [
            "  job: # nightly\n    runs-on: x\n",
            "  \"job\":\n    runs-on: x\n",
            "  job: { runs-on: x }\n",
        ] {
            let guarded = format!("  first:\n    if: {GUARD}\n    runs-on: x\n{job}");
            let found = check(&ledger, PATH, &workflow(SCHEDULE, &guarded));
            assert!(
                matches!(found.as_slice(), [only] if only.contains("job `job`")),
                "{job}: {found:#?}"
            );
        }
        let commented =
            workflow(SCHEDULE, "  job:\n    runs-on: x\n").replace("\njobs:\n", "\njobs: # all\n");
        assert!(
            check(&ledger, PATH, &commented)
                .iter()
                .any(|v| v.contains("job `job`"))
        );
        // Jobs at another depth are not read, so the file is refused whole.
        let deeper = workflow(SCHEDULE, "    job:\n      runs-on: x\n");
        assert!(
            check(&ledger, PATH, &deeper)
                .iter()
                .any(|v| v.contains("no job could be read"))
        );
        Ok(())
    }

    #[test]
    fn manual_only_workflows_need_no_guard() -> Result<(), String> {
        let ledger = ledger("")?;
        let found = check(
            &ledger,
            PATH,
            &workflow("  workflow_call:\n", "  job:\n    runs-on: x\n"),
        );
        assert!(found.is_empty(), "{found:#?}");
        Ok(())
    }

    #[test]
    fn runs_in_both_needs_a_reason_and_a_live_automatic_file() -> Result<(), String> {
        let open = workflow(SCHEDULE, "  job:\n    runs-on: x\n");
        let listed = ledger(&format!(
            "[[runs_in_both]]\npath = \"{PATH}\"\nreason = \"public ripr runs this today\"\n"
        ))?;
        assert!(check(&listed, PATH, &open).is_empty());
        let blank = ledger(&format!(
            "[[runs_in_both]]\npath = \"{PATH}\"\nreason = \" \"\n"
        ))?;
        assert!(
            check(&blank, PATH, &open)
                .iter()
                .any(|v| v.contains("needs a reason"))
        );
        let manual = workflow("", "  job:\n    runs-on: x\n");
        assert!(
            check(&listed, PATH, &manual)
                .iter()
                .any(|v| v.contains("starts no automatic event"))
        );
        let gone = violations(&listed, &[], Some(SETTINGS));
        assert!(
            gone.iter().any(|v| v.contains("not a workflow file")),
            "{gone:#?}"
        );
        Ok(())
    }

    #[test]
    fn guarded_request_job_may_not_produce_a_public_required_context() -> Result<(), String> {
        let ledger = ledger("")?;
        let request = "  pull_request:\n";
        let named = format!("  deny:\n    name: cargo-deny\n    if: {GUARD}\n    runs-on: x\n");
        let found = check(&ledger, PATH, &workflow(request, &named));
        assert!(
            found.iter().any(|v| v.contains("produces `cargo-deny`")),
            "{found:#?}"
        );
        let by_id = format!("  rust:\n    if: {GUARD}\n    runs-on: x\n");
        assert!(
            check(&ledger, PATH, &workflow("  merge_group:\n", &by_id))
                .iter()
                .any(|v| v.contains("produces `rust`"))
        );
        // A scheduled job never reports on a pull request head.
        assert!(check(&ledger, PATH, &workflow(SCHEDULE, &named)).is_empty());
        // Without public's settings file the context check has nothing to read.
        assert!(violations(&ledger, &[(PATH.into(), workflow(request, &named))], None).is_empty());
        Ok(())
    }

    #[test]
    fn source_only_files_may_carry_the_source_guard_instead() -> Result<(), String> {
        let ledger = ledger("")?;
        let job = format!(
            "  rust:\n    if: {SOURCE_GUARD} && (github.event_name == 'push')\n    runs-on: x\n"
        );
        let text = workflow("  push:\n", &job);
        assert!(check(&ledger, ".github/workflows/source-only-ci.yml", &text).is_empty());
        assert!(
            check(&ledger, PATH, &text)
                .iter()
                .any(|v| v.contains("does not open with"))
        );
        Ok(())
    }

    #[test]
    fn settings_contexts_parse_only_the_contexts_list() {
        assert_eq!(required_contexts(SETTINGS), vec!["rust", "cargo-deny"]);
    }
}
