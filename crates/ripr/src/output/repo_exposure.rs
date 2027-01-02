//! Render the classified seam inventory as a repo exposure report
//! (JSON + Markdown).
//!
//! Schema is documented in `docs/OUTPUT_SCHEMA.md` under
//! `repo-exposure.json`. The schema version pin is
//! `REPO_EXPOSURE_SCHEMA_VERSION`; bumping it requires updating the
//! doc and any downstream consumers in lockstep.

use crate::agent::artifact::{
    CONTENT_SHA256_PLACEHOLDER, RepoExposureArtifactContext, Sha256Writer,
    repo_exposure_artifact_metadata,
};
use crate::analysis::ClassifiedSeam;
use crate::analysis::SeamLimitInfo;
use crate::analysis::SeamLimitSource;
use crate::analysis::TypeScriptRepoReadiness;
use crate::analysis::canonical_gap::{CanonicalGapIdentity, canonical_gap_identities};
use crate::analysis::owner_opt_out::RepoOwnerOptOuts;
use crate::analysis::resource_cost::trace_latency_phase;
use crate::analysis::seams::SeamGripClass;
use crate::analysis_outcome::AnalysisLimitation;
use crate::output::evidence_record::{evidence_record_for, evidence_record_json_value};
use crate::output::json::escape as json_escape;
use crate::output::json::escape_into as json_escape_into;
use crate::output::markdown::{code_span, inline_prose_literal, table_cell_text};
use crate::output::path::{display_path, prose_path_text};
use crate::output::suppressions::RepoSuppressedSeams;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Guidance disclosure emitted when a predominantly TypeScript/JavaScript
/// workspace is scanned in repo-exposure mode and contributes zero seams.
///
/// TypeScript is diff-first by design; the repo-exposure scan is
/// Rust-seam-oriented and will always return zero TS seams regardless of
/// how much TypeScript the workspace contains. Without this named disclosure,
/// the user receives a silent empty result with no signal to try diff mode.
///
/// Per RIPR-SPEC-0089: this is a named limitation only — it never fabricates
/// TS seams or exposes TS findings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TsFullRepoGuidance {
    /// Number of TypeScript/JavaScript files detected in the workspace.
    pub(crate) ts_file_count: usize,
    /// Root-level readiness facts derived from the same TypeScript preview
    /// package/test discovery producers that diff-mode findings use.
    pub(crate) readiness: TypeScriptRepoReadiness,
}

impl TsFullRepoGuidance {
    /// The stable machine-readable category string for this disclosure.
    pub(crate) const CATEGORY: &'static str = "typescript_diff_first";

    /// The human-readable repair route for this disclosure.
    pub(crate) const REPAIR_ROUTE: &'static str = "TypeScript is analyzed diff-first; run \
         'ripr check' or '--diff <file>' to evaluate \
         changed TypeScript behavior. Full-repo TypeScript exposure is not \
         yet modeled (named limitation).";
}

/// Guidance disclosure emitted when a Python workspace is scanned in
/// repo-exposure mode and contributes zero seams.
///
/// Repo exposure counts Rust and Perl seams only. Python findings are
/// produced by diff-scoped `ripr check` (and by the preview repo producer),
/// but this artifact does not render them. Without a named disclosure, a
/// Python-only workspace looks like a clean empty seam inventory.
///
/// This never fabricates Python seams and does not change `run_status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PythonRepoExposureGuidance {
    /// Number of Python files detected in the workspace.
    pub(crate) python_file_count: usize,
}

impl PythonRepoExposureGuidance {
    /// The stable machine-readable category string for this disclosure.
    pub(crate) const CATEGORY: &'static str = "python_diff_first";

    /// The human-readable repair route for this disclosure.
    ///
    /// Does not claim that full-repo Python analysis is unmodeled: the
    /// preview repo producer exists, but this seam inventory does not render
    /// its findings.
    pub(crate) const REPAIR_ROUTE: &'static str = "Python changed behavior is reviewed \
         diff-first on this seam report; run 'ripr check' \
         or '--diff <file>' to evaluate it. This report counts Rust and Perl \
         seams only and does not render Python findings, so a zero-seam \
         result is not a clean Python result (named limitation).";
}

/// One seam-evidence-pass limitation (#13340) as a JSON object whose braces
/// sit at `indent` spaces, with no trailing newline. The one writer for the
/// `limitations[]` entry in `repo-exposure.json` and the pilot summary's
/// `inventory_evidence_limitations`, so the two cannot drift.
pub(crate) fn evidence_limitation_json_object(
    limitation: &AnalysisLimitation,
    indent: usize,
) -> String {
    let outer = " ".repeat(indent);
    let inner = " ".repeat(indent + 2);
    let mut out = format!("{outer}{{\n");
    out.push_str(&format!(
        "{inner}\"category\": \"{}\",\n",
        limitation.kind.as_str()
    ));
    out.push_str(&format!(
        "{inner}\"producer_stage\": \"{}\",\n",
        limitation.producer_stage.as_str()
    ));
    out.push_str(&format!(
        "{inner}\"scope\": \"{}\",\n",
        evidence_limitation_scope(limitation)
    ));
    if let Some(path) = limitation.path.as_deref() {
        out.push_str(&format!("{inner}\"path\": \"{}\",\n", json_escape(path)));
    }
    if let Some(detail) = limitation.bounded_detail.as_deref() {
        out.push_str(&format!(
            "{inner}\"detail\": \"{}\",\n",
            json_escape(detail)
        ));
    }
    out.push_str(&format!(
        "{inner}\"repair_route\": \"{}\"\n",
        json_escape(&limitation.recovery.detail)
    ));
    out.push_str(&format!("{outer}}}"));
    out
}

/// Machine-readable `scope` of an evidence limitation: `path` when it names a
/// skipped file or directory, `pass_wide` otherwise (matches the Markdown).
pub(crate) fn evidence_limitation_scope(limitation: &AnalysisLimitation) -> &'static str {
    if limitation.path.is_some() {
        "path"
    } else {
        "pass_wide"
    }
}

/// `run_status` of a repo-exposure run whose seam-evidence pass failed
/// (#13340): every seam carries the opaque stand-in, so the inventory is not a
/// complete result. The one pass-wide `producer_failure` entry in
/// `limitations[]` names it; no single file is the cause.
pub(crate) const EVIDENCE_FAILED_RUN_STATUS: &str = "limited_seam_evidence";

/// Disclosure when repo exposure skipped generated Rust that `ripr check`
/// already leaves out of scope, or read Rust files a parse limit declined
/// (#9308). One carrier keeps every renderer entry point from growing a
/// parameter; `paths` is empty when only declined files are disclosed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GeneratedRustSkip {
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) naming_only_paths: Vec<PathBuf>,
    pub(crate) declined: Vec<crate::analysis::DeclinedRustFile>,
}

impl GeneratedRustSkip {
    pub(crate) const CATEGORY: &'static str = "generated_rust_source_skipped";

    /// `run_status` of a repo-exposure run whose Rust files were declined by a
    /// parse limit and not otherwise cut by a seam limit (#9308).
    pub(crate) const DECLINED_RUN_STATUS: &'static str = "limited_declined_files";
    pub(crate) const DECLINED_CATEGORY: &'static str = "rust_files_declined";

    #[cfg(test)]
    pub(crate) fn from_paths(paths: Vec<PathBuf>, naming_only_paths: Vec<PathBuf>) -> Option<Self> {
        Self::from_parts(paths, naming_only_paths, Vec::new())
    }

    pub(crate) fn from_parts(
        paths: Vec<PathBuf>,
        naming_only_paths: Vec<PathBuf>,
        declined: Vec<crate::analysis::DeclinedRustFile>,
    ) -> Option<Self> {
        if paths.is_empty() && declined.is_empty() {
            None
        } else {
            Some(Self {
                paths,
                naming_only_paths,
                declined,
            })
        }
    }

    fn declined_repair_route(&self) -> &'static str {
        "Split the listed file(s) below the Rust parse budget, or save them as UTF-8, then re-run; \
         until then their tests and seams are under-credited and this run is not a complete result."
    }

    fn declined_detail(&self) -> String {
        let listed = self
            .declined
            .iter()
            .take(3)
            .map(|file| {
                let token = file
                    .reason
                    .strip_prefix("static limit ")
                    .and_then(|reason| reason.split(':').next())
                    .unwrap_or("parse_declined");
                format!(
                    "{} ({token})",
                    prose_path_text(&file.path.to_string_lossy().replace('\\', "/"))
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let more = self.declined.len().saturating_sub(3);
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        format!(
            "{} Rust file(s) were declined by a parse limit and read lexically, which emits no \
             probe shapes: {listed}{more}",
            self.declined.len()
        )
    }

    fn listed_paths(&self) -> String {
        bounded_generated_path_listing(&self.paths)
    }

    pub(crate) fn repair_route(&self) -> String {
        crate::analysis::generated_rust_recovery(&self.paths, &self.naming_only_paths)
    }

    fn detail(&self) -> String {
        format!(
            "{} generated Rust file(s) were intentionally skipped by the generated-file \
             conventions, configured patterns, generator headers or vendor markers: {}",
            self.paths.len(),
            self.listed_paths()
        )
    }
}

fn bounded_generated_path_listing(paths: &[PathBuf]) -> String {
    let normalized: Vec<String> = paths
        .iter()
        .map(|path| prose_path_text(&path.to_string_lossy().replace('\\', "/")))
        .collect();
    let shown = normalized
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let more = normalized.len().saturating_sub(3);
    let listed = if more > 0 {
        format!("{shown} and {more} more")
    } else {
        shown
    };
    if listed.chars().count() > 160 {
        format!("{}…", listed.chars().take(159).collect::<String>())
    } else {
        listed
    }
}

pub(crate) const REPO_EXPOSURE_SCHEMA_VERSION: &str = "0.5";
pub(crate) const REPO_EXPOSURE_SUMMARY_SCHEMA_VERSION: &str = "0.1";

/// Cap on related-tests rendered per seam in the JSON output. The
/// existing `test_grip_evidence::find_related_tests` heuristic is
/// permissive (any test whose file or name shares the seam owner
/// counts), so a single high-traffic file (e.g. `classifier.rs`) can
/// fan out to hundreds of tests per seam. The cap keeps the artifact
/// review-sized; tightening the heuristic itself is a future PR.
const MAX_RELATED_TESTS_PER_SEAM_JSON: usize = 8;
const MAX_TOP_FILES_SUMMARY_JSON: usize = 25;

const REPO_EXPOSURE_INVENTORY_LIMIT_CATEGORY: &str = "repo_seam_limit_applied";
const REPO_EXPOSURE_PILOT_BUDGET_CATEGORY: &str = "pilot_seam_budget_applied";
pub(crate) const REPO_EXPOSURE_INVENTORY_LIMIT_CONTROL: &str = "RIPR_REPO_EXPOSURE_SEAM_LIMIT";
const REPO_EXPOSURE_PILOT_BUDGET_CONTROL: &str = "RIPR_PILOT_SEAM_BUDGET";
const REPO_EXPOSURE_SEAM_LIMIT_RUN_STATUS: &str = "seam_limit_applied";

/// The producer that actually limited this artifact's seam population.
/// Default/configured describes the value's source, not the cap's identity.
#[derive(Clone, Copy)]
pub(crate) enum RepoExposureLimit<'a> {
    Inventory(&'a SeamLimitInfo),
    PilotBudget(&'a SeamLimitInfo),
    Both(&'a SeamLimitInfo, &'a SeamLimitInfo),
}

impl<'a> RepoExposureLimit<'a> {
    pub(crate) fn info(self) -> &'a SeamLimitInfo {
        match self {
            Self::Inventory(info) | Self::PilotBudget(info) | Self::Both(info, _) => info,
        }
    }

    pub(crate) fn parts(self) -> [Option<Self>; 2] {
        match self {
            Self::Both(budget, inventory) => [
                Some(Self::PilotBudget(budget)),
                Some(Self::Inventory(inventory)),
            ],
            one => [Some(one), None],
        }
    }

    pub(crate) fn category(self) -> &'static str {
        match self {
            Self::Inventory(_) => REPO_EXPOSURE_INVENTORY_LIMIT_CATEGORY,
            Self::PilotBudget(_) | Self::Both(_, _) => REPO_EXPOSURE_PILOT_BUDGET_CATEGORY,
        }
    }

    pub(crate) fn control(self) -> &'static str {
        match self {
            Self::Inventory(_) => REPO_EXPOSURE_INVENTORY_LIMIT_CONTROL,
            Self::PilotBudget(_) | Self::Both(_, _) => REPO_EXPOSURE_PILOT_BUDGET_CONTROL,
        }
    }

    pub(crate) fn repair_route(self) -> &'static str {
        match self {
            Self::Inventory(_) => repo_exposure_inventory_repair_route(&self.info().source),
            Self::PilotBudget(_) | Self::Both(_, _) => match self.info().source {
                SeamLimitSource::Default => {
                    "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget."
                }
                SeamLimitSource::Configured => {
                    "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget, or raise it to render more seams in the pilot artifacts."
                }
            },
        }
    }

    fn markdown_repair_route(self) -> &'static str {
        match self {
            Self::Inventory(_) => {
                repo_exposure_inventory_markdown_repair_route(&self.info().source)
            }
            Self::PilotBudget(_) | Self::Both(_, _) => match self.info().source {
                SeamLimitSource::Default => {
                    "set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget"
                }
                SeamLimitSource::Configured => {
                    "set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget, or raise it to render more seams in the pilot artifacts"
                }
            },
        }
    }
}

