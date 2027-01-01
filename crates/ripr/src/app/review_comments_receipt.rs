//! Application service for review-comments phase receipt lifecycle (#1712).
//!
//! Owns git identity resolution, reusable cache identity, phase transitions,
//! and atomic persistence. The CLI adapter delegates here; output keeps the
//! receipt DTO and JSON attachment only.

use crate::app::causal_projection::CausalDeltaSubject;
use crate::output::review_comments_receipt::{
    CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM, REVIEW_COMMENTS_RECEIPT_SCHEMA_VERSION,
    REVIEW_GUIDANCE_BUDGET_PARTIAL_LIMITATION_CATEGORY, REVIEW_GUIDANCE_BUDGET_PARTIAL_NON_CLAIM,
    REVIEW_GUIDANCE_INDEX_RECOMPUTE_LIMITATION_CATEGORY, REVIEW_GUIDANCE_INDEX_RECOMPUTE_NON_CLAIM,
    REVIEW_GUIDANCE_INDEX_RECOMPUTE_REPAIR_ROUTE, REVIEW_GUIDANCE_OVERSIZED_LIMITATION_CATEGORY,
    ReviewCommentsPhaseTiming, ReviewCommentsReceiptLimitation, ReviewCommentsRunReceipt,
    ReviewCommentsStepTiming, WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY,
    WORKTREE_DIFFERS_FROM_HEAD_NON_CLAIM, WORKTREE_HEAD_UNVERIFIED_LIMITATION_CATEGORY,
    WORKTREE_HEAD_UNVERIFIED_NON_CLAIM,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write as _;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Mutable review-comments run receipt with lifecycle orchestration.
pub(crate) struct ReviewCommentsReceiptRun {
    receipt: ReviewCommentsRunReceipt,
    phase_started: Instant,
    step_started: Option<Instant>,
    current_step: Option<String>,
    current_steps: Vec<ReviewCommentsStepTiming>,
    phase_open: bool,
    /// Shell-ready absolute `--root` for the timeout recovery command. The
    /// receipt's `root_identity` is a normalized identity, not a replayable
    /// argument, so the analyzed directory is kept separately.
    recovery_root: String,
    /// The commits `--base` and `--head` named when this run started, or
    /// `None` when either did not resolve (#18667).
    pinned_subject: Option<CausalDeltaSubject>,
    /// Whether the working-tree comparison ran and found the tracked files to
    /// be the `head_sha` commit. A run that ends without it offers no
    /// reusable identity (#19107).
    worktree_matched_head: bool,
}

impl Deref for ReviewCommentsReceiptRun {
    type Target = ReviewCommentsRunReceipt;
    fn deref(&self) -> &Self::Target {
        &self.receipt
    }
}

impl DerefMut for ReviewCommentsReceiptRun {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.receipt
    }
}

