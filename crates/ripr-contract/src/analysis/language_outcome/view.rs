//! One shared mixed-language completeness view (#6475, parent #5546).
//!
//! A read-only projection of the sealed `LanguageAggregate`. Surfaces (human,
//! JSON, gate inputs, editor and agent status) must say the same thing about
//! each language, so the per-language row, how that row is disclosed, and the
//! public `LanguageRun` compatibility projection are derived here once, from
//! the children alone. The view never strengthens a child, changes an
//! identity, status, count or limitation, or decides gate policy; renderers
//! may budget detail but cannot change what a row says.
//!
//! This first slice adds the owner and the agreement checks. Moving each
//! surface onto the view directly is tracked on #6475.

use super::{
    DiffCompleteness, LanguageAggregate, LanguageAnalysisOutcomeV1, LanguageOutcomeStatus,
    OutcomeMode,
};
use crate::analysis::language_run::LanguageRun;

/// Where a row must be visible on the existing public surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageDisclosure {
    /// Evidenced or nothing in scope: no public row is expected.
    Silent,
    /// A non-success `language_runs[]` row with this status string.
    PublicRun(&'static str),
    /// A top-level typed `AnalysisOutcome` limitation, not a `language_runs[]`
    /// row (changed source with no ripr adapter).
    TypedLimitation,
    /// Recorded in the aggregate and the preview advisory only (#6468
    /// aggregate-only disposition); no run row or typed limitation exists.
    AdvisoryOnly,
}

/// One language's evidenced status and required public disclosure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageCompletenessRow {
    /// The canonical language label, including JavaScript separately.
    pub label: String,
    /// The exact status retained for this language.
    pub status: LanguageOutcomeStatus,
    /// The number of findings carried by the outcome.
    pub findings: usize,
    /// The child outcome's disclosed limitations.
    pub limitations: Vec<String>,
    /// Where this row must appear on the existing public surfaces.
    pub disclosure: LanguageDisclosure,
}

impl LanguageCompletenessRow {
    /// Project one producer-owned language outcome.
    pub fn from_outcome(mode: OutcomeMode, child: &LanguageAnalysisOutcomeV1) -> Self {
        Self {
            label: child.language.clone(),
            status: child.status,
            findings: child.finding_count(),
            limitations: child.limitations.clone(),
            disclosure: LanguageDisclosure::of(mode, child.status),
        }
    }

    /// The public per-language wire row shared with diff review guidance.
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::json!({
            "language": self.label,
            "status": self.status.as_str(),
            "findings": self.findings,
            "limitations": self.limitations,
            "disclosure": self.disclosure.wire(),
        })
    }
}

impl LanguageDisclosure {
    /// How a child with this status is disclosed in this mode. A diff-mode
    /// `partial` comes from an adapter that returned `Ok` with kept
    /// limitations: the diff pipeline reports it through the typed
    /// `AnalysisOutcome` limitations and no `language_runs[]` row, while repo
    /// mode records a `partial` run row. (A diff-mode `Err` is never
    /// `partial`; it maps to `failed`.)
    pub const fn of(mode: OutcomeMode, status: LanguageOutcomeStatus) -> Self {
        match status {
            LanguageOutcomeStatus::Complete
            | LanguageOutcomeStatus::CompleteZero
            | LanguageOutcomeStatus::NoCurrentScope => Self::Silent,
            LanguageOutcomeStatus::Partial => match mode {
                OutcomeMode::Diff => Self::TypedLimitation,
                OutcomeMode::Repo => Self::PublicRun("partial"),
            },
            LanguageOutcomeStatus::Unavailable => Self::PublicRun("unavailable"),
            LanguageOutcomeStatus::Invalid => Self::PublicRun("invalid"),
            LanguageOutcomeStatus::Failed => Self::PublicRun("failed"),
            LanguageOutcomeStatus::Unsupported => Self::TypedLimitation,
            LanguageOutcomeStatus::NotSelected => Self::AdvisoryOnly,
        }
    }
}