/// Repair route for a repo inventory seam cap, shared by md/json exposure and
/// the repo badge warnings channel (#12508).
pub(crate) fn repo_exposure_inventory_repair_route(source: &SeamLimitSource) -> &'static str {
    match source {
        SeamLimitSource::Default => {
            "Set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 to analyze all seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)."
        }
        SeamLimitSource::Configured => {
            "Remove or raise RIPR_REPO_EXPOSURE_SEAM_LIMIT to analyze more seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)."
        }
    }
}

fn repo_exposure_inventory_markdown_repair_route(source: &SeamLimitSource) -> &'static str {
    match source {
        SeamLimitSource::Default => {
            "set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 to analyze all seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)"
        }
        SeamLimitSource::Configured => {
            "remove or raise RIPR_REPO_EXPOSURE_SEAM_LIMIT to analyze more seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`)"
        }
    }
}

/// Environment variable overriding the pilot `repo-exposure.json` byte budget
/// (#12108). `0` removes the cap; a positive integer sets the budget in
/// bytes. When unset, `DEFAULT_PILOT_REPO_EXPOSURE_BYTES` applies.
pub(crate) const PILOT_REPO_EXPOSURE_BYTES_ENV: &str = "RIPR_PILOT_REPO_EXPOSURE_BYTES";

/// Default byte budget for the `seams[]` entries of pilot's
/// `repo-exposure.json`. `RIPR_PILOT_SEAM_BUDGET` bounds the seam count only:
/// at the default 2000 seams the file measured 13.1 MB on this repository
/// (about 6.6 KB per seam, mostly each seam's `evidence_record`). The budget
/// keeps the file agent-readable; the full set stays one
/// `RIPR_PILOT_REPO_EXPOSURE_BYTES=0` rerun away.
pub(crate) const DEFAULT_PILOT_REPO_EXPOSURE_BYTES: usize = 8_000_000;

/// `run_status` of a pilot `repo-exposure.json` whose `seams[]` the byte
/// budget cut and no seam limit also marked. Uses the `limited_*` family so a
/// reader never takes the file for a complete one.
pub(crate) const REPO_EXPOSURE_BYTE_BOUND_RUN_STATUS: &str = "limited_repo_exposure_bytes";
const REPO_EXPOSURE_BYTE_BOUND_CATEGORY: &str = "pilot_repo_exposure_byte_bound_applied";
const REPO_EXPOSURE_BYTE_BOUND_ROUTE: &str = "Set RIPR_PILOT_REPO_EXPOSURE_BYTES=0 and rerun `ripr pilot` to write every seam, or read `agent-seam-packets.json` and `pilot-summary.json`, which this budget does not cut.";

/// Resolve the pilot repo-exposure byte budget. `None` is the unbounded
/// opt-out. Fails closed on an unparseable value, naming the variable.
pub(crate) fn pilot_repo_exposure_byte_budget() -> Result<Option<(usize, SeamLimitSource)>, String>
{
    pilot_repo_exposure_byte_budget_from_env(std::env::var(PILOT_REPO_EXPOSURE_BYTES_ENV))
}

fn pilot_repo_exposure_byte_budget_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<Option<(usize, SeamLimitSource)>, String> {
    let env_name = PILOT_REPO_EXPOSURE_BYTES_ENV;
    match value {
        Ok(raw) => {
            let trimmed = raw.trim();
            let invalid = || {
                format!(
                    "{env_name} `{raw}` is not a byte budget: set a positive integer, or 0 to remove the cap"
                )
            };
            match trimmed.parse::<usize>() {
                Ok(0) if trimmed == "0" => Ok(None),
                Ok(0) | Err(_) => Err(invalid()),
                Ok(limit) => Ok(Some((limit, SeamLimitSource::Configured))),
            }
        }
        Err(std::env::VarError::NotPresent) => Ok(Some((
            DEFAULT_PILOT_REPO_EXPOSURE_BYTES,
            SeamLimitSource::Default,
        ))),
        Err(std::env::VarError::NotUnicode(value)) => Err(format!(
            "{env_name} is not valid UTF-8 (got {value:?}): set a positive byte budget, or 0 to remove the cap"
        )),
    }
}

/// A byte-budget cut of the `seams[]` entries of one `repo-exposure.json`.
/// It records which entries (by index into the classified list) the file
/// carries, and what the budget dropped, so the document discloses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoExposureByteBound {
    kept: Vec<usize>,
    pub(crate) total: usize,
    pub(crate) budget: usize,
    /// Bytes of the `seams[]` entries that were kept.
    pub(crate) bytes: usize,
    pub(crate) source: SeamLimitSource,
    /// Seams the selection skipped because they did not fit the remaining
    /// budget while a later seam of the same priority group did (#12151): the
    /// holes in the kept set. Seams dropped only because the budget ran out
    /// are not holes and are not counted; `total - rendered` is the number
    /// of seams absent from the file either way.
    pub(crate) skipped_over_budget: usize,
}

impl RepoExposureByteBound {
    pub(crate) fn rendered(&self) -> usize {
        self.kept.len()
    }
}

/// The one predicate for "this repo-exposure document's `seams[]` was cut by
/// the pilot byte budget" (#12108). It reads the limitation category as well
/// as `run_status`, because a seam cap that also fired keeps
/// `run_status = seam_limit_applied` and the byte cut is then only a
/// `limitations[]` entry. Every consumer that compares seams uses this.
pub(crate) fn is_byte_bounded_repo_exposure(document: &Value) -> bool {
    byte_bounded_from_parts(
        document.get("run_status").and_then(Value::as_str),
        document.get("limitations").and_then(Value::as_array),
    )
}

/// The predicate over an already-parsed `run_status` and `limitations[]`, so a
/// typed consumer does not parse the document a second time.
pub(crate) fn byte_bounded_from_parts(
    run_status: Option<&str>,
    limitations: Option<&Vec<Value>>,
) -> bool {
    run_status == Some(REPO_EXPOSURE_BYTE_BOUND_RUN_STATUS)
        || limitations.is_some_and(|entries| {
            entries.iter().any(|entry| {
                entry.get("category").and_then(Value::as_str)
                    == Some(REPO_EXPOSURE_BYTE_BOUND_CATEGORY)
            })
        })
}

/// The controls whose seam cut limited this document's `seams[]` (#12150), in
/// `limitations[]` order, or empty when no seam cut applied. A seam cap
/// (`RIPR_REPO_EXPOSURE_SEAM_LIMIT` or the pilot `RIPR_PILOT_SEAM_BUDGET`)
/// keeps a prefix of the inventory, so a seam absent from the file is
/// unobserved, not removed; this is the same class as the byte bound. It reads
/// the categories `RepoExposureLimit` writes, and falls back to `run_status`
/// alone (both controls named) for a file whose limitation entry is missing.
/// Declined-file and generated-skip limitations are not seam cuts.
pub(crate) fn seam_limit_cut_controls_from_parts(
    run_status: Option<&str>,
    limitations: Option<&Vec<Value>>,
) -> Vec<&'static str> {
    let mut controls = Vec::new();
    for entry in limitations.into_iter().flatten() {
        let control = match entry.get("category").and_then(Value::as_str) {
            Some(REPO_EXPOSURE_INVENTORY_LIMIT_CATEGORY) => REPO_EXPOSURE_INVENTORY_LIMIT_CONTROL,
            Some(REPO_EXPOSURE_PILOT_BUDGET_CATEGORY) => REPO_EXPOSURE_PILOT_BUDGET_CONTROL,
            _ => continue,
        };
        if !controls.contains(&control) {
            controls.push(control);
        }
    }
    if controls.is_empty() && run_status == Some(REPO_EXPOSURE_SEAM_LIMIT_RUN_STATUS) {
        controls.push(REPO_EXPOSURE_PILOT_BUDGET_CONTROL);
        controls.push(REPO_EXPOSURE_INVENTORY_LIMIT_CONTROL);
    }
    controls
}

/// [`seam_limit_cut_controls_from_parts`] over a parsed document.
pub(crate) fn seam_limit_cut_controls(document: &Value) -> Vec<&'static str> {
    seam_limit_cut_controls_from_parts(
        document.get("run_status").and_then(Value::as_str),
        document.get("limitations").and_then(Value::as_array),
    )
}

/// The refusal clause every comparing consumer appends for a seam-cut file:
/// it names the control(s) and the repair route.
pub(crate) fn seam_limit_cut_repair(controls: &[&str]) -> String {
    format!(
        "set {}=0 and regenerate the file (`ripr pilot` for the pilot budget, `ripr check --format repo-exposure-json` for the inventory limit), then compare",
        controls.join("=0 and ")
    )
}

/// Refuse a repo-exposure document that does not cover the repository
/// (#23777). A `"scope": "seam_file"` snapshot holds one production file's
/// seams and reads `run_status: complete`, so only `scope` tells it from a
/// whole-repository document. No command writes one yet; the repair attempt
/// in a repository past the seam limit is the planned writer. A consumer that speaks for the repository
/// (a calibration, a ledger, a badge count, a PR delta) calls this before it
/// reads `seams[]`; `consequence` says what its result would wrongly claim.
/// A document with no `scope` member predates the field and is a repository
/// document.
pub(crate) fn require_repo_scope(document: &Value, consequence: &str) -> Result<(), String> {
    // A seam-file document comes from a repository past the seam limit, where
    // a plain `ripr check` writes a seam-limited file these readers refuse
    // too, so the step lifts the limit.
    const WHOLE_FILE_STEP: &str = "produce a whole-repository file with `ripr check --format repo-exposure-json` (in a repository past the seam limit, set `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0` for that run) and pass that instead";
    // An explicit `"scope_file": null` names no file: it reads as absent, as
    // the `agent verify` validator reads it.
    let scope_file = document.get("scope_file").filter(|file| !file.is_null());
    match (document.get("scope"), scope_file) {
        (None, None) => Ok(()),
        (Some(Value::String(scope)), None) if scope == "repo" => Ok(()),
        (Some(Value::String(scope)), file) if scope == "seam_file" => {
            let file = file.and_then(Value::as_str).unwrap_or("an unnamed file");
            Err(format!(
                "repo exposure JSON covers only the seams of `{file}` (`\"scope\": \"seam_file\"`, a snapshot of one file), not the repository, so {consequence}; next step: {WHOLE_FILE_STEP}"
            ))
        }
        (scope, _) => Err(format!(
            "repo exposure JSON declares scope {}{}, which is not the repository, so {consequence}; next step: {WHOLE_FILE_STEP}",
            scope.map_or_else(|| "none".to_string(), Value::to_string),
            if scope_file.is_some() {
                " with a `scope_file`"
            } else {
                ""
            }
        )),
    }
}

