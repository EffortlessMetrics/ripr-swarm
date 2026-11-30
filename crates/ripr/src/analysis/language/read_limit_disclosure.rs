//! Bounded disclosure for capped-read refusals (#5022).
//!
//! The workspace read budgets cap *work*; the disclosure of that bounded
//! state must stay bounded too. The TypeScript and Python preview adapters
//! each collect one refusal record per file the read caps reject — up to the
//! workspace file-count cap (20,000 TypeScript files) per run — and the
//! adapters used to turn every record into its own `AnalysisLimitation`,
//! letting one correctly-capped monorepo emit tens of thousands of
//! limitation objects that dwarf the actual findings.
//!
//! [`bounded_read_limit_limitations`] folds a refusal list into a bounded,
//! deterministic disclosure: a stable-sorted sample of named paths plus, when
//! the sample overflows, one summary entry carrying the true refused count
//! and stating why the full per-file list is not materialized in output.
//! Fail-closed behavior is unchanged — every refused file is still refused;
//! only the disclosure is sampled.

use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};

/// Hard bound on per-file read-limit limitation entries one adapter discloses
/// per run. A named constant, not an env knob: the disclosure must stay
/// bounded in precisely the large-workspace case the read caps exist for
/// (#5022), and an operator-tunable disclosure cap would recreate the
/// unbounded-output problem under a different default.
pub(crate) const MAX_READ_LIMIT_SAMPLE_PATHS: usize = 8;

/// Fold capped-read refusals into a bounded limitation disclosure.
///
/// - `adapter` names the producing adapter in the summary detail (for example
///   `typescript` or `python`), so JSON/SARIF consumers can key on a stable
///   machine-readable prefix.
/// - `refusals` carries one `(normalized path, refusal reason)` pair per
///   refused file, in any order.
/// - `recovery_detail` is the shared recovery text naming the env knobs that
///   raise the read caps.
///
/// The returned vector holds at most `MAX_READ_LIMIT_SAMPLE_PATHS` per-file
/// entries — the first entries after a stable sort by path, so repeated runs
/// over the same workspace emit byte-stable output regardless of
/// directory-enumeration order — plus one summary entry when the refusal
/// list overflows the sample. The summary entry's `affected_items` is the
/// true refused count; its detail names the sample bound and states that the
/// full per-file list is not materialized in output (the refusals live only
/// in memory for the run; output is the only durable record).
pub(crate) fn bounded_read_limit_limitations(
    adapter: &str,
    mut refusals: Vec<(String, String)>,
    recovery_detail: &str,
) -> Result<Vec<AnalysisLimitation>, String> {
    refusals.sort_by(|left, right| left.0.cmp(&right.0));
    let total = refusals.len();
    let recovery =
        |detail: &str| AnalysisRecovery::new(AnalysisRecoveryKind::IncreaseConfiguredLimit, detail);
    let mut limitations = Vec::new();
    for (path, reason) in refusals.iter().take(MAX_READ_LIMIT_SAMPLE_PATHS) {
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::LanguageAdapter,
                recovery(recovery_detail)?,
            )
            .with_path(path)?
            .with_affected_items(1)?
            .with_detail(reason.clone())?,
        );
    }
    if total > MAX_READ_LIMIT_SAMPLE_PATHS {
        let remainder = total - MAX_READ_LIMIT_SAMPLE_PATHS;
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::LanguageAdapter,
                recovery(recovery_detail)?,
            )
            .with_affected_items(
                u64::try_from(total)
                    .map_err(|err| format!("read-limit refusal count overflows u64: {err}"))?,
            )?
            .with_detail(format!(
                "{adapter}_read_limit_sampled: {total} workspace file(s) refused by read caps; \
                 the first {MAX_READ_LIMIT_SAMPLE_PATHS} sample paths (sorted) are listed above; \
                 {remainder} further refused path(s) are not listed individually and the full \
                 per-file list is not materialized in output (bounded disclosure cap of \
                 {MAX_READ_LIMIT_SAMPLE_PATHS}); raise the read caps to analyze the refused files"
            ))?,
        );
    }
    Ok(limitations)
}

#[cfg(test)]
mod tests;