impl ReviewCommentsReceiptRun {
    pub(crate) fn new(
        root: &Path,
        base: &str,
        head: &str,
        timeout_ms: u64,
        expected_artifacts: &[String],
        revision_budget: Option<Duration>,
    ) -> Self {
        let root_identity = canonical_root_identity(root);
        // #4363 review: the two revision probes must not each block for the
        // fixed one-minute ceiling when the caller configured a shorter
        // review-comments budget — the CLI checks its `--timeout-ms`
        // deadline only after this constructor returns, so two probes at
        // the fixed ceiling could block 120s against a 1s budget. Each
        // probe is capped at the remaining budget (still bounded by the
        // fixed ceiling), and the remaining time is re-derived between the
        // two probes so the pair cannot outblock the caller's budget.
        let resolve_started = std::time::Instant::now();
        let remaining = |spent: std::time::Duration| match revision_budget {
            Some(budget) => {
                let remaining = budget.saturating_sub(spent);
                if remaining.is_zero() {
                    None
                } else {
                    Some(remaining.min(RECEIPT_REVISION_DEADLINE))
                }
            }
            None => Some(RECEIPT_REVISION_DEADLINE),
        };
        // #18667: these two probes are the run's only reading of `--base`
        // and `--head`. The diff, the selection and the canonical-delta
        // binding use the commits they return, so a ref that moves during
        // the run cannot give one stage a different commit from another.
        let base_commit = resolve_revision(root, base, remaining(resolve_started.elapsed()));
        let head_commit = resolve_revision(root, head, remaining(resolve_started.elapsed()));
        let pinned_subject = match (&base_commit, &head_commit) {
            (Some(base), Some(head)) => {
                Some(CausalDeltaSubject::new(head.clone(), Some(base.clone())))
            }
            _ => None,
        };
        let base_sha = base_commit.unwrap_or_else(|| base.to_string());
        let head_sha = head_commit.unwrap_or_else(|| head.to_string());
        let reusable_cache_identity = Some(reusable_cache_identity(
            &root_identity,
            &base_sha,
            &head_sha,
        ));
        let recovery_root = crate::agent::loop_commands::shell_arg(
            &crate::agent::loop_commands::bound_root(&root.display().to_string()),
        );
        Self {
            // The phase clock starts with the revision probes, which spend
            // the same budget the timeout receipt reports (#13992 review).
            phase_started: resolve_started,
            step_started: None,
            current_step: None,
            current_steps: Vec::new(),
            phase_open: true,
            recovery_root,
            pinned_subject,
            worktree_matched_head: false,
            receipt: ReviewCommentsRunReceipt {
                schema_version: REVIEW_COMMENTS_RECEIPT_SCHEMA_VERSION,
                status: "in_progress",
                root_identity,
                base_sha,
                head_sha,
                analyzer_version: Some(crate::build_identity::cache_identity().to_string()),
                configured_timeout_ms: timeout_ms,
                last_completed_phase: None,
                active_phase: Some("input_validation".to_string()),
                active_step: None,
                canonical_analysis_evaluated_seams: None,
                phase_timings: Vec::new(),
                phase_timings_measured_through_unix_ms: None,
                completed_artifacts: Vec::new(),
                missing_artifacts: expected_artifacts.to_vec(),
                reusable_cache_identity,
                limitations: Vec::new(),
                non_claims: vec![
                    "static review guidance is advisory evidence only".to_string(),
                    "no complete route inventory is claimed until status is complete".to_string(),
                ],
                atomic_write_status: "not_written",
            },
        }
    }

    /// The base and head every later stage of this run reads (#18667): the
    /// commits resolved at admission when both resolved, otherwise the
    /// revisions as the caller gave them, so an unresolved revision is still
    /// refused by the diff loader under its own name.
    pub(crate) fn pinned_range(&self, base: &str, head: &str) -> (String, String) {
        match self.pinned_subject {
            Some(_) => (self.receipt.base_sha.clone(), self.receipt.head_sha.clone()),
            None => (base.to_string(), head.to_string()),
        }
    }

    /// The commits a workspace canonical delta must record to describe this
    /// run. `None` when either revision did not resolve, so no delta is
    /// applied to a run whose commits are unknown.
    pub(crate) fn causal_subject(&self) -> Option<&CausalDeltaSubject> {
        self.pinned_subject.as_ref()
    }

    fn close_step(&mut self, completed: bool) {
        // Timing tracks the step internally so terminal receipts keep naming
        // the active pass in `active_step` (its pre-existing contract).
        let Some(step) = self.current_step.take() else {
            self.step_started = None;
            return;
        };
        let elapsed_ms = self.step_started.take().map(elapsed_ms).unwrap_or(0);
        self.current_steps.push(ReviewCommentsStepTiming {
            step,
            elapsed_ms,
            completed,
        });
    }

    fn close_phase(&mut self, phase: &str, completed: bool) {
        if !self.phase_open {
            return;
        }
        self.close_step(completed);
        self.receipt.phase_timings.push(ReviewCommentsPhaseTiming {
            phase: phase.to_string(),
            elapsed_ms: elapsed_ms(self.phase_started),
            completed,
            steps: std::mem::take(&mut self.current_steps),
        });
        self.phase_started = Instant::now();
        self.phase_open = completed;
    }

    pub(crate) fn phase(&mut self, completed: &str, active: &str) {
        self.close_phase(completed, true);
        self.phase_open = true;
        self.receipt.last_completed_phase = Some(completed.to_string());
        self.receipt.active_phase = Some(active.to_string());
        self.receipt.active_step = None;
        self.receipt.canonical_analysis_evaluated_seams = None;
    }