/// The full control list for a document cut both ways (#12226): the pilot byte
/// budget first, then every seam-limit control `seam_cut` names. A file the
/// byte bound and a seam limit both cut (the default above 2,000 seams) needs
/// every control raised, so the first refusal lists them all and the user gets
/// one repair route instead of a second refusal. `seam_cut` is
/// [`seam_limit_cut_controls`] of the same document; an empty `seam_cut` is a
/// byte-only cut, which keeps its own single-control message, so callers branch
/// on that before using this.
pub(crate) fn byte_and_seam_cut_controls(seam_cut: &[&'static str]) -> Vec<&'static str> {
    let mut controls = vec![PILOT_REPO_EXPOSURE_BYTES_ENV];
    controls.extend_from_slice(seam_cut);
    controls
}

/// Bytes the writer adds between two `seams[]` entries (`,\n`).
const SEAM_SEPARATOR_BYTES: usize = 2;

/// Choose the `seams[]` entries that fit `budget` bytes, in three priority
/// groups: seams `keep` names (the current change) in inventory order, then
/// the other seams in `ranked` order (the pilot ranking, #12152), then every
/// remaining seam in inventory order. A seam that does not fit the remaining
/// budget is skipped and counted (#12151), so one oversized seam does not
/// starve the smaller seams behind it in the same group. Once a group has
/// skipped a seam the selection ends: a lower-priority seam never fills budget
/// a higher-priority one could not use. The kept seams are still written in
/// inventory order. `None` when there is no budget or every entry fits: the
/// document is then unchanged.
pub(crate) fn bound_repo_exposure_seams<'g>(
    classified: &[ClassifiedSeam],
    budget: Option<(usize, SeamLimitSource)>,
    keep: impl Fn(&ClassifiedSeam) -> bool,
    ranked: &[&ClassifiedSeam],
    repair_start_gate: impl Into<crate::output::evidence_record::RepairStartVeto<'g>>,
) -> Option<RepoExposureByteBound> {
    let repair_start_gate = repair_start_gate.into();
    let (budget, source) = budget?;
    let canonical_gaps = canonical_gap_identities(classified);
    let sizes: Vec<usize> = classified
        .iter()
        .map(|entry| {
            render_seam_json(entry, &canonical_gaps, repair_start_gate)
                .0
                .len()
        })
        .collect();
    // The writer joins entries with `,\n`, so a selection of n entries costs
    // their bytes plus 2 * (n - 1): the budget bounds the written `seams[]`
    // content, not just the entry payloads.
    if sizes.iter().sum::<usize>().saturating_add(
        classified
            .len()
            .saturating_sub(1)
            .saturating_mul(SEAM_SEPARATOR_BYTES),
    ) <= budget
    {
        return None;
    }
    // Position of each seam in the pilot ranking. Keyed by address: `ranked`
    // borrows from `classified`, and the pointer is only compared, never read.
    let rank_position: std::collections::HashMap<*const ClassifiedSeam, usize> = ranked
        .iter()
        .enumerate()
        .map(|(position, entry)| (std::ptr::from_ref::<ClassifiedSeam>(entry), position))
        .collect();
    let rank_of = |idx: usize| {
        rank_position
            .get(&std::ptr::from_ref(&classified[idx]))
            .copied()
    };
    let current_change: Vec<usize> = (0..classified.len())
        .filter(|idx| keep(&classified[*idx]))
        .collect();
    let mut ranked_rest: Vec<usize> = (0..classified.len())
        .filter(|idx| !keep(&classified[*idx]) && rank_of(*idx).is_some())
        .collect();
    ranked_rest.sort_by_key(|idx| rank_of(*idx));
    let unranked: Vec<usize> = (0..classified.len())
        .filter(|idx| !keep(&classified[*idx]) && rank_of(*idx).is_none())
        .collect();
    let mut used = 0usize;
    let mut chosen_count = 0usize;
    let mut skipped_over_budget = 0usize;
    let mut chosen = vec![false; classified.len()];
    for group in [&current_change, &ranked_rest, &unranked] {
        let mut group_skipped = false;
        let mut pending_holes = 0usize;
        for idx in group.iter().copied() {
            let cost = sizes[idx].saturating_add(if chosen_count == 0 {
                0
            } else {
                SEAM_SEPARATOR_BYTES
            });
            if used.saturating_add(cost) > budget {
                pending_holes += 1;
                group_skipped = true;
                continue;
            }
            skipped_over_budget += pending_holes;
            pending_holes = 0;
            used += cost;
            chosen_count += 1;
            chosen[idx] = true;
        }
        if group_skipped {
            break;
        }
    }
    Some(RepoExposureByteBound {
        kept: chosen
            .iter()
            .enumerate()
            .filter_map(|(idx, chosen)| chosen.then_some(idx))
            .collect(),
        total: classified.len(),
        budget,
        bytes: used,
        source,
        skipped_over_budget,
    })
}

/// Render the repo exposure JSON.
#[cfg(test)]
pub(crate) fn render_repo_exposure_json(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
) -> String {
    render_repo_exposure_json_with_generated_skip(
        classified,
        limit_info,
        ts_guidance,
        python_guidance,
        None,
    )
}

#[cfg(test)]
pub(crate) fn render_repo_exposure_json_with_generated_skip(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
) -> String {
    render_repo_exposure_json_with_limit(
        classified,
        limit_info.map(RepoExposureLimit::Inventory),
        ts_guidance,
        python_guidance,
        generated_skip,
    )
}

#[cfg(test)]
pub(crate) fn render_repo_exposure_json_with_limit(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
) -> String {
    render_repo_exposure_json_bounded(
        classified,
        limit_info,
        ts_guidance,
        python_guidance,
        generated_skip,
        None,
        &[],
        None,
    )
}

/// Like [`render_repo_exposure_json_with_limit`], with the `seams[]` entries
/// cut to `byte_bound` and the cut disclosed (#12108). The bounded document
/// carries no artifact identity, so no consumer can take it for a comparable
/// snapshot.
#[allow(
    clippy::too_many_arguments,
    reason = "mirrors the streaming writer's disclosures one for one; bundling them would hide which authority supplies each"
)]
pub(crate) fn render_repo_exposure_json_bounded<'g>(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
    byte_bound: Option<&RepoExposureByteBound>,
    evidence_limitations: &[AnalysisLimitation],
    repair_start_gate: impl Into<crate::output::evidence_record::RepairStartVeto<'g>>,
) -> String {
    let repair_start_gate = repair_start_gate.into();
    let mut bytes = Vec::new();
    if write_repo_exposure_json(
        classified,
        limit_info,
        ts_guidance,
        python_guidance,
        generated_skip,
        byte_bound,
        evidence_limitations,
        repair_start_gate,
        &mut bytes,
    )
    .is_err()
    {
        return String::new();
    }
    match String::from_utf8(bytes) {
        Ok(json) => json,
        Err(err) => String::from_utf8_lossy(&err.into_bytes()).into_owned(),
    }
}

/// Stream the repo exposure JSON without materializing the whole artifact.
///
/// Repo exposure can be multi-gigabyte on dogfood-sized workspaces because
/// each seam carries its evidence record. CLI callers use this writer path so
/// the JSON schema stays unchanged while memory pressure scales with one seam
/// record rather than the full artifact.
#[allow(
    clippy::too_many_arguments,
    reason = "the failed-evidence limitations travel beside the sibling disclosures this writer already takes; bundling them would hide which authority supplies each"
)]
fn write_repo_exposure_json<W: io::Write>(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
    byte_bound: Option<&RepoExposureByteBound>,
    evidence_limitations: &[AnalysisLimitation],
    repair_start_gate: crate::output::evidence_record::RepairStartVeto<'_>,
    out: &mut W,
) -> io::Result<()> {
    let mut seams = SeamJsons::new(classified, 0, repair_start_gate);
    if let Some(bound) = byte_bound {
        seams.restrict_to(&bound.kept);
    }
    write_repo_exposure_json_document(
        limit_info,
        RepoExposureJsonDisclosures {
            ts_guidance,
            python_guidance,
            generated_skip,
            analysis_inputs: None,
            portable_workspace_identity: None,
            byte_bound,
            evidence_limitations,
            owner_opt_outs: &RepoOwnerOptOuts::default(),
            seam_file_scope: None,
        },
        None,
        None,
        &seams,
        out,
    )
}

/// Stream a producer-owned repo-exposure artifact with repository, revision,
/// worktree, and content identity.  The first pass hashes the exact document
/// with the fixed content placeholder; the second pass emits the same bytes
/// with the resulting digest.  This preserves the bounded-memory writer path.
#[allow(
    clippy::too_many_arguments,
    reason = "the failed-evidence limitations travel beside the sibling disclosures this writer already takes; bundling them would hide which authority supplies each"
)]
pub(crate) fn write_repo_exposure_json_with_context<W: io::Write>(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
    evidence_limitations: &[AnalysisLimitation],
    owner_opt_outs: RepoOwnerOptOuts,
    context: &RepoExposureArtifactContext,
    out: &mut W,
) -> Result<(), String> {
    let placeholder = repo_exposure_artifact_metadata(context, CONTENT_SHA256_PLACEHOLDER)?;
    let seams = SeamJsons::new(
        classified,
        PRERENDERED_SEAM_JSON_BUDGET_BYTES,
        context.repair_start_gate(),
    );
    let source_subject_started = Instant::now();
    let mut source_subject = repo_exposure_source_subject(&seams, &context.root);
    if let Some(key) = &context.corpus_key {
        let subject = source_subject
            .get_or_insert_with(|| serde_json::json!({"digest_algorithm": "sha256", "files": []}));
        subject["corpus"] = crate::output::gap_source_subject::captured_rust_corpus_subject(key);
        if let Some(files) = context.analyzed_production_files.as_deref()
            && let Some(files) = crate::output::gap_source_subject::production_files_subject(files)
        {
            subject["corpus"]["analyzed_production_files"] = files;
        }
    }
    trace_latency_phase(
        "serialize_source_subject",
        "ok",
        source_subject_started.elapsed(),
    );
    let mut hasher = Sha256Writer::new();
    let analysis_inputs = context
        .corpus_key
        .as_ref()
        .map(crate::output::gap_source_subject::analysis_inputs_subject);
    // #10166: the identity the analysis captured beside the corpus key, never
    // recomputed here (a later edit must not describe a newer tree).
    let portable_workspace_identity = context
        .corpus_key
        .as_ref()
        .and(context.portable_workspace_identity.as_deref());
    let disclosures = RepoExposureJsonDisclosures {
        ts_guidance,
        python_guidance,
        generated_skip,
        analysis_inputs: analysis_inputs.as_ref(),
        portable_workspace_identity,
        byte_bound: None,
        evidence_limitations,
        owner_opt_outs: &owner_opt_outs,
        seam_file_scope: context.seam_file_scope.as_deref(),
    };
    // The hash pass streams the document through `Sha256Writer`, which
    // hashes each chunk without buffering it, so no destination I/O
    // happens here. The write pass below renders the document a second
    // time into `out`, so `serialize_write_pass` minus
    // `serialize_hash_pass` mixes destination I/O with the hash cost and
    // second-render cache effects: it bounds I/O, it does not isolate it
    // (#6898).
    let hash_started = Instant::now();
    write_repo_exposure_json_document(
        limit_info.map(RepoExposureLimit::Inventory),
        disclosures,
        Some(&placeholder),
        source_subject.as_ref(),
        &seams,
        &mut hasher,
    )
    .map_err(|err| format!("hash repo exposure JSON failed: {err}"))?;
    trace_latency_phase("serialize_hash_pass", "ok", hash_started.elapsed());
    let content_sha256 = hasher.finish();
    let mut metadata = placeholder;
    metadata["content_sha256"] = serde_json::Value::String(content_sha256);
    let write_started = Instant::now();
    write_repo_exposure_json_document(
        limit_info.map(RepoExposureLimit::Inventory),
        disclosures,
        Some(&metadata),
        source_subject.as_ref(),
        &seams,
        out,
    )
    .map_err(|err| format!("write repo exposure JSON failed: {err}"))?;
    trace_latency_phase("serialize_write_pass", "ok", write_started.elapsed());
    Ok(())
}

