//! Availability-aware input context and bounded recovery for the
//! `analysis_timeout` refusal (#10796).
//!
//! When the `ripr check` wall-clock budget expires, the typed refusal stays
//! honest — exit 2, empty findings, zeroed summary, non-consumable — but the
//! caller needs to know what was asked, what the producers actually resolved
//! before the deadline, and one concrete bounded next action. This module is
//! the projection authority for that context: the CLI stashes a
//! [`TimeoutRefusalProjection`] when the budget fires, and the refusal
//! renderer consumes it with [`take_stashed`]. No new discovery runs here;
//! resolved facts come only from [`PublishedInputFacts`] the producers
//! completed and published before the deadline.

use crate::analysis::{CapturedInputFacts, InputSource};
use crate::app::CheckInput;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

/// The requested input source the CLI established before analysis, with the
/// explicitness of its source flags. `source` is the input mode
/// (committed/working-tree/supplied-diff/git-candidate), never the analysis
/// effort mode.
pub(crate) struct RequestedSourceContext {
    pub(crate) source: InputSource,
    /// `--worktree` was on argv.
    pub(crate) worktree_explicit: bool,
    /// `--committed` was on argv.
    pub(crate) committed_explicit: bool,
    /// `--candidate-tree` value, when a candidate subject was requested.
    pub(crate) candidate_tree: Option<String>,
    /// `--candidate-base` value, when one was requested.
    pub(crate) candidate_base: Option<String>,
}

/// Invocation authority plus producer-published facts for one timed-out run.
pub(crate) struct TimeoutRefusalProjection {
    root: PathBuf,
    base: Option<String>,
    diff_file: Option<PathBuf>,
    analysis_mode: &'static str,
    /// The effective unchanged-tests setting; `false` must ride the retry as
    /// `--no-unchanged-tests` or the retry analyzes a different finding set.
    include_unchanged_tests: bool,
    /// Explicit Perl facts packet path, when the invocation named one.
    perl_facts_path: Option<PathBuf>,
    /// Explicit suppression-policy path, when the invocation named one.
    suppression_policy: Option<PathBuf>,
    scope_include: Vec<String>,
    scope_exclude: Vec<String>,
    requested: RequestedSourceContext,
    expired_budget: Duration,
    json_output: bool,
    /// The explicit `--format VALUE` spelling from argv, preserved verbatim;
    /// `None` when the format was `--json` or the default human renderer.
    format_explicit: Option<String>,
    /// Explicit `--output-dir` destination, when the fanout invocation named
    /// one. The refused set occupies that directory (custody rejects an
    /// existing destination before analysis), so the retry command never
    /// repeats it — the note names the occupied destination instead.
    output_dir: Option<PathBuf>,
    published: Option<CapturedInputFacts>,
}

/// Build the projection from the invocation snapshot, the requested source
/// selection, the expired budget, the explicit format/output choices argv
/// made, and whatever the producers published before the deadline (`None` =
/// early timeout, no producer completed).
pub(crate) fn build(
    input: &CheckInput,
    requested: RequestedSourceContext,
    expired_budget: Duration,
    json_output: bool,
    format_explicit: Option<String>,
    output_dir: Option<PathBuf>,
    published: Option<CapturedInputFacts>,
) -> TimeoutRefusalProjection {
    TimeoutRefusalProjection {
        root: input.root.clone(),
        base: input.base.clone(),
        diff_file: input.diff_file.clone(),
        analysis_mode: input.mode.as_str(),
        include_unchanged_tests: input.include_unchanged_tests,
        perl_facts_path: input.perl_facts_path.clone(),
        suppression_policy: input.suppression_policy.clone(),
        scope_include: input.scope.include().to_vec(),
        scope_exclude: input.scope.exclude().to_vec(),
        requested,
        expired_budget,
        json_output,
        format_explicit,
        output_dir,
        published,
    }
}