    /// Records how many seams `canonical_analysis` had classified when the
    /// budget stopped it. Cleared by the next phase transition.
    pub(crate) fn canonical_analysis_progress(&mut self, evaluated_seams: usize) {
        self.receipt.canonical_analysis_evaluated_seams = Some(evaluated_seams);
    }

    /// Names the pass now running inside the active phase.
    pub(crate) fn step(&mut self, active_step: &str) {
        self.close_step(true);
        self.receipt.active_step = Some(active_step.to_string());
        self.current_step = Some(active_step.to_string());
        self.step_started = Some(Instant::now());
    }

    pub(crate) fn complete(&mut self, artifacts: &[String]) {
        let active_phase = self
            .receipt
            .active_phase
            .clone()
            .unwrap_or_else(|| "artifact_io".to_string());
        self.close_phase(&active_phase, true);
        self.receipt.status = "complete";
        self.receipt.last_completed_phase = Some("artifact_io".to_string());
        self.receipt.active_phase = None;
        self.receipt.active_step = None;
        self.receipt.canonical_analysis_evaluated_seams = None;
        self.receipt.completed_artifacts = artifacts.to_vec();
        self.receipt.missing_artifacts.clear();
    }

    /// The repair route a timeout in `active_phase` records, shared by the
    /// receipt limitation and the CLI error so the two cannot drift.
    ///
    /// A `canonical_analysis` timeout names the two routes that avoid paying
    /// for the same phase again (#12940): `ripr check` on the same base, which
    /// runs canonical analysis without the review-guidance second stage, and a
    /// narrower diff. The check command pins the analyzed root (a member-scoped
    /// run must not widen to the enclosing workspace) and `--committed` (a
    /// dirty head checkout must not change the reviewed range). A larger
    /// timeout stays listed last because the phase restarts from the
    /// beginning ([`CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM`]).
    /// No claim is made that `ripr check` finishes inside the same budget.
    pub(crate) fn timeout_repair_route(&self, active_phase: &str) -> String {
        if active_phase == "canonical_analysis" {
            format!(
                "run `ripr check --root {root} --base {base} --committed --json` at the head \
                 checkout ({head}) for findings without review guidance, or narrow \
                 --base/--head to a smaller diff; a larger --timeout-ms restarts \
                 canonical_analysis from the beginning",
                root = self.recovery_root,
                base = crate::agent::loop_commands::shell_arg(&self.receipt.base_sha),
                head = self.receipt.head_sha,
            )
        } else {
            "rerun review-comments with a larger configured timeout".to_string()
        }
    }

    pub fn limited_timeout(&mut self, active_phase: &str) {
        self.close_phase(active_phase, false);
        self.withdraw_unconfirmed_identity();
        let repair_route = self.timeout_repair_route(active_phase);
        self.receipt.status = "limited_timeout";
        self.receipt.active_phase = Some(active_phase.to_string());
        self.receipt
            .limitations
            .push(ReviewCommentsReceiptLimitation {
                category: "analysis_timeout".to_string(),
                repair_route,
            });
        self.terminalize_non_claims();
        if active_phase == "canonical_analysis" {
            // Persisted reuse covers completed phases only, and this one did
            // not complete. Say so, so a retry is not expected to resume.
            self.receipt
                .non_claims
                .push(CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM.to_string());
        }
    }

    /// The review-guidance second stage stopped at its sub-budget (#12940)
    /// with `pending` seams unevaluated. The run still completes and writes
    /// its artifacts; the limitation names the routes that evaluate the rest.
    pub(crate) fn guidance_budget_partial(&mut self, pending: usize) {
        self.receipt
            .limitations
            .push(ReviewCommentsReceiptLimitation {
                category: REVIEW_GUIDANCE_BUDGET_PARTIAL_LIMITATION_CATEGORY.to_string(),
                repair_route: format!(
                    "{pending} related-test and same-file seams were not evaluated; {}",
                    self.timeout_repair_route("canonical_analysis")
                ),
            });
        self.receipt
            .non_claims
            .push(REVIEW_GUIDANCE_BUDGET_PARTIAL_NON_CLAIM.to_string());
    }