/// Render a producer-owned repo-exposure artifact for non-streaming library
/// callers.  The CLI uses the streaming sibling above.
#[allow(
    clippy::too_many_arguments,
    reason = "mirrors the streaming writer's disclosures one for one; bundling them would hide which authority supplies each"
)]
pub(crate) fn render_repo_exposure_json_with_context(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
    evidence_limitations: &[AnalysisLimitation],
    owner_opt_outs: RepoOwnerOptOuts,
    context: &RepoExposureArtifactContext,
) -> Result<String, String> {
    let mut bytes = Vec::new();
    write_repo_exposure_json_with_context(
        classified,
        limit_info,
        ts_guidance,
        python_guidance,
        generated_skip,
        evidence_limitations,
        owner_opt_outs,
        context,
        &mut bytes,
    )?;
    String::from_utf8(bytes).map_err(|err| format!("repo exposure JSON was not UTF-8: {err}"))
}

/// Upper bound on per-seam JSON held in memory so the source-subject, hash
/// and write passes of [`write_repo_exposure_json_with_context`] render each
/// seam once (#5348). Rendering every seam three times (a third of a warm
/// `ripr pilot` per pass on a 900-seam crate) was the price of the
/// bounded-memory streaming writer; entries that fit this budget are kept and
/// reused, and only the entries past it are rendered again per pass.
const PRERENDERED_SEAM_JSON_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// The `seams[]` entries for one repo-exposure write: the canonical gap
/// identities computed once, and the longest prefix of entries whose rendered
/// total fits the budget, kept for every pass. Entries past the prefix are
/// rendered on demand, so an artifact over the budget pays only for its
/// remainder, never for a discarded prefix.
struct SeamJsons<'a> {
    classified: &'a [ClassifiedSeam],
    /// The run's configuration for the records' repair-start policy
    /// (#19062); `None` withholds nothing.
    repair_start_gate: crate::output::evidence_record::RepairStartVeto<'a>,
    canonical_gaps: BTreeMap<crate::analysis::seams::SeamId, CanonicalGapIdentity>,
    /// Indices into `classified` of the entries this document carries: all of
    /// them, or the subset a byte bound kept (#12108). Prerendering runs only
    /// for the full set.
    order: Vec<usize>,
    prefix: Vec<String>,
    /// Raw path spellings each prefix entry names, collected while it was
    /// rendered, parallel to `prefix`. Lets the source-subject pass stamp
    /// the kept entries without parsing their JSON back.
    prefix_named_files: Vec<BTreeSet<String>>,
}

impl<'a> SeamJsons<'a> {
    fn new(
        classified: &'a [ClassifiedSeam],
        budget_bytes: usize,
        repair_start_gate: crate::output::evidence_record::RepairStartVeto<'a>,
    ) -> Self {
        let gaps_started = Instant::now();
        let canonical_gaps = canonical_gap_identities(classified);
        trace_latency_phase("serialize_gap_identities", "ok", gaps_started.elapsed());
        let mut prefix = Vec::new();
        let mut prefix_named_files = Vec::new();
        let mut total = 0usize;
        // A zero budget (the plain streaming writer) keeps nothing, so it
        // renders no entry just to discard it.
        let prerender_started = Instant::now();
        for entry in classified.iter().take_while(|_| budget_bytes > 0) {
            let (seam_json, named_files) =
                render_seam_json(entry, &canonical_gaps, repair_start_gate);
            total = total.saturating_add(seam_json.len());
            if total > budget_bytes {
                break;
            }
            prefix.push(seam_json);
            prefix_named_files.push(named_files);
        }
        trace_latency_phase(
            "serialize_seam_prerender",
            "ok",
            prerender_started.elapsed(),
        );
        Self {
            classified,
            repair_start_gate,
            canonical_gaps,
            order: (0..classified.len()).collect(),
            prefix,
            prefix_named_files,
        }
    }

    /// Narrow the document to `kept` (indices into `classified`). The prefix is
    /// indexed by position in `order`, so a subset must drop it: a stale prefix
    /// would hand position `n` of the subset the full set's entry `n` (#12153).
    fn restrict_to(&mut self, kept: &[usize]) {
        self.order = kept.to_vec();
        self.prefix.clear();
        self.prefix_named_files.clear();
    }

    /// Hand `idx`'s entry to `use_json`, from the prefix when it holds one.
    fn with_entry<R>(&self, pos: usize, use_json: impl FnOnce(&str) -> R) -> R {
        match self.prefix.get(pos) {
            Some(seam_json) => use_json(seam_json),
            None => use_json(
                &render_seam_json(
                    &self.classified[self.order[pos]],
                    &self.canonical_gaps,
                    self.repair_start_gate,
                )
                .0,
            ),
        }
    }

    /// Collect the workspace-relative files entry `pos` names into `files`.
    /// Prefix entries reuse the spellings captured during prerender; entries
    /// past the prefix are collected from their source seam and evidence
    /// record, so no entry is rendered or parsed back for this pass.
    fn collect_named_files(&self, pos: usize, root: &Path, files: &mut BTreeSet<String>) {
        fn insert_filtered(
            candidates: &BTreeSet<String>,
            root: &Path,
            files: &mut BTreeSet<String>,
        ) {
            for raw in candidates {
                if let Some(path) =
                    crate::output::gap_source_subject::subject_relative_path(root, raw)
                {
                    files.insert(path);
                }
            }
        }
        match self.prefix_named_files.get(pos) {
            Some(named) => insert_filtered(named, root, files),
            None => {
                let mut candidates = BTreeSet::new();
                collect_classified_named_files(
                    &self.classified[self.order[pos]],
                    self.canonical_gaps
                        .get(self.classified[self.order[pos]].seam.id()),
                    &mut candidates,
                );
                insert_filtered(&candidates, root, files);
            }
        }
    }
}

/// Raw path spellings one seam entry names under the rendered JSON's
/// path-bearing keys: the seam and rendered related-test `file`s, plus every
/// such spelling inside its evidence record. Mirrors what
/// `named_files_in_value` would collect from the rendered entry.
fn collect_classified_named_files(
    entry: &ClassifiedSeam,
    canonical_gap: Option<&CanonicalGapIdentity>,
    candidates: &mut BTreeSet<String>,
) {
    candidates.insert(display_path(entry.seam.file()));
    for grip in entry
        .evidence
        .related_tests
        .iter()
        .take(MAX_RELATED_TESTS_PER_SEAM_JSON)
    {
        candidates.insert(display_path(&grip.file));
    }
    let record = evidence_record_for(entry, canonical_gap);
    crate::output::gap_source_subject::named_file_candidates_in_value(
        &evidence_record_json_value(&record),
        candidates,
    );
}

fn render_seam_json(
    entry: &ClassifiedSeam,
    canonical_gaps: &BTreeMap<crate::analysis::seams::SeamId, CanonicalGapIdentity>,
    repair_start_gate: crate::output::evidence_record::RepairStartVeto<'_>,
) -> (String, BTreeSet<String>) {
    // A rendered seam averages ~12KB on the reference workload; 8KB costs
    // at most one regrowth while never over-reserving into the kept prefix
    // (#6898).
    let mut seam_json = String::with_capacity(8 * 1024);
    let mut named_files = BTreeSet::new();
    push_classified_json(
        &mut seam_json,
        entry,
        canonical_gaps.get(entry.seam.id()),
        repair_start_gate,
        &mut named_files,
    );
    (seam_json, named_files)
}

/// #4544: the content digests of every workspace file the seam entries name,
/// read in this analysis run. A gap ledger or actionable-gaps report derived
/// from this artifact copies these digests; it never hashes the workspace
/// itself. `None` when no seam names a file or a file cannot be read, so the
/// derived reports disclose `unverifiable_subject` instead of a partial stamp.
fn repo_exposure_source_subject(
    seams: &SeamJsons<'_>,
    root: &std::path::Path,
) -> Option<serde_json::Value> {
    let mut files = std::collections::BTreeSet::new();
    for pos in 0..seams.order.len() {
        seams.collect_named_files(pos, root, &mut files);
    }
    if files.is_empty() {
        return None;
    }
    let stamp = crate::output::gap_source_subject::stamp_source_subject(root, &files).ok()?;
    serde_json::to_value(stamp).ok()
}

/// Additive disclosures that stay in `limitations[]` without changing
/// `run_status`. Grouped so the document writer does not grow a new
/// argument for each skip or guidance category.
#[derive(Clone, Copy)]
struct RepoExposureJsonDisclosures<'a> {
    ts_guidance: Option<&'a TsFullRepoGuidance>,
    python_guidance: Option<&'a PythonRepoExposureGuidance>,
    generated_skip: Option<&'a GeneratedRustSkip>,
    /// Non-Rust analysis input identity (#9599). Top-level, not inside
    /// `source_subject`, whose corpus identity stays checkout-path independent.
    analysis_inputs: Option<&'a serde_json::Value>,
    /// Checkout-path independent workspace identity (#10166), top-level beside
    /// `analysis_inputs` for the same reason. Absent when the tree cannot be
    /// described by itself (a workspace member outside the root, ...).
    portable_workspace_identity: Option<&'a str>,
    /// The byte-budget cut of `seams[]` (#12108); `None` when nothing was cut.
    byte_bound: Option<&'a RepoExposureByteBound>,
    /// The seam-evidence pass's own limitations (#13340); empty for a healthy
    /// walk, which keeps the document byte-identical.
    evidence_limitations: &'a [AnalysisLimitation],
    /// Seams withheld because their owner opted out (#14139); the top-level
    /// `owner_opt_outs` member renders only when the count is non-zero.
    owner_opt_outs: &'a RepoOwnerOptOuts,
    /// The one production file a seam-file snapshot covers (#23777); `None`
    /// is the whole-repository document, whose bytes are unchanged.
    seam_file_scope: Option<&'a str>,
}