/// Whether a stdin (`--diff -`) diff was requested. The consumed bytes cannot
/// be replayed, so no literal retry command is offered for that input.
fn is_stdin_diff(diff_file: Option<&std::path::Path>) -> bool {
    diff_file == Some(std::path::Path::new("-"))
}

/// One resolved fact: available with its value, or unavailable with the
/// reason. An early deadline reads `not_published_before_deadline`; a fact
/// the producing stage completed but never computes for this source reads
/// `not_computed_for_source`; a fact published at or after the deadline stamp
/// (a producer finishing in the cancel grace) reads
/// `published_after_deadline` — never `available`. Only the fact's own
/// producer stage may upgrade a missing fact to `not_computed_for_source`
/// (#10796 review): an interrupted intake must keep the deadline reason.
fn fact<T: serde::Serialize>(
    value: Option<T>,
    producer_published: bool,
    post_deadline: bool,
    producer: Option<&str>,
) -> Value {
    if post_deadline {
        return json!({"available": false, "reason": "published_after_deadline"});
    }
    match value {
        Some(value) => match producer {
            Some(producer) => json!({"available": true, "value": value, "producer": producer}),
            None => json!({"available": true, "value": value}),
        },
        None if producer_published => {
            json!({"available": false, "reason": "not_computed_for_source"})
        }
        None => json!({"available": false, "reason": "not_published_before_deadline"}),
    }
}

/// What a retry re-reads: named from the requested source, never silently
/// pinned to the timed-out run's snapshot. The committed-history diff is the
/// `<base>...HEAD` range, so both endpoints are live refs; a working-tree
/// diff re-reads live bytes and re-resolves the merge base, which reads the
/// base ref and `HEAD`.
fn rereads(self_: &TimeoutRefusalProjection) -> Vec<&'static str> {
    match self_.requested.source {
        InputSource::Committed => {
            let mut reads = vec!["base-ref", "head-ref"];
            if self_.base.is_none() {
                reads.push("default-base-resolution");
            }
            reads
        }
        InputSource::WorkingTree => {
            let mut reads = vec!["worktree-bytes"];
            if self_.base.is_none() {
                // Default-base resolution covers the merge-base re-resolution
                // (base and HEAD) under one label.
                reads.push("default-base-resolution");
            } else {
                // The merge base of the explicit base and HEAD is
                // re-resolved on retry, so both live refs are named.
                reads.push("base-ref");
                reads.push("head-ref");
            }
            reads
        }
        InputSource::SuppliedDiff => vec!["diff-file-bytes"],
        // The candidate tree and `--candidate-base` are caller-named
        // revisions; a branch or `HEAD` can move before the retry.
        InputSource::GitCandidate => vec!["candidate-base-ref"],
    }
}

fn retry_note(self_: &TimeoutRefusalProjection) -> String {
    let mut note = match self_.requested.source {
        InputSource::Committed | InputSource::WorkingTree => {
            "the retry re-reads live refs and/or worktree bytes; it is not pinned to the timed-out run's snapshot".to_string()
        }
        InputSource::SuppliedDiff if is_stdin_diff(self_.diff_file.as_deref()) => {
            "stdin diff bytes are consumed and not retained; save the diff to a named file and pass --diff <file> to retry".to_string()
        }
        InputSource::SuppliedDiff => {
            "the retry re-reads the named diff file; edit the file in place to retry different input".to_string()
        }
        InputSource::GitCandidate => {
            "the retry re-resolves the named git revisions; a branch, tag or HEAD can move, so the retry may resolve a different input".to_string()
        }
    };
    if let Some(output_dir) = &self_.output_dir {
        // Custody requires a new directory, so the retry never repeats this
        // destination (#10796 review): the refused set occupies it.
        note.push_str(&format!(
            "; the refused output set occupies {}, so name a new --output-dir to produce a complete set",
            output_dir.to_string_lossy()
        ));
    }
    note
}

/// The bounded next budget: twice the expired budget, never "no limit".
fn next_budget_secs(expired: Duration) -> u64 {
    expired.as_secs().saturating_mul(2).max(1)
}