    /// The repair both worktree limitations name: make the files on disk the
    /// head commit, then rerun. Shared with the guidance warning.
    pub(crate) fn worktree_head_repair_route(&self) -> String {
        format!(
            "check out {head} with no uncommitted changes to tracked files (commit or stash \
             them first), then rerun review-comments; or run `ripr check --root {root}` for \
             findings on the working tree as it is",
            head = self.receipt.head_sha,
            root = self.recovery_root,
        )
    }

    /// The working-tree comparison ran and the tracked files are the
    /// `head_sha` commit, so a later failure or timeout keeps the identity.
    pub(crate) fn worktree_matches_head(&mut self) {
        self.worktree_matched_head = true;
    }

    /// A run that stops before the comparison found a match has not shown
    /// that the files it read are `head_sha`, so its terminal receipt offers
    /// no identity to reuse (#19107). Readers take a `null` identity with no
    /// worktree limitation as not confirmed
    /// ([`crate::output::review_comments_receipt::HeadUnbound`]).
    fn withdraw_unconfirmed_identity(&mut self) {
        if !self.worktree_matched_head {
            self.receipt.reusable_cache_identity = None;
        }
    }

    /// The tracked files this run reads are not the `head_sha` commit
    /// (#19023). The run continues, because guidance for a tree with
    /// uncommitted work is still useful, but it no longer offers an identity
    /// to reuse and says what it is not bound to. Idempotent.
    pub(crate) fn worktree_differs_from_head(&mut self) {
        self.unbind_from_head(
            WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY,
            self.worktree_head_repair_route(),
            WORKTREE_DIFFERS_FROM_HEAD_NON_CLAIM,
        );
    }

    /// The tracked files are the `head_sha` commit, but untracked or gitignored
    /// source files sit beside them and are read as evidence (#20354).
    /// Recorded under the same category as a tracked difference, so every
    /// reader of that category (the gate among them) acts on it; only the
    /// repair differs. Idempotent.
    pub(crate) fn worktree_has_untracked_evidence(&mut self, named: &str) {
        self.unbind_from_head(
            WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY,
            self.untracked_evidence_repair_route(named),
            WORKTREE_DIFFERS_FROM_HEAD_NON_CLAIM,
        );
    }

    /// The repair for untracked evidence files. Shared with the guidance
    /// warning.
    pub(crate) fn untracked_evidence_repair_route(&self, named: &str) -> String {
        format!(
            "commit the untracked files ({named}) and rerun review-comments with that commit \
             as --head, or move them out of the checkout and rerun (a .gitignore entry does \
             not stop them being read); or run `ripr check --root {root}` for findings on the working tree as it is",
            root = self.recovery_root,
        )
    }

    /// The comparison with `head_sha` did not answer (#19023). Recorded like
    /// a difference: an unanswered probe is never read as a match.
    pub(crate) fn worktree_head_unverified(&mut self, reason: &str) {
        self.unbind_from_head(
            WORKTREE_HEAD_UNVERIFIED_LIMITATION_CATEGORY,
            format!(
                "the working tree could not be compared with head_sha ({reason}); {}",
                self.worktree_head_repair_route()
            ),
            WORKTREE_HEAD_UNVERIFIED_NON_CLAIM,
        );
    }

    fn unbind_from_head(&mut self, category: &str, repair_route: String, non_claim: &str) {
        self.worktree_matched_head = false;
        self.receipt.reusable_cache_identity = None;
        if !self
            .receipt
            .limitations
            .iter()
            .any(|limitation| limitation.category == category)
        {
            self.receipt
                .limitations
                .push(ReviewCommentsReceiptLimitation {
                    category: category.to_string(),
                    repair_route,
                });
        }
        if !self
            .receipt
            .non_claims
            .iter()
            .any(|claim| claim == non_claim)
        {
            self.receipt.non_claims.push(non_claim.to_string());
        }
    }

    pub fn failed(&mut self, active_phase: &str, category: &str, error: &str) {
        self.close_phase(active_phase, false);
        self.withdraw_unconfirmed_identity();
        self.receipt.status = "failed";
        self.receipt.active_phase = Some(active_phase.to_string());
        let repair_route = if error.trim().is_empty() {
            "unknown analysis failure".to_string()
        } else {
            error.to_string()
        };
        self.receipt
            .limitations
            .push(ReviewCommentsReceiptLimitation {
                category: category.to_string(),
                repair_route,
            });
        self.terminalize_non_claims();
    }