/// The shared projection of a sealed aggregate for all public surfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageCompletenessView {
    /// The aggregate's analysis mode.
    pub mode: OutcomeMode,
    /// Completeness derived from the recorded children.
    pub completeness: DiffCompleteness,
    /// One row per canonical language label, in label order.
    pub rows: Vec<LanguageCompletenessRow>,
    /// The sum of finding counts retained in the rows.
    pub total_findings: usize,
    /// The public `language_runs` compatibility projection of every row, in
    /// label order. Owned here so a surface cannot invent its own.
    pub public_runs: Vec<LanguageRun>,
}

impl LanguageDisclosure {
    /// Stable wire label of how the row is disclosed on the public surfaces.
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Silent => "silent",
            Self::PublicRun(_) => "language_run",
            Self::TypedLimitation => "typed_limitation",
            Self::AdvisoryOnly => "advisory_only",
        }
    }
}

impl LanguageCompletenessView {
    /// The additive `check --json` `language_completeness` projection (#11272).
    /// A pure read of the rows already held here: it never strengthens a
    /// child, so `complete_zero` (an adapter ran and found nothing) stays
    /// distinguishable from `not_selected`/`unavailable`, which an empty
    /// `findings` array alone cannot say.
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::json!({
            "schema_version": "language_completeness.v1",
            "mode": self.mode.as_str(),
            "completeness": self.completeness.as_str(),
            "total_findings": self.total_findings,
            "languages": self.rows.iter().map(LanguageCompletenessRow::to_json_value).collect::<Vec<_>>(),
        })
    }

    /// Project the aggregate's ordered facts without strengthening any child.
    pub fn from_aggregate(aggregate: &LanguageAggregate) -> Self {
        let rows: Vec<LanguageCompletenessRow> = aggregate
            .outcomes
            .values()
            .map(|child| LanguageCompletenessRow::from_outcome(aggregate.mode, child))
            .collect();
        Self {
            mode: aggregate.mode,
            completeness: aggregate.completeness(),
            total_findings: rows.iter().map(|row| row.findings).sum(),
            public_runs: aggregate
                .outcomes
                .values()
                .filter(|child| {
                    matches!(
                        LanguageDisclosure::of(aggregate.mode, child.status),
                        LanguageDisclosure::PublicRun(_)
                    )
                })
                .filter_map(|child| child.compat_run())
                .collect(),
            rows,
        }
    }

    /// Rows a surface must not drop, as `(label, disclosure)`.
    pub fn disclosed(&self) -> Vec<(&str, LanguageDisclosure)> {
        self.rows
            .iter()
            .map(|row| (row.label.as_str(), row.disclosure))
            .filter(|(_, disclosure)| *disclosure != LanguageDisclosure::Silent)
            .collect()
    }

    /// Checks the public `language_runs` against the view: a row that must be
    /// a public run is present with its status (a degradation is never
    /// hidden), and no run names a language the aggregate does not hold. An
    /// out-of-scope optional adapter failure may keep a public run over a
    /// `no_current_scope` row, so extra runs of known labels are allowed.
    pub fn reconcile_public_runs(&self, runs: &[LanguageRun]) -> Result<(), String> {
        for (label, disclosure) in self.disclosed() {
            if let LanguageDisclosure::PublicRun(status) = disclosure
                && !runs
                    .iter()
                    .any(|run| run.language == label && run.status.as_str() == status)
            {
                return Err(format!(
                    "language view: {label} is {status} but has no public language_runs row; report this as a ripr bug with the command and workspace shape"
                ));
            }
        }
        if let Some(run) = runs
            .iter()
            .find(|run| !self.rows.iter().any(|row| row.label == run.language))
        {
            return Err(format!(
                "language view: public language_runs row {} has no aggregate child; report this as a ripr bug with the command and workspace shape",
                run.language
            ));
        }
        Ok(())
    }
}