impl TimeoutRefusalProjection {
    /// The literal, shell-safe retry command rebuilt from the invocation
    /// authority that actually ran. Explicit source/base/scope/format choices
    /// are preserved, and the effective analysis settings ride the retry so
    /// it reproduces the requested analysis instead of silently falling back
    /// to the default profile (#10796 review): the effective `--mode`,
    /// `--no-unchanged-tests` when unchanged
    /// tests were excluded, and the explicit `--perl-facts` /
    /// `--suppression-policy` paths. Auto-selected sources keep their
    /// auto-selection instead of fabricating flags that would silently
    /// narrow or broaden the diff. (`ripr check` has no `--config` or
    /// `--lang` switch — config is discovered from the root and the language
    /// set comes from `ripr.toml` — so preserving `--root` retains the
    /// discovery anchor; `--git-timeout` is likewise not repeated, because it
    /// changes no finding and the retry re-resolves under the ambient
    /// default or inherited `RIPR_GIT_TIMEOUT`.) The root is the raw path —
    /// `display_path` is the check-JSON spelling and escapes `%`, which
    /// would name a different directory (#10796 review). An explicit
    /// `--output-dir` is never repeated: the refused set occupies that
    /// directory and custody rejects an existing destination, so the note
    /// names it instead.
    pub(crate) fn recovery_command(&self) -> String {
        let mut argv: Vec<String> = vec!["ripr".to_string(), "check".to_string()];
        argv.push(format!(
            "--root {}",
            crate::agent::loop_commands::shell_arg(&self.root.to_string_lossy(),)
        ));
        match self.requested.source {
            InputSource::SuppliedDiff => {
                if let Some(diff_file) = &self.diff_file {
                    argv.push(format!(
                        "--diff {}",
                        crate::agent::loop_commands::shell_arg(&diff_file.to_string_lossy())
                    ));
                }
            }
            InputSource::WorkingTree => {
                if self.requested.worktree_explicit {
                    argv.push("--worktree".to_string());
                }
                if let Some(base) = &self.base {
                    argv.push(format!(
                        "--base {}",
                        crate::agent::loop_commands::shell_arg(base)
                    ));
                }
            }
            InputSource::Committed => {
                if self.requested.committed_explicit {
                    argv.push("--committed".to_string());
                }
                if let Some(base) = &self.base {
                    argv.push(format!(
                        "--base {}",
                        crate::agent::loop_commands::shell_arg(base)
                    ));
                }
            }
            InputSource::GitCandidate => {
                if let Some(tree) = &self.requested.candidate_tree {
                    argv.push(format!(
                        "--candidate-tree {}",
                        crate::agent::loop_commands::shell_arg(tree)
                    ));
                }
                if let Some(base) = &self.requested.candidate_base {
                    argv.push(format!(
                        "--candidate-base {}",
                        crate::agent::loop_commands::shell_arg(base)
                    ));
                }
            }
        }
        for include in &self.scope_include {
            argv.push(format!(
                "--path {}",
                crate::agent::loop_commands::shell_arg(include)
            ));
        }
        for exclude in &self.scope_exclude {
            argv.push(format!(
                "--exclude {}",
                crate::agent::loop_commands::shell_arg(exclude)
            ));
        }
        // The analysis settings that change the finding set ride the retry;
        // without them a `--mode deep`/`--no-unchanged-tests` run would be
        // "retried" as a materially different analysis (#10796 review).
        // Draft must be explicit too: the original argv may have overridden
        // a different mode selected by repository configuration.
        argv.push(format!("--mode {}", self.analysis_mode));
        if !self.include_unchanged_tests {
            argv.push("--no-unchanged-tests".to_string());
        }
        if let Some(path) = &self.perl_facts_path {
            argv.push(format!(
                "--perl-facts {}",
                crate::agent::loop_commands::shell_arg(&path.to_string_lossy())
            ));
        }
        if let Some(path) = &self.suppression_policy {
            argv.push(format!(
                "--suppression-policy {}",
                crate::agent::loop_commands::shell_arg(&path.to_string_lossy())
            ));
        }
        if let Some(value) = &self.format_explicit {
            argv.push(format!(
                "--format {}",
                crate::agent::loop_commands::shell_arg(value)
            ));
        } else if self.json_output {
            argv.push("--json".to_string());
        }
        argv.push(format!(
            "--timeout {}",
            next_budget_secs(self.expired_budget)
        ));
        argv.join(" ")
    }