    /// Typed state for a dispatch refused at the guidance-payload memory
    /// ceiling (#4388). The run is not truncated and does not build either
    /// source index after refusal; diff capture precedes this admission.
    /// The named limitation lets a consumer classify incomplete guidance. Status stays `failed` (the receipt
    /// vocabulary has no third terminal failure kind), and the limitation
    /// category carries the classification.
    /// Records that guidance took the compatibility recompute route because no
    /// valid prepared workspace handoff was available (#4692).
    pub fn index_recompute_compatibility(&mut self, reason: &'static str) {
        self.receipt
            .limitations
            .push(ReviewCommentsReceiptLimitation {
                category: REVIEW_GUIDANCE_INDEX_RECOMPUTE_LIMITATION_CATEGORY.to_string(),
                repair_route: format!("{REVIEW_GUIDANCE_INDEX_RECOMPUTE_REPAIR_ROUTE}: {reason}"),
            });
        if !self
            .receipt
            .non_claims
            .iter()
            .any(|claim| claim == REVIEW_GUIDANCE_INDEX_RECOMPUTE_NON_CLAIM)
        {
            self.receipt
                .non_claims
                .push(REVIEW_GUIDANCE_INDEX_RECOMPUTE_NON_CLAIM.to_string());
        }
    }

    pub fn oversized(&mut self, active_phase: &str, error: &str) {
        self.close_phase(active_phase, false);
        self.withdraw_unconfirmed_identity();
        self.receipt.status = "failed";
        self.receipt.active_phase = Some(active_phase.to_string());
        let repair_route = if error.trim().is_empty() {
            "raise the review-guidance ceiling environment variables".to_string()
        } else {
            error.to_string()
        };
        self.receipt
            .limitations
            .push(ReviewCommentsReceiptLimitation {
                category: REVIEW_GUIDANCE_OVERSIZED_LIMITATION_CATEGORY.to_string(),
                repair_route,
            });
        self.terminalize_non_claims();
    }

    fn terminalize_non_claims(&mut self) {
        self.receipt.non_claims.retain(|claim| {
            claim != "no complete route inventory is claimed until status is complete"
        });
        self.receipt
            .non_claims
            .push("no complete route inventory".to_string());
        self.receipt.non_claims.push("no all-clear".to_string());
    }