fn write_repo_exposure_json_document<W: io::Write>(
    limit_info: Option<RepoExposureLimit<'_>>,
    disclosures: RepoExposureJsonDisclosures<'_>,
    artifact: Option<&serde_json::Value>,
    source_subject: Option<&serde_json::Value>,
    seams: &SeamJsons<'_>,
    out: &mut W,
) -> io::Result<()> {
    let RepoExposureJsonDisclosures {
        ts_guidance,
        python_guidance,
        generated_skip,
        analysis_inputs,
        portable_workspace_identity,
        byte_bound,
        evidence_limitations,
        owner_opt_outs,
        seam_file_scope,
    } = disclosures;
    // The seams' own slice: the entry index below can never run past it.
    let metrics = ExposureMetrics::from(seams.order.iter().map(|idx| &seams.classified[*idx]));

    writeln!(out, "{{")?;
    writeln!(
        out,
        "  \"schema_version\": \"{}\",",
        REPO_EXPOSURE_SCHEMA_VERSION
    )?;
    if let Some(artifact) = artifact {
        writeln!(out, "  \"artifact\": {},", artifact)?;
    }
    if let Some(source_subject) = source_subject {
        writeln!(out, "  \"source_subject\": {},", source_subject)?;
    }
    if let Some(analysis_inputs) = analysis_inputs {
        writeln!(out, "  \"analysis_inputs\": {},", analysis_inputs)?;
    }
    if let Some(identity) = portable_workspace_identity {
        writeln!(
            out,
            "  \"portable_workspace_identity\": {},",
            serde_json::Value::String(identity.to_string())
        )?;
    }
    match seam_file_scope {
        None => writeln!(out, "  \"scope\": \"repo\",")?,
        // #23777: a seam-file snapshot holds one production file's seams, so
        // it says so instead of reading as the repository's inventory.
        Some(file) => {
            writeln!(out, "  \"scope\": \"seam_file\",")?;
            writeln!(
                out,
                "  \"scope_file\": {},",
                serde_json::Value::String(file.to_string())
            )?;
        }
    }

    // run_status and limitations[]:
    //   - "complete" with no limitations array when nothing limits the run.
    //   - "seam_limit_applied" with a limitations entry when seam capping fires.
    //   - "typescript_diff_first" guidance is an additive entry in limitations[]
    //     that fires when a TS-predominant workspace returns zero seams; it does
    //     not change run_status (the Rust scan itself completed normally).
    //   - "python_diff_first" is the same kind of additive entry for a
    //     Python workspace with zero seams. It does not render Python findings.
    //   - "generated_rust_source_skipped" names generated Rust files that
    //     `ripr check` also skips. It does not change run_status.
    //   - "rust_files_declined" names Rust files a parse limit declined
    //     (#9308). Their seams are under-credited, so `run_status` becomes
    //     "limited_declined_files" unless a seam cut already set it.
    let declined = generated_skip.filter(|skip| !skip.declined.is_empty());
    let has_limitations = limit_info.is_some()
        || ts_guidance.is_some()
        || python_guidance.is_some()
        || generated_skip.is_some()
        || byte_bound.is_some()
        || !evidence_limitations.is_empty();
    match (limit_info, declined) {
        // A failed evidence pass outranks every other cut: the seams it left
        // are opaque stand-ins, so no count read from them is a result.
        _ if !evidence_limitations.is_empty() => {
            writeln!(out, "  \"run_status\": \"{EVIDENCE_FAILED_RUN_STATUS}\",")?;
        }
        (None, None) if byte_bound.is_some() => {
            writeln!(
                out,
                "  \"run_status\": \"{REPO_EXPOSURE_BYTE_BOUND_RUN_STATUS}\","
            )?;
        }
        (None, None) => {
            writeln!(out, "  \"run_status\": \"complete\",")?;
        }
        (None, Some(_)) => {
            writeln!(
                out,
                "  \"run_status\": \"{}\",",
                GeneratedRustSkip::DECLINED_RUN_STATUS
            )?;
        }
        (Some(_), _) => {
            writeln!(out, "  \"run_status\": \"seam_limit_applied\",")?;
        }
    }

    if has_limitations {
        writeln!(out, "  \"limitations\": [")?;
        let mut first = true;
        for limit in limit_info
            .into_iter()
            .flat_map(RepoExposureLimit::parts)
            .flatten()
        {
            if !first {
                writeln!(out, "    ,")?;
            }
            let info = limit.info();
            let repair_route = limit.repair_route();
            writeln!(out, "    {{")?;
            writeln!(out, "      \"category\": \"{}\",", limit.category())?;
            writeln!(out, "      \"seams_analyzed\": {},", info.analyzed)?;
            writeln!(out, "      \"seams_total\": {},", info.total)?;
            writeln!(out, "      \"limit_source\": \"{}\",", info.source.as_str())?;
            writeln!(out, "      \"control\": \"{}\",", limit.control())?;
            writeln!(
                out,
                "      \"repair_route\": \"{}\"",
                json_escape(repair_route)
            )?;
            writeln!(out, "    }}")?;
            first = false;
        }
        for limitation in evidence_limitations {
            if !first {
                writeln!(out, "    ,")?;
            }
            first = false;
            out.write_all(evidence_limitation_json_object(limitation, 4).as_bytes())?;
            writeln!(out)?;
        }
        if let Some(bound) = byte_bound {
            if !first {
                writeln!(out, "    ,")?;
            }
            first = false;
            writeln!(out, "    {{")?;
            writeln!(
                out,
                "      \"category\": \"{REPO_EXPOSURE_BYTE_BOUND_CATEGORY}\","
            )?;
            writeln!(out, "      \"seams_rendered\": {},", bound.rendered())?;
            writeln!(out, "      \"seams_total\": {},", bound.total)?;
            writeln!(
                out,
                "      \"seams_skipped_over_budget\": {},",
                bound.skipped_over_budget
            )?;
            writeln!(
                out,
                "      \"selection_order\": \"current_change_then_pilot_rank_then_inventory\","
            )?;
            writeln!(out, "      \"seam_bytes_rendered\": {},", bound.bytes)?;
            writeln!(out, "      \"byte_budget\": {},", bound.budget)?;
            writeln!(
                out,
                "      \"limit_source\": \"{}\",",
                bound.source.as_str()
            )?;
            writeln!(
                out,
                "      \"control\": \"{PILOT_REPO_EXPOSURE_BYTES_ENV}\","
            )?;
            writeln!(
                out,
                "      \"repair_route\": \"{}\"",
                json_escape(REPO_EXPOSURE_BYTE_BOUND_ROUTE)
            )?;
            writeln!(out, "    }}")?;
        }
        if let Some(guidance) = ts_guidance {
            if !first {
                writeln!(out, "    ,")?;
            }
            writeln!(out, "    {{")?;
            writeln!(
                out,
                "      \"category\": \"{}\",",
                TsFullRepoGuidance::CATEGORY
            )?;
            writeln!(out, "      \"ts_file_count\": {},", guidance.ts_file_count)?;
            writeln!(out, "      \"typescript_readiness\": {{")?;
            writeln!(
                out,
                "        \"source\": \"repo_exposure_typescript_readiness.v1\","
            )?;
            writeln!(
                out,
                "        \"authority_boundary\": \"preview_advisory_only\","
            )?;
            writeln!(out, "        \"analysis_model\": \"diff_first\",")?;
            writeln!(
                out,
                "        \"source_file_count\": {},",
                guidance.readiness.source_file_count
            )?;
            writeln!(
                out,
                "        \"test_file_count\": {},",
                guidance.readiness.test_file_count
            )?;
            writeln!(
                out,
                "        \"package_root_count\": {},",
                guidance.readiness.package_root_count
            )?;
            writeln!(
                out,
                "        \"package_confidence\": \"{}\",",
                json_escape(&guidance.readiness.package_confidence)
            )?;
            writeln!(
                out,
                "        \"runner_status\": \"{}\",",
                json_escape(&guidance.readiness.runner_status)
            )?;
            writeln!(
                out,
                "        \"verify_command_count\": {},",
                guidance.readiness.verify_command_count
            )?;
            match guidance.readiness.top_blocker.as_ref() {
                Some(blocker) => writeln!(
                    out,
                    "        \"top_blocker\": \"{}\",",
                    json_escape(blocker)
                )?,
                None => writeln!(out, "        \"top_blocker\": null,")?,
            }
            writeln!(
                out,
                "        \"non_claims\": [\"no full-repo TypeScript seam model\", \"no runtime TypeScript execution\", \"no gate or badge authority\"]"
            )?;
            writeln!(out, "      }},")?;
            writeln!(
                out,
                "      \"repair_route\": \"{}\"",
                json_escape(TsFullRepoGuidance::REPAIR_ROUTE)
            )?;
            writeln!(out, "    }}")?;
            first = false;
        }
        if let Some(guidance) = python_guidance {
            if !first {
                writeln!(out, "    ,")?;
            }
            writeln!(out, "    {{")?;
            writeln!(
                out,
                "      \"category\": \"{}\",",
                PythonRepoExposureGuidance::CATEGORY
            )?;
            writeln!(
                out,
                "      \"python_file_count\": {},",
                guidance.python_file_count
            )?;
            writeln!(
                out,
                "      \"authority_boundary\": \"preview_advisory_only\","
            )?;
            writeln!(out, "      \"analysis_model\": \"diff_first\",")?;
            writeln!(
                out,
                "      \"non_claims\": [\"no Python seams in this inventory\", \"no Python test execution\", \"no gate or badge authority\"],"
            )?;
            writeln!(
                out,
                "      \"repair_route\": \"{}\"",
                json_escape(PythonRepoExposureGuidance::REPAIR_ROUTE)
            )?;
            writeln!(out, "    }}")?;
            first = false;
        }
        if let Some(skip) = generated_skip.filter(|skip| !skip.paths.is_empty()) {
            if !first {
                writeln!(out, "    ,")?;
            }
            first = false;
            writeln!(out, "    {{")?;
            writeln!(
                out,
                "      \"category\": \"{}\",",
                GeneratedRustSkip::CATEGORY
            )?;
            writeln!(out, "      \"skipped_file_count\": {},", skip.paths.len())?;
            writeln!(out, "      \"skipped_files\": [")?;
            for (idx, path) in skip.paths.iter().take(3).enumerate() {
                let trailing = if idx + 1 == skip.paths.len().min(3) {
                    ""
                } else {
                    ","
                };
                writeln!(
                    out,
                    "        \"{}\"{trailing}",
                    json_escape(&path.to_string_lossy().replace('\\', "/"))
                )?;
            }
            writeln!(out, "      ],")?;
            if skip.paths.len() > 3 {
                writeln!(
                    out,
                    "      \"skipped_files_omitted\": {},",
                    skip.paths.len() - 3
                )?;
            }
            writeln!(
                out,
                "      \"repair_route\": \"{}\",",
                json_escape(&skip.repair_route())
            )?;
            writeln!(out, "      \"detail\": \"{}\"", json_escape(&skip.detail()))?;
            writeln!(out, "    }}")?;
        }
        if let Some(skip) = declined {
            if !first {
                writeln!(out, "    ,")?;
            }
            writeln!(out, "    {{")?;
            writeln!(
                out,
                "      \"category\": \"{}\",",
                GeneratedRustSkip::DECLINED_CATEGORY
            )?;
            writeln!(
                out,
                "      \"declined_file_count\": {},",
                skip.declined.len()
            )?;
            writeln!(out, "      \"declined_files\": [")?;
            for (idx, file) in skip.declined.iter().take(3).enumerate() {
                let trailing = if idx + 1 == skip.declined.len().min(3) {
                    ""
                } else {
                    ","
                };
                writeln!(
                    out,
                    "        {{\"path\": \"{}\", \"reason\": \"{}\"}}{trailing}",
                    json_escape(&file.path.to_string_lossy().replace('\\', "/")),
                    json_escape(&file.reason)
                )?;
            }
            writeln!(out, "      ],")?;
            if skip.declined.len() > 3 {
                writeln!(
                    out,
                    "      \"declined_files_omitted\": {},",
                    skip.declined.len() - 3
                )?;
            }
            writeln!(
                out,
                "      \"repair_route\": \"{}\",",
                json_escape(skip.declined_repair_route())
            )?;
            writeln!(
                out,
                "      \"detail\": \"{}\"",
                json_escape(&skip.declined_detail())
            )?;
            writeln!(out, "    }}")?;
        }
        writeln!(out, "  ],")?;
    }

    if let Some(disclosure) = repo_owner_opt_outs_json(owner_opt_outs) {
        writeln!(out, "  \"owner_opt_outs\": {disclosure},")?;
    }
    writeln!(out, "  \"metrics\": {{")?;
    writeln!(out, "    \"seams_total\": {},", metrics.seams_total)?;
    if let Some(bound) = byte_bound {
        // #12153: a bounded document's metrics count the kept seams only.
        // Name that population and carry the true total beside the kept
        // count, so a reader that skips `limitations[]` is not misled.
        writeln!(out, "    \"population\": \"byte_bound_kept_seams\",")?;
        writeln!(out, "    \"population_seams_total\": {},", bound.total)?;
    }
    writeln!(
        out,
        "    \"headline_eligible\": {},",
        metrics.headline_eligible
    )?;
    let total_classes = SeamGripClass::ALL.len();
    for (idx, class) in SeamGripClass::ALL.iter().enumerate() {
        let count = metrics.count_for(*class);
        let trailing = if idx + 1 == total_classes { "" } else { "," };
        writeln!(out, "    \"{}\": {}{}", class.as_str(), count, trailing)?;
    }
    writeln!(out, "  }},")?;

    write!(out, "  \"seams\": [")?;
    let entries = seams.order.len();
    for pos in 0..entries {
        if pos == 0 {
            writeln!(out)?;
        }
        seams.with_entry(pos, |seam_json| out.write_all(seam_json.as_bytes()))?;
        if pos + 1 != entries {
            writeln!(out, ",")?;
        } else {
            writeln!(out)?;
        }
    }
    if entries != 0 {
        write!(out, "  ")?;
    }
    writeln!(out, "]")?;
    writeln!(out, "}}")?;
    out.flush()
}

