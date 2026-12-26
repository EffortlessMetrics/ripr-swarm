use crate::app::{CheckOutput, Mode};
use crate::domain::{ExposureClass, LanguageId};
use crate::output::python_repair_card::{PythonRepairCard, python_repair_card};
use std::path::{Path, PathBuf};

pub(crate) const PILOT_SUMMARY_SCHEMA_VERSION: &str = "0.4";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PilotArtifacts {
    pub(crate) repo_exposure_json: PathBuf,
    pub(crate) repo_exposure_md: PathBuf,
    pub(crate) agent_seam_packets_json: PathBuf,
    pub(crate) pilot_summary_json: PathBuf,
    pub(crate) pilot_summary_md: PathBuf,
}

impl PilotArtifacts {
    /// Files a timeout run does not rewrite. A prior complete run may have
    /// left them in the same packet directory (#7425).
    pub(crate) fn unwritten_timeout_siblings(&self) -> [&Path; 3] {
        [
            self.repo_exposure_json.as_path(),
            self.repo_exposure_md.as_path(),
            self.agent_seam_packets_json.as_path(),
        ]
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PilotSummaryContext<'a> {
    pub(crate) root: &'a Path,
    pub(crate) mode: &'a Mode,
    pub(crate) config_path: Option<&'a Path>,
    /// The configuration this run loaded, read for the agent-result policy that
    /// the repair start itself enforces (#18941): a class or file the
    /// configuration turns off for agent results gets no offered repair start.
    /// `None` when no configuration was loaded; the policy is then not
    /// consulted.
    pub(crate) config: Option<&'a crate::config::RiprConfig>,
    pub(crate) max_seams: usize,
    pub(crate) timeout_ms: u64,
    /// Automatic deadline extension granted when `--timeout-ms` was omitted
    /// (#2424). Zero when the budget was a hard limit or the run finished
    /// before the first deadline.
    pub(crate) timeout_extension_ms: u64,
    pub(crate) artifacts: &'a PilotArtifacts,
    pub(crate) python_first_use: Option<&'a PilotPythonFirstUse>,
    /// Routes for languages pilot's Rust seam scan does not rank. `None` when
    /// they were not collected (the timeout summary).
    pub(crate) language_routes: Option<&'a super::PilotLanguageRoutes>,
    /// The current change (see `PilotCurrentChange`). `None` when it was not
    /// collected (the timeout summary).
    pub(crate) current_change: Option<&'a super::PilotCurrentChange>,
    /// Set when a seam limit (pilot budget or inventory limit) cut the
    /// classified seams before ranking, so counts over them are lower bounds.
    pub(crate) seam_limit: Option<&'a crate::analysis::SeamLimitInfo>,
    /// Set when the repo-exposure byte budget cut `repo-exposure.json`'s
    /// `seams[]` (#12108). The file then carries fewer seams than ranked here.
    pub(crate) repo_exposure_byte_bound:
        Option<&'a crate::output::repo_exposure::RepoExposureByteBound>,
    /// The inventory's seam-evidence pass failed (#13340): one pass-wide
    /// `producer_failure` limitation, so every classified seam is an opaque
    /// stand-in. Empty for a healthy run, which keeps the summary
    /// byte-identical. Distinct from `current_change`'s own supplement pass.
    pub(crate) inventory_evidence_limitations: &'a [crate::analysis_outcome::AnalysisLimitation],
    /// The `--base` the user gave pilot (#17423). Commands pilot prints for
    /// a rerun or a follow-up check carry it, so they read the same range.
    /// `None` when pilot chose the base itself.
    pub(crate) requested_base: Option<&'a str>,
    /// Seams left out of the ranking and every count because their owner
    /// opted out with `#[mutants::skip]` (#20502). Empty otherwise, which
    /// keeps the summary byte-identical.
    pub(crate) owner_opt_outs: &'a crate::analysis::owner_opt_out::RepoOwnerOptOuts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PilotPythonFirstUse {
    pub(crate) status: PilotPythonFirstUseStatus,
    pub(crate) findings_total: usize,
    pub(crate) repair_cards_total: usize,
    pub(crate) limitation_count: usize,
    pub(crate) analysis_error: Option<String>,
    pub(crate) top_repair_card: Option<PythonRepairCard>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PilotPythonFirstUseStatus {
    AnalysisUnavailable,
    NoPythonFindings,
    NoRepairCards,
    Ready,
}

impl PilotPythonFirstUse {
    pub(crate) fn analysis_unavailable(error: String) -> Self {
        Self {
            status: PilotPythonFirstUseStatus::AnalysisUnavailable,
            findings_total: 0,
            repair_cards_total: 0,
            limitation_count: 1,
            analysis_error: Some(error),
            top_repair_card: None,
        }
    }

    pub(crate) fn from_check_output(output: &CheckOutput) -> Self {
        let python_findings = output
            .findings
            .iter()
            .filter(|finding| finding.language == Some(LanguageId::Python));
        let findings_total = python_findings.clone().count();
        let limitation_count = python_findings
            .filter(|finding| is_python_limitation(finding))
            .count();
        let cards = output
            .findings
            .iter()
            .filter_map(python_repair_card)
            .collect::<Vec<_>>();
        let repair_cards_total = cards.len();
        let top_repair_card = cards.into_iter().next();
        let status = if top_repair_card.is_some() {
            PilotPythonFirstUseStatus::Ready
        } else if findings_total == 0 {
            PilotPythonFirstUseStatus::NoPythonFindings
        } else {
            PilotPythonFirstUseStatus::NoRepairCards
        };

        Self {
            status,
            findings_total,
            repair_cards_total,
            limitation_count,
            analysis_error: None,
            top_repair_card,
        }
    }
}

impl PilotPythonFirstUseStatus {
    /// Plain words for the terminal and Markdown screens. `as_str` stays the
    /// machine token in JSON; people read this instead.
    pub(crate) fn plain_label(self) -> &'static str {
        match self {
            PilotPythonFirstUseStatus::AnalysisUnavailable => {
                "Python could not be analyzed (see the analysis note)"
            }
            PilotPythonFirstUseStatus::NoPythonFindings => "no Python findings in this change",
            PilotPythonFirstUseStatus::NoRepairCards => {
                "Python findings exist, but none is ready to repair"
            }
            PilotPythonFirstUseStatus::Ready => "a Python repair is ready",
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            PilotPythonFirstUseStatus::AnalysisUnavailable => "analysis_unavailable",
            PilotPythonFirstUseStatus::NoPythonFindings => "no_python_findings",
            PilotPythonFirstUseStatus::NoRepairCards => "no_repair_cards",
            PilotPythonFirstUseStatus::Ready => "ready",
        }
    }
}

fn is_python_limitation(finding: &crate::domain::Finding) -> bool {
    finding.static_limit_kind.is_some()
        || matches!(
            finding.class,
            ExposureClass::InfectionUnknown
                | ExposureClass::PropagationUnknown
                | ExposureClass::StaticUnknown
        )
}

#[cfg(test)]
mod tests;