    /// The `input_context` object for the refusal envelope. Same-keys:
    /// `requested`, `resolved`, and `recovery` always appear; every resolved
    /// fact carries its own availability instead of being omitted. A fact's
    /// unavailability reason is owned by its producing stage: only a stage
    /// that completed before the deadline may say
    /// `not_computed_for_source` (#10796 review).
    pub(crate) fn input_context_value(&self) -> Value {
        let captured = self.published.as_ref();
        let facts = captured.map(|captured| &captured.facts);
        let mask = captured.map(|captured| &captured.post_deadline);
        let loader_published = captured.is_some_and(|captured| captured.loader_published);
        let intake_published = captured.is_some_and(|captured| captured.intake_published);
        let requested = json!({
            "root": crate::output::path::display_path(&self.root),
            "source": self.requested.source.as_str(),
            "base": self.base,
            "diff_file": self.diff_file.as_ref().map(|path| path.to_string_lossy()),
            "analysis_mode": self.analysis_mode,
            "scope": {
                "include": self.scope_include.clone(),
                "exclude": self.scope_exclude.clone(),
            },
        });
        let resolved = json!({
            "effective_base": fact(
                facts.and_then(|facts| facts.effective_base.as_deref()),
                loader_published,
                mask.is_some_and(|mask| mask.effective_base.is_some()),
                None,
            ),
            "base_commit": fact(
                facts.and_then(|facts| facts.resolved_base_commit.as_deref()),
                loader_published,
                mask.is_some_and(|mask| mask.resolved_base_commit.is_some()),
                None,
            ),
            "merge_base": fact(
                facts.and_then(|facts| facts.merge_base_origin.as_deref()),
                loader_published,
                mask.is_some_and(|mask| mask.merge_base_origin.is_some()),
                None,
            ),
            "scoped_changed_files": fact(
                facts.and_then(|facts| facts.scoped_changed_file_count),
                intake_published,
                mask.is_some_and(|mask| mask.scoped_changed_file_count.is_some()),
                Some("scoped-diff-intake"),
            ),
            "out_of_scope_files": fact(
                facts.and_then(|facts| facts.out_of_scope_file_count),
                intake_published,
                mask.is_some_and(|mask| mask.out_of_scope_file_count.is_some()),
                Some("scoped-diff-intake"),
            ),
        });
        let recovery = if is_stdin_diff(self.diff_file.as_deref()) {
            // A stdin diff cannot be replayed: the consumed bytes are gone,
            // so no literal command is offered (#10796 review). The bounded
            // budget still names the honest continuation.
            json!({
                "kind": "save_stdin_diff_to_named_file",
                "command": Value::Null,
                "budget_seconds": next_budget_secs(self.expired_budget),
                "rereads": ["none (stdin bytes are consumed and not retained)"],
                "note": retry_note(self),
            })
        } else {
            json!({
                "kind": "retry_with_larger_budget",
                "command": self.recovery_command(),
                "budget_seconds": next_budget_secs(self.expired_budget),
                "rereads": rereads(self),
                "note": retry_note(self),
            })
        };
        json!({
            "requested": requested,
            "resolved": resolved,
            "recovery": recovery,
        })
    }

    /// The bounded retry when the input can be replayed; a stdin diff's
    /// consumed bytes cannot, so it has none (#14452).
    pub(crate) fn replayable_recovery_command(&self) -> Option<String> {
        (!is_stdin_diff(self.diff_file.as_deref())).then(|| self.recovery_command())
    }