/// Render a repo-exposure refusal document (#7332) for a run that never
/// analyzed. Keeps the format's own conventions: `scope: "repo"`, a
/// `run_status`/`limitations[]` pair (here `refused` with the typed refusal
/// identity as the limitation category), zeroed `metrics`, and an empty
/// `seams` array — parseable as `repo-exposure-json`, never zero bytes.
pub(crate) fn render_refusal_json(notice: &crate::core_error::RefusalNotice) -> String {
    let mut metrics = String::from("  \"metrics\": {\n");
    metrics.push_str("    \"seams_total\": 0,\n");
    metrics.push_str("    \"headline_eligible\": 0");
    for class in SeamGripClass::ALL {
        metrics.push_str(&format!(",\n    \"{}\": 0", class.as_str()));
    }
    metrics.push_str("\n  },\n");
    format!(
        "{{\n  \"schema_version\": \"{}\",\n  \"scope\": \"repo\",\n  \"run_status\": \"refused\",\n  \"limitations\": [\n    {{\n      \"category\": \"{}\",\n      \"repair_route\": \"{}\",\n      \"message\": \"{}\"\n    }}\n  ],\n{}  \"seams\": []\n}}\n",
        REPO_EXPOSURE_SCHEMA_VERSION,
        notice.identity,
        notice.repair_route,
        json_escape(&notice.message),
        metrics,
    )
}

/// The `repo-exposure-summary-json` refusal (#14499): the summary's own
/// envelope with `run_status: "refused"`, the typed limitation, zeroed
/// metrics and an empty `top_files`, so a planning consumer reads a refused
/// run rather than zero bytes or an all-clear.
pub(crate) fn render_summary_refusal_json(
    notice: &crate::core_error::RefusalNotice,
    root: &Path,
    base: Option<&str>,
    mode: &str,
) -> String {
    // The empty-inventory summary supplies every aggregate, breakdown and
    // limit field at zero, so the refused document keeps the normal shape.
    let mut value = repo_exposure_summary_json_value(&[], None, root, base, mode, &BTreeSet::new());
    if let Some(object) = value.as_object_mut() {
        object.insert("run_status".to_string(), json!("refused"));
        object.insert(
            "limitations".to_string(),
            json!([{
                "category": notice.identity,
                "repair_route": notice.repair_route,
                "message": notice.message,
            }]),
        );
    }
    match serde_json::to_string_pretty(&value) {
        Ok(mut json) => {
            json.push('\n');
            json
        }
        Err(_) => "{}\n".to_string(),
    }
}

/// Render a bounded repo exposure summary JSON.
///
/// Unlike `repo-exposure-json`, this shape deliberately omits per-seam
/// evidence arrays and nested evidence records. It is for badge, queue, and
/// large-repo planning consumers that need aggregate counts and bounded top
/// files without multi-GB payloads.
#[cfg(test)]
pub(crate) fn render_repo_exposure_summary_json(
    classified: &[ClassifiedSeam],
    root: &Path,
    base: Option<&str>,
    mode: &str,
) -> String {
    render_repo_exposure_summary_json_with_owner_opt_outs(
        classified,
        None,
        root,
        base,
        mode,
        RepoOwnerOptOuts::default(),
        &RepoSuppressedSeams::default(),
    )
}

/// [`render_repo_exposure_summary_json`] for an inventory that already
/// withheld the seams of opted-out owners (#14139): the counts exclude them
/// and a top-level `owner_opt_outs` member discloses how many, only when any
/// were withheld. A gap whose every actionable seam is in `suppressed` counts
/// as suppressed, as in the repo badge (#20382), and a top-level `warnings`
/// member names the entries that could not be applied.
pub(crate) fn render_repo_exposure_summary_json_with_owner_opt_outs(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    root: &Path,
    base: Option<&str>,
    mode: &str,
    owner_opt_outs: RepoOwnerOptOuts,
    suppressed: &RepoSuppressedSeams,
) -> String {
    let mut value = repo_exposure_summary_json_value(
        classified,
        limit_info,
        root,
        base,
        mode,
        &suppressed.seams,
    );
    if let (false, Some(object)) = (suppressed.warnings.is_empty(), value.as_object_mut()) {
        object.insert("warnings".to_string(), json!(suppressed.warnings));
    }
    if let (Some(disclosure), Some(object)) = (
        repo_owner_opt_outs_json(&owner_opt_outs),
        value.as_object_mut(),
    ) {
        object.insert("owner_opt_outs".to_string(), disclosure);
    }
    match serde_json::to_string_pretty(&value) {
        Ok(mut json) => {
            json.push('\n');
            json
        }
        Err(_) => "{}\n".to_string(),
    }
}

fn repo_exposure_summary_json_value(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    root: &Path,
    base: Option<&str>,
    mode: &str,
    suppressed_seams: &BTreeSet<String>,
) -> Value {
    let metrics = ExposureMetrics::from(classified.iter());
    let canonical_gaps = canonical_gap_identities(classified);
    let mut canonical_gap_ids = BTreeSet::<String>::new();
    let mut actionable_gap_ids = BTreeSet::<String>::new();
    let mut suppressed_gap_ids = BTreeSet::<String>::new();
    let mut raw_actionable_seam_records = 0usize;

    let mut actionability_counts = BTreeMap::<String, usize>::new();
    let mut actionable_seam_kind_counts = BTreeMap::<String, usize>::new();
    let mut gap_state_counts = BTreeMap::<String, usize>::new();
    let mut file_summaries = BTreeMap::<String, FileExposureSummary>::new();

    for entry in classified {
        let file = display_path(entry.seam.file());
        let file_summary = file_summaries.entry(file).or_default();
        file_summary.raw_seams += 1;
        increment(&mut file_summary.grip_class_counts, entry.class.as_str());
        if entry.class.is_headline_eligible() {
            file_summary.headline_eligible_seams += 1;
        }

        let canonical_gap = canonical_gaps.get(entry.seam.id());
        if let Some(gap) = canonical_gap {
            canonical_gap_ids.insert(gap.id.clone());
            file_summary.canonical_gap_ids.insert(gap.id.clone());
        }

        let record = evidence_record_for(entry, canonical_gap);
        increment(
            &mut gap_state_counts,
            record.canonical_item.gap_state.as_str(),
        );

        if let Some(gap_id) = record.canonical_item.canonical_gap_id.as_ref()
            && is_summary_actionable_canonical_item(&record.canonical_item)
        {
            raw_actionable_seam_records += 1;
            if suppressed_seams.contains(entry.seam.id().as_str()) {
                suppressed_gap_ids.insert(gap_id.clone());
                file_summary.suppressed_gap_ids.insert(gap_id.clone());
                continue;
            }
            if actionable_gap_ids.insert(gap_id.clone()) {
                increment(
                    &mut actionability_counts,
                    record.canonical_item.actionability.as_str(),
                );
                increment(&mut actionable_seam_kind_counts, entry.seam.kind().as_str());
            }
            if file_summary.actionable_gap_ids.insert(gap_id.clone()) {
                increment(
                    &mut file_summary.actionability_counts,
                    record.canonical_item.actionability.as_str(),
                );
            }
        }
    }

    let grip_class_counts = grip_class_counts_json(&metrics);
    let top_files_total = file_summaries.len();
    let mut top_files = file_summaries.into_iter().collect::<Vec<_>>();
    top_files.sort_by(|(file_a, a), (file_b, b)| {
        b.actionable_gap_ids
            .len()
            .cmp(&a.actionable_gap_ids.len())
            .then(b.headline_eligible_seams.cmp(&a.headline_eligible_seams))
            .then(b.raw_seams.cmp(&a.raw_seams))
            .then(file_a.cmp(file_b))
    });
    let top_files_json = top_files
        .iter()
        .take(MAX_TOP_FILES_SUMMARY_JSON)
        .map(|(file, summary)| {
            json!({
                "file": file,
                "raw_seams": summary.raw_seams,
                "headline_eligible_seams": summary.headline_eligible_seams,
                "canonical_gap_records": summary.canonical_gap_ids.len(),
                "unsuppressed_exposure_gaps": summary.actionable_gap_ids.len(),
                "suppressed_exposure_gaps": summary.suppressed_gap_ids.difference(&summary.actionable_gap_ids).count(),
                "reason_breakdown": {
                    "actionability": summary.actionability_counts,
                    "grip_class": summary.grip_class_counts,
                }
            })
        })
        .collect::<Vec<_>>();

    let mut limits = json!({
        "top_files_limit": MAX_TOP_FILES_SUMMARY_JSON,
        "top_files_total": top_files_total,
        "top_files_truncated": top_files_total > MAX_TOP_FILES_SUMMARY_JSON,
    });
    // #18294: a seam-capped inventory counts only the analyzed seams, so the
    // cap travels with the counts (the badge resolves the same cap to its
    // `limited` state) instead of a partial count reading as a full scan.
    if let (Some(info), Some(object)) = (limit_info, limits.as_object_mut()) {
        object.insert(
            "seam_limit".to_string(),
            json!({
                "analyzed": info.analyzed,
                "total": info.total,
                "limit_source": info.source.as_str(),
                "complete": false,
                "repair_route": repo_exposure_inventory_repair_route(&info.source),
            }),
        );
    }

    json!({
        "schema_version": REPO_EXPOSURE_SUMMARY_SCHEMA_VERSION,
        "format": "repo-exposure-summary-json",
        "tool": "ripr",
        "ripr_version": env!("CARGO_PKG_VERSION"),
        "scope": "repo",
        "basis": "canonical_actionable_gap",
        "metadata": {
            "root": display_path(root),
            "base": base,
            "head": "HEAD",
            "mode": mode,
        },
        "metrics": {
            "raw_seams": metrics.seams_total,
            "headline_eligible_seams": metrics.headline_eligible,
            "canonical_gap_records": canonical_gap_ids.len(),
            "raw_actionable_seam_records": raw_actionable_seam_records,
            "unsuppressed_exposure_gaps": actionable_gap_ids.len(),
            "suppressed_exposure_gaps": suppressed_gap_ids.difference(&actionable_gap_ids).count(),
            "grip_class": grip_class_counts.clone(),
        },
        "reason_breakdown": {
            "actionability": actionability_counts,
            "gap_state": gap_state_counts,
            "seam_kind": actionable_seam_kind_counts,
            "grip_class": grip_class_counts,
        },
        "limits": limits,
        "top_files": top_files_json,
    })
}