    /// The receipt as written now. An `in_progress` checkpoint also carries
    /// the open phase and step as `completed: false` rows measured through
    /// this instant (#1604 review): a producer terminated before its cooperative
    /// timeout handler runs never reaches `close_phase`, so without them the
    /// last sidecar could not say where the remaining budget went.
    fn checkpoint(&self) -> ReviewCommentsRunReceipt {
        let mut snapshot = self.receipt.clone();
        if snapshot.status != "in_progress" || !self.phase_open {
            return snapshot;
        }
        let Some(phase) = snapshot.active_phase.clone() else {
            return snapshot;
        };
        let mut steps = self.current_steps.clone();
        if let (Some(step), Some(started)) = (&self.current_step, self.step_started) {
            steps.push(ReviewCommentsStepTiming {
                step: step.clone(),
                elapsed_ms: elapsed_ms(started),
                completed: false,
            });
        }
        snapshot.phase_timings.push(ReviewCommentsPhaseTiming {
            phase,
            elapsed_ms: elapsed_ms(self.phase_started),
            completed: false,
            steps,
        });
        snapshot.phase_timings_measured_through_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX));
        snapshot
    }

    pub(crate) fn write_atomic(&mut self, path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .map_err(|err| format!("create receipt parent {} failed: {err}; check that the path exists and is writable, then rerun", parent.display()))?;
        crate::output::file_write::validate_destination(path)
            .map_err(|err| format!("review-comments receipt output refused: {err}; check that the path exists and is writable, then rerun"))?;

        let temp_path = atomic_temp_path(path);
        let mut committed = self.checkpoint();
        committed.atomic_write_status = "committed";
        let json = serde_json::to_vec_pretty(&committed)
            .map_err(|err| format!("serialize review-comments receipt failed: {err}; this is a ripr bug, report it with the command you ran"))?;
        // Acquisition failure never removes a path we did not create.
        let mut temp = crate::output::file_write::create_exclusive(&temp_path)
            .map_err(|err| format!("create review-comments receipt output temp {} failed: {err}; check the output directory is writable, and remove that temp file only after confirming no ripr process is writing it, then rerun", temp_path.display()))?;
        if let Err(err) = temp.write_all(&json) {
            drop(temp);
            let _ = fs::remove_file(&temp_path);
            return Err(format!(
                "write review-comments receipt output temp failed: {err}; check that the path exists and is writable, then rerun"
            ));
        }
        drop(temp);
        if let Err(err) = crate::atomic_file::replace_retry::rename_replacing(&temp_path, path) {
            if err.kind() != std::io::ErrorKind::AlreadyExists {
                let err = crate::atomic_file::replace_retry::with_holder_hint(path, err);
                let _ = fs::remove_file(&temp_path);
                return Err(format!(
                    "publish review-comments receipt failed: {err}; check that the path exists and is writable, then rerun"
                ));
            }
            crate::output::file_write::validate_destination(path).map_err(|error| {
                let _ = fs::remove_file(&temp_path);
                format!("review-comments receipt output refused: {error}; check the destination is a regular file or absent, then rerun")
            })?;
            fs::remove_file(path).map_err(|remove_err| {
                let _ = fs::remove_file(&temp_path);
                format!("replace review-comments receipt failed: {remove_err}; check the parent directory and destination file are writable, then rerun")
            })?;
            crate::atomic_file::replace_retry::rename_replacing(&temp_path, path).map_err(|rename_err| {
                let rename_err = crate::atomic_file::replace_retry::with_holder_hint(path, rename_err);
                let _ = fs::remove_file(&temp_path);
                format!("publish review-comments receipt failed: {rename_err}; check the parent directory and destination file are writable, then rerun")
            })?;
        }
        self.receipt.atomic_write_status = "committed";
        Ok(())
    }

    pub(crate) fn path_for_output(output: &Path) -> PathBuf {
        output.with_file_name("run-receipt.json")
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn canonical_root_identity(root: &Path) -> String {
    let normalized = root
        .canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/");
    normalized
        .strip_prefix("//?/")
        .unwrap_or(&normalized)
        .to_string()
}

pub(crate) fn reusable_cache_identity(root: &str, base: &str, head: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"ripr-review-comments\0");
    hasher.update(root.as_bytes());
    hasher.update([0]);
    hasher.update(base.as_bytes());
    hasher.update([0]);
    hasher.update(head.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

/// Cooperative ceiling for each receipt revision probe (#2303, #4363). The
/// caller's remaining `--timeout-ms` budget further caps it (#4363 review).
const RECEIPT_REVISION_DEADLINE: Duration = Duration::from_mins(1);

/// Cooperative deadline for receipt revision resolution (#2303, #4363). The
/// receipt flow must not block past the deadline on a hung git; an unresolved
/// revision degrades to the raw revision string exactly as any other
/// `rev-parse` failure always has. The caller's remaining `--timeout-ms`
/// budget further caps each probe (#4363 review); `None` means the budget is
/// exhausted or the caller declared none, and the probe is skipped entirely.
/// The commit `revision` names now, or `None` when it does not resolve or the
/// probe had no budget left.
fn resolve_revision(root: &Path, revision: &str, deadline: Option<Duration>) -> Option<String> {
    let object = format!("{revision}^{{commit}}");
    // `current_dir(root)` in the shared helper is equivalent to the previous
    // `git -C root` form for every root git could resolve; a missing root now
    // fails the spawn instead of exiting non-zero, which lands in the same
    // silent fallback.
    let output = match deadline {
        Some(deadline) => crate::git::run_git_output_with_deadline(
            root,
            &["rev-parse", "--verify", &object],
            Some(deadline),
        ),
        None => Err("revision resolution budget exhausted (not spawned)".into()),
    };
    output
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn atomic_temp_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "receipt.json".to_string());
    path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()))
}

#[cfg(test)]
mod tests;