    /// Human-format rendering of the same projection, appended to the stderr
    /// refusal for native CLI consumers.
    pub(crate) fn human_recovery_text(&self) -> String {
        let mut lines = vec![format!(
            "ripr: requested input: source={} root={}",
            self.requested.source.as_str(),
            crate::output::path::display_path(&self.root),
        )];
        if let Some(base) = &self.base {
            lines.push(format!("ripr: requested base: {base}"));
        }
        match &self.published {
            Some(captured) => {
                let facts = &captured.facts;
                let mask = &captured.post_deadline;
                let mut resolved = Vec::new();
                if facts.effective_base.is_some() && mask.effective_base.is_none() {
                    resolved.push(format!("effective base {}", facts.effective_base.as_deref().unwrap_or_default()));
                }
                if facts.resolved_base_commit.is_some()
                    && mask.resolved_base_commit.is_none()
                {
                    resolved.push(format!(
                        "base commit {}",
                        facts.resolved_base_commit.as_deref().unwrap_or_default()
                    ));
                }
                if facts.merge_base_origin.is_some() && mask.merge_base_origin.is_none() {
                    resolved.push(format!(
                        "merge base {}",
                        facts.merge_base_origin.as_deref().unwrap_or_default()
                    ));
                }
                if facts.scoped_changed_file_count.is_some()
                    && mask.scoped_changed_file_count.is_none()
                {
                    let count = facts.scoped_changed_file_count.unwrap_or(0);
                    let out = facts.out_of_scope_file_count.unwrap_or(0);
                    resolved.push(format!(
                        "scoped changed files {count} ({out} out of scope)"
                    ));
                }
                if resolved.is_empty() {
                    lines.push(
                        "ripr: resolved before the deadline: none (no input producer had published)"
                            .to_string(),
                    );
                } else {
                    lines.push(format!(
                        "ripr: resolved before the deadline: {}",
                        resolved.join(", ")
                    ));
                }
                // Honesty: a producer that finished inside the cancel grace
                // published too late to be claimed as resolved context.
                let mut late = Vec::new();
                if mask.effective_base.is_some() {
                    late.push("effective base");
                }
                if mask.resolved_base_commit.is_some() {
                    late.push("base commit");
                }
                if mask.merge_base_origin.is_some() {
                    late.push("merge base");
                }
                if mask.scoped_changed_file_count.is_some() {
                    late.push("scoped intake counts");
                }
                if !late.is_empty() {
                    lines.push(format!(
                        "ripr: published after the deadline (not retained): {}",
                        late.join(", ")
                    ));
                }
            }
            None => lines.push(
                "ripr: resolved before the deadline: none (no input producer had published when the budget fired)"
                    .to_string(),
            ),
        }
        if is_stdin_diff(self.diff_file.as_deref()) {
            lines.push(
                "ripr: bounded retry: unavailable — stdin diff bytes are consumed and not retained"
                    .to_string(),
            );
        } else {
            lines.push(format!("ripr: bounded retry: {}", self.recovery_command()));
        }
        lines.push(format!("ripr: note: {}", retry_note(self)));
        lines.join("\n")
    }
}

thread_local! {
    static STASHED: std::cell::RefCell<Option<TimeoutRefusalProjection>> = const { std::cell::RefCell::new(None) };
}

/// Stash the projection for the refusal renderer on this thread. The CLI
/// calls this once when the budget fires; [`take_stashed`] consumes it, so a
/// stale projection can never leak into an unrelated refusal on this thread.
pub(crate) fn stash(projection: TimeoutRefusalProjection) {
    STASHED.with(|stashed| {
        stashed.replace(Some(projection));
    });
}

/// Consume the stashed projection, if any.
pub(crate) fn take_stashed() -> Option<TimeoutRefusalProjection> {
    STASHED.with(|stashed| stashed.take())
}

/// Drop any stashed projection (command start, so one CLI invocation cannot
/// inherit another's context).
pub(crate) fn clear_stashed() {
    STASHED.with(|stashed| {
        stashed.take();
    });
}

#[cfg(test)]
mod tests;