/// The top-level `owner_opt_outs` disclosure every repo-scope JSON format
/// shares (#14139): the withheld seam count and its reason token, the same
/// shape as the diff-scope check JSON member. `None` when nothing was
/// withheld, so the member is absent and the document unchanged.
pub(crate) fn repo_owner_opt_outs_json(owner_opt_outs: &RepoOwnerOptOuts) -> Option<Value> {
    (!owner_opt_outs.is_empty()).then(|| {
        json!({
            "withheld": owner_opt_outs.withheld(),
            "reason": owner_opt_outs.reason().as_str(),
            "seam_ids": owner_opt_outs.seam_ids,
            "owners": owner_opt_outs.owners,
        })
    })
}

/// The repo-scope Markdown disclosure line (#14139), or `None` when nothing
/// was withheld.
pub(crate) fn repo_owner_opt_outs_md(owner_opt_outs: &RepoOwnerOptOuts) -> Option<String> {
    (!owner_opt_outs.is_empty()).then(|| {
        format!(
            "Withheld by owner opt-out ({}): {} {} whose owner carries `#[mutants::skip]`; not counted above.\n",
            owner_opt_outs.reason().as_str(),
            owner_opt_outs.withheld(),
            if owner_opt_outs.withheld() == 1 { "seam" } else { "seams" },
        )
    })
}

fn is_summary_actionable_canonical_item(
    item: &crate::output::evidence_record::EvidenceRecordCanonicalItem,
) -> bool {
    item.gap_state == "actionable" && item.repair_route.is_some() && item.verify_command.is_some()
}

#[derive(Default)]
struct FileExposureSummary {
    raw_seams: usize,
    headline_eligible_seams: usize,
    suppressed_gap_ids: BTreeSet<String>,
    canonical_gap_ids: BTreeSet<String>,
    actionable_gap_ids: BTreeSet<String>,
    actionability_counts: BTreeMap<String, usize>,
    grip_class_counts: BTreeMap<String, usize>,
}

fn grip_class_counts_json(metrics: &ExposureMetrics) -> BTreeMap<String, usize> {
    SeamGripClass::ALL
        .into_iter()
        .map(|class| (class.as_str().to_string(), metrics.count_for(class)))
        .collect()
}

fn increment(counts: &mut BTreeMap<String, usize>, key: &str) {
    *counts.entry(key.to_string()).or_insert(0) += 1;
}

fn push_classified_json(
    out: &mut String,
    entry: &ClassifiedSeam,
    canonical_gap: Option<&CanonicalGapIdentity>,
    repair_start_gate: crate::output::evidence_record::RepairStartVeto<'_>,
    named_files: &mut BTreeSet<String>,
) {
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    // #6898: this hot loop renders every seam up to four times per
    // snapshot (prerender, source subject, hash pass, write pass), so it
    // writes fields straight into `out` instead of `format!` temporaries.
    // The emitted bytes are unchanged; only the intermediate allocations
    // are gone.
    out.push_str("    {\n");
    let _ = write!(out, "      \"seam_id\": \"");
    json_escape_into(out, seam.id().as_str());
    out.push_str("\",\n");
    let _ = writeln!(out, "      \"kind\": \"{}\",", seam.kind().as_str());
    let _ = write!(out, "      \"file\": \"");
    let seam_file = display_path(seam.file());
    json_escape_into(out, &seam_file);
    named_files.insert(seam_file);
    out.push_str("\",\n");
    let _ = writeln!(
        out,
        "      \"line\": {},",
        seam.span()
            .map_or(seam.display_line(), |span| span.start_line)
    );
    if let Some(span) = seam.span() {
        let _ = writeln!(out, "      \"column\": {},", span.start_column);
        let _ = writeln!(out, "      \"end_line\": {},", span.end_line);
        let _ = writeln!(out, "      \"end_column\": {},", span.end_column);
    }
    let _ = write!(out, "      \"owner\": \"");
    json_escape_into(out, seam.owner());
    out.push_str("\",\n");
    let _ = write!(out, "      \"expression\": \"");
    json_escape_into(out, seam.expression());
    out.push_str("\",\n");
    let _ = writeln!(out, "      \"grip_class\": \"{}\",", entry.class.as_str());
    let _ = writeln!(
        out,
        "      \"headline_eligible\": {},",
        entry.class.is_headline_eligible()
    );

    out.push_str("      \"evidence\": {\n");
    let _ = writeln!(
        out,
        "        \"reach\": \"{}\",",
        evidence.reach.state.as_str()
    );
    let _ = writeln!(
        out,
        "        \"activate\": \"{}\",",
        evidence.activate.state.as_str()
    );
    let _ = writeln!(
        out,
        "        \"propagate\": \"{}\",",
        evidence.propagate.state.as_str()
    );
    let _ = writeln!(
        out,
        "        \"observe\": \"{}\",",
        evidence.observe.state.as_str()
    );
    let _ = writeln!(
        out,
        "        \"discriminate\": \"{}\"",
        crate::output::gap_vocabulary::seam_discriminate_evidence_token(
            entry.class,
            &evidence.discriminate.state,
        )
    );
    out.push_str("      },\n");

    let related_total = evidence.related_tests.len();
    let related_rendered = related_total.min(MAX_RELATED_TESTS_PER_SEAM_JSON);
    let _ = writeln!(out, "      \"related_tests_total\": {related_total},");
    out.push_str("      \"related_tests\": [");
    if related_rendered > 0 {
        out.push('\n');
        for (idx, grip) in evidence
            .related_tests
            .iter()
            .take(related_rendered)
            .enumerate()
        {
            out.push_str("        {");
            let _ = write!(out, "\"name\": \"");
            json_escape_into(out, grip.test_name.as_str());
            out.push_str("\", ");
            let _ = write!(out, "\"file\": \"");
            let grip_file = display_path(&grip.file);
            json_escape_into(out, &grip_file);
            named_files.insert(grip_file);
            out.push_str("\", ");
            let _ = write!(out, "\"line\": {}, ", grip.line);
            let _ = write!(out, "\"oracle_kind\": \"{}\", ", grip.oracle_kind.as_str());
            let _ = write!(
                out,
                "\"oracle_strength\": \"{}\", ",
                grip.oracle_strength.as_str()
            );
            let _ = write!(out, "\"evidence_summary\": \"");
            json_escape_into(out, grip.evidence_summary.as_str());
            out.push_str("\", ");
            let _ = write!(
                out,
                "\"relation_reason\": \"{}\", ",
                grip.relation_reason.as_str()
            );
            let _ = write!(
                out,
                "\"relation_confidence\": \"{}\"",
                grip.relation_confidence.as_str()
            );
            out.push('}');
            if idx + 1 != related_rendered {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ");
    }
    out.push_str("],\n");

    out.push_str("      \"observed_values\": [");
    for (idx, value) in evidence.observed_values.iter().enumerate() {
        out.push('"');
        json_escape_into(out, value.value.as_str());
        out.push('"');
        if idx + 1 != evidence.observed_values.len() {
            out.push_str(", ");
        }
    }
    out.push_str("],\n");

    out.push_str("      \"missing_discriminators\": [");
    if !evidence.missing_discriminators.is_empty() {
        out.push('\n');
        for (idx, missing) in evidence.missing_discriminators.iter().enumerate() {
            let _ = write!(out, "        {{\"value\": \"");
            json_escape_into(out, missing.value.as_str());
            let _ = write!(out, "\", \"reason\": \"");
            json_escape_into(out, missing.reason.as_str());
            out.push_str("\"}");
            if idx + 1 != evidence.missing_discriminators.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ");
    }
    out.push_str("],\n");
    let record =
        evidence_record_for(entry, canonical_gap).with_repair_start_gate(entry, repair_start_gate);
    out.push_str("      \"evidence_record\": ");
    let evidence_value = evidence_record_json_value(&record);
    crate::output::gap_source_subject::named_file_candidates_in_value(&evidence_value, named_files);
    out.push_str(&evidence_value.to_string());
    out.push('\n');
    out.push_str("    }");
}

/// Next step printed when the repo inventory found nothing to analyze and no
/// language guidance applies.
const REPO_EXPOSURE_EMPTY_NEXT_STEP: &str = "\nNothing was found to analyze under this root. \
Next: point `--root` at the directory holding `Cargo.toml` (or at TypeScript or Python \
sources with that language enabled in `ripr.toml`), then run `ripr doctor --root <DIR>` \
to see what the root can analyze.\n";

/// True when a skipped-path limitation already explains why the inventory is
/// empty (every Rust path was unreadable), so "nothing to analyze, try another
/// root" would mislead.
fn limitations_explain_empty_inventory(evidence_limitations: &[AnalysisLimitation]) -> bool {
    for limitation in evidence_limitations {
        if limitation.path.is_some() {
            return true;
        }
    }
    false
}

/// Render the repo exposure Markdown report. The output uses the
/// static seam evidence vocabulary only — no runtime-mutation outcome
/// words per RIPR-SPEC-0005 § Static-Language Boundaries.
#[cfg(test)]
pub(crate) fn render_repo_exposure_md(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
) -> String {
    render_repo_exposure_md_with_generated_skip(
        classified,
        limit_info,
        ts_guidance,
        python_guidance,
        None,
        &[],
    )
}

#[cfg(test)]
pub(crate) fn render_repo_exposure_md_with_generated_skip(
    classified: &[ClassifiedSeam],
    limit_info: Option<&SeamLimitInfo>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
    evidence_limitations: &[AnalysisLimitation],
) -> String {
    render_repo_exposure_md_with_limit(
        classified,
        limit_info.map(RepoExposureLimit::Inventory),
        ts_guidance,
        python_guidance,
        generated_skip,
        evidence_limitations,
    )
}

pub(crate) fn render_repo_exposure_md_with_limit(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
    evidence_limitations: &[AnalysisLimitation],
) -> String {
    render_repo_exposure_md_with_owner_opt_outs(
        classified,
        limit_info,
        ts_guidance,
        python_guidance,
        generated_skip,
        evidence_limitations,
        RepoOwnerOptOuts::default(),
    )
}

/// [`render_repo_exposure_md_with_limit`] for an inventory that already
/// withheld the seams of opted-out owners (#14139). The summary counts
/// exclude them; one line under the table names how many were withheld.
pub(crate) fn render_repo_exposure_md_with_owner_opt_outs(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    ts_guidance: Option<&TsFullRepoGuidance>,
    python_guidance: Option<&PythonRepoExposureGuidance>,
    generated_skip: Option<&GeneratedRustSkip>,
    evidence_limitations: &[AnalysisLimitation],
    owner_opt_outs: RepoOwnerOptOuts,
) -> String {
    let metrics = ExposureMetrics::from(classified.iter());
    let mut out = String::new();
    out.push_str("# ripr repo exposure report\n\n");
    out.push_str(&format!(
        "Schema version: {}\n",
        REPO_EXPOSURE_SCHEMA_VERSION
    ));
    out.push_str("Scope: repo\n\n");

    out.push_str("## Summary\n\n");
    out.push_str("| Class | Count |\n| --- | --- |\n");
    out.push_str(&format!("| seams_total | {} |\n", metrics.seams_total));
    out.push_str(&format!(
        "| headline_eligible | {} |\n",
        metrics.headline_eligible
    ));
    for class in SeamGripClass::ALL {
        out.push_str(&format!(
            "| {} | {} |\n",
            class.as_str(),
            metrics.count_for(class)
        ));
    }
    if let Some(line) = repo_owner_opt_outs_md(&owner_opt_outs) {
        out.push('\n');
        out.push_str(&line);
    }

    let has_limitations = limit_info.is_some()
        || ts_guidance.is_some()
        || python_guidance.is_some()
        || generated_skip.is_some()
        || !evidence_limitations.is_empty();
    if has_limitations {
        out.push_str("\n## Limitations\n\n");
        // Keep the #13340 failed-pass wording for a pass-wide failure only.
        // A named path was skipped; the other paths classified normally.
        // Mirrors the JSON `limited_seam_evidence` status and pass-wide
        // `producer_failure` without discrediting readable seams.
        for limitation in evidence_limitations {
            if let Some(path) = limitation.path.as_deref() {
                let path = code_span(&prose_path_text(path));
                out.push_str(&format!(
                    "> Path skipped ({}; producer_stage: {}; scope: path): \
                     {path} was skipped; the remaining seams were classified normally.",
                    limitation.kind.as_str(),
                    limitation.producer_stage.as_str(),
                ));
            } else {
                out.push_str(&format!(
                    "> Seam evidence unavailable ({}; producer_stage: {}; scope: pass_wide): \
                     the shared test-evidence pass failed, so the counts above are not a \
                     complete inventory result and every seam carries opaque stand-in evidence.",
                    limitation.kind.as_str(),
                    limitation.producer_stage.as_str(),
                ));
            }
            if let Some(detail) = limitation.bounded_detail.as_deref() {
                out.push_str(&format!(
                    " Detail: {}.",
                    prose_path_text(detail.trim_end_matches('.'))
                ));
            }
            out.push_str(&format!(
                " Next: {}\n\n",
                prose_path_text(&limitation.recovery.detail)
            ));
        }
        // Seam-limit disclosure: emit only when a real cap fired.
        for limit in limit_info
            .into_iter()
            .flat_map(RepoExposureLimit::parts)
            .flatten()
        {
            let info = limit.info();
            let control = limit.markdown_repair_route();
            out.push_str(&format!(
                "> Partial scan: analyzed {} of {} seams (seam_limit_applied; {}).\n\n",
                info.analyzed, info.total, control,
            ));
        }
        // Emit TypeScript diff-first guidance before the empty-seams bail-out
        // so the disclosure is visible even when the inventory is empty.
        if let Some(guidance) = ts_guidance {
            out.push_str(&format!(
                "**{}** (ts_file_count: {})\n\n",
                TsFullRepoGuidance::CATEGORY,
                guidance.ts_file_count,
            ));
            out.push_str(TsFullRepoGuidance::REPAIR_ROUTE);
            out.push('\n');
            push_typescript_readiness_md(&mut out, &guidance.readiness);
        }
        if let Some(guidance) = python_guidance {
            out.push_str(&format!(
                "**{}** (python_file_count: {})\n\n",
                PythonRepoExposureGuidance::CATEGORY,
                guidance.python_file_count,
            ));
            out.push_str(PythonRepoExposureGuidance::REPAIR_ROUTE);
            out.push_str(
                "\n\nThis seam inventory does not render Python findings. \
                 Authority stays preview and advisory: no Python test execution, \
                 and no gate or badge authority.\n",
            );
        }
        if let Some(skip) = generated_skip.filter(|skip| !skip.paths.is_empty()) {
            out.push_str(&format!(
                "**{}** (skipped_file_count: {})\n\n",
                GeneratedRustSkip::CATEGORY,
                skip.paths.len(),
            ));
            out.push_str(&skip.repair_route());
            out.push('\n');
        }
        if let Some(skip) = generated_skip.filter(|skip| !skip.declined.is_empty()) {
            out.push_str(&format!(
                "**{}** (declined_file_count: {})\n\n{}.\n\n{}\n",
                GeneratedRustSkip::DECLINED_CATEGORY,
                skip.declined.len(),
                skip.declined_detail(),
                skip.declined_repair_route(),
            ));
        }
    }

    if classified.is_empty() {
        out.push_str(
            "\nNo classified seams. The repo seam inventory is empty or no \
             production seams were detected.\n",
        );
        // An empty report must still name a next step (an empty directory
        // used to end here with nothing to do). Language guidance above
        // already names its own next step.
        if ts_guidance.is_none()
            && python_guidance.is_none()
            && generated_skip.is_none()
            && !limitations_explain_empty_inventory(evidence_limitations)
        {
            out.push_str(REPO_EXPOSURE_EMPTY_NEXT_STEP);
        }
        return out;
    }

    out.push_str("\n## Top gaps\n\n");
    let mut top_gaps: Vec<&ClassifiedSeam> = classified
        .iter()
        .filter(|entry| entry.class.is_headline_eligible())
        .collect();
    top_gaps.sort_by(|a, b| {
        a.seam
            .file()
            .cmp(b.seam.file())
            .then(a.seam.display_line().cmp(&b.seam.display_line()))
            .then(a.seam.id().as_str().cmp(b.seam.id().as_str()))
    });
    if top_gaps.is_empty() {
        out.push_str(
            "No headline-eligible seams. Static seam evidence reports no \
             detected grip gaps at the moment; runtime confirmation via \
             `cargo-mutants` remains a separate calibration step.\n",
        );
        return out;
    }
    let preview = top_gaps.iter().take(50);
    for entry in preview {
        push_top_gap_md(&mut out, entry);
    }
    if top_gaps.len() > 50 {
        out.push_str(&format!(
            "\n_... {} additional headline-eligible seams omitted; see \
            `repo-exposure.json` for the full list._\n",
            top_gaps.len() - 50
        ));
    }

    out.push_str(
        "\n_This report shows static test-grip evidence for repo seams. \
        Runtime confirmation (e.g. `cargo-mutants`) is a separate \
        calibration step. Static-language constraints from RIPR-SPEC-0005 \
        still apply._\n",
    );
    out
}

fn push_top_gap_md(out: &mut String, entry: &ClassifiedSeam) {
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    // Path in a code span, like the owner line: odd names can contain
    // `[y](z)` and `*` that would otherwise render as a link or emphasis.
    // Do not fold this into #4473's prose neutralization; that owner still
    // leaves link/emphasis syntax live in headings (#4605).
    out.push_str(&format!(
        "### {}:{} {}\n\n",
        code_span(&display_path(seam.file())),
        seam.display_line(),
        seam.kind().as_str()
    ));
    out.push_str(&format!("- seam: {}\n", code_span(seam.expression())));
    out.push_str(&format!("- owner: {}\n", code_span(seam.owner())));
    out.push_str(&format!("- grip: {}\n", entry.class.as_str()));
    out.push_str("- evidence:\n");
    out.push_str(&format!("  - reach: {}\n", evidence.reach.state.as_str()));
    out.push_str(&format!(
        "  - activate: {}\n",
        evidence.activate.state.as_str()
    ));
    out.push_str(&format!(
        "  - propagate: {}\n",
        evidence.propagate.state.as_str()
    ));
    out.push_str(&format!(
        "  - observe: {}\n",
        evidence.observe.state.as_str()
    ));
    out.push_str(&format!(
        "  - discriminate: {}\n",
        crate::output::gap_vocabulary::seam_discriminate_evidence_token(
            entry.class,
            &evidence.discriminate.state,
        )
    ));

    if !evidence.related_tests.is_empty() {
        out.push_str("- related tests:\n");
        for grip in evidence.related_tests.iter().take(5) {
            out.push_str(&format!(
                "  - {} ({}, {}) · {} / {}\n",
                code_span(grip.test_name.as_str()),
                grip.oracle_kind.as_str(),
                grip.oracle_strength.as_str(),
                grip.relation_reason.as_str(),
                grip.relation_confidence.as_str()
            ));
        }
    }
    if !evidence.observed_values.is_empty() {
        out.push_str("- observed values:\n");
        for value in evidence.observed_values.iter().take(5) {
            out.push_str(&format!("  - {}\n", code_span(value.value.as_str())));
        }
    }
    if !evidence.missing_discriminators.is_empty() {
        out.push_str("- missing discriminators:\n");
        for missing in &evidence.missing_discriminators {
            out.push_str(&format!(
                "  - {} — {}\n",
                code_span(missing.value.as_str()),
                inline_prose_literal(missing.reason.as_str())
            ));
        }
    }
    out.push('\n');
}

fn push_typescript_readiness_md(out: &mut String, readiness: &TypeScriptRepoReadiness) {
    out.push_str("\nTypeScript readiness (preview, advisory)\n\n");
    out.push_str("| Signal | Value |\n| --- | --- |\n");
    out.push_str(&format!(
        "| source files | {} |\n",
        readiness.source_file_count
    ));
    out.push_str(&format!("| test files | {} |\n", readiness.test_file_count));
    out.push_str(&format!(
        "| package roots | {} |\n",
        readiness.package_root_count
    ));
    out.push_str(&format!(
        "| package confidence | {} |\n",
        table_cell_text(&readiness.package_confidence)
    ));
    out.push_str(&format!(
        "| runner status | {} |\n",
        table_cell_text(&readiness.runner_status)
    ));
    out.push_str(&format!(
        "| verify commands | {} |\n",
        readiness.verify_command_count
    ));
    out.push_str(&format!(
        "| top blocker | {} |\n",
        readiness
            .top_blocker
            .as_deref()
            .map(table_cell_text)
            .unwrap_or_else(|| "none".to_string())
    ));
    out.push_str(
        "\nThis card is root-level readiness for diff-first TypeScript preview. \
         It does not emit full-repo TypeScript seams, run TypeScript tests, or \
         create gate or badge authority.\n",
    );
}

/// Per-class metric bucket for the repo exposure report.
struct ExposureMetrics {
    seams_total: usize,
    headline_eligible: usize,
    counts: [(SeamGripClass, usize); 11],
}

impl ExposureMetrics {
    fn from<'a>(classified: impl Iterator<Item = &'a ClassifiedSeam> + Clone) -> Self {
        let mut counts: [(SeamGripClass, usize); 11] = [
            (SeamGripClass::StronglyGripped, 0),
            (SeamGripClass::WeaklyGripped, 0),
            (SeamGripClass::Ungripped, 0),
            (SeamGripClass::ReachableUnrevealed, 0),
            (SeamGripClass::ActivationUnknown, 0),
            (SeamGripClass::PropagationUnknown, 0),
            (SeamGripClass::ObservationUnknown, 0),
            (SeamGripClass::DiscriminationUnknown, 0),
            (SeamGripClass::Opaque, 0),
            (SeamGripClass::Intentional, 0),
            (SeamGripClass::Suppressed, 0),
        ];
        let mut headline_eligible = 0;
        let seams_total = classified.clone().count();
        for entry in classified {
            for bucket in counts.iter_mut() {
                if bucket.0 == entry.class {
                    bucket.1 += 1;
                    break;
                }
            }
            if entry.class.is_headline_eligible() {
                headline_eligible += 1;
            }
        }
        ExposureMetrics {
            seams_total,
            headline_eligible,
            counts,
        }
    }

    fn count_for(&self, class: SeamGripClass) -> usize {
        self.counts
            .iter()
            .find(|(c, _)| *c == class)
            .map(|(_, n)| *n)
            .unwrap_or(0)
    }
}

#[cfg(test)]
pub(crate) mod tests;
