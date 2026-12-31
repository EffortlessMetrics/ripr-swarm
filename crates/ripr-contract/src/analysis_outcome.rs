//! Versioned producer-owned analysis completeness and limitation contract.
//!
//! This module is internal until the parser and public output projections have
//! adopted the contract. Renderers must consume these typed facts rather than
//! infer completeness from empty findings or `probe_count == 0`. (#2827)

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

pub(crate) const ANALYSIS_OUTCOME_SCHEMA_VERSION: &str = "0.1";
/// The fixed claim boundary carried by every serialized analysis outcome.
pub const ANALYSIS_OUTCOME_CLAIM_BOUNDARY: &str = "Static analysis outcome only; no correctness, test-adequacy, runtime-execution, or merge-readiness claim.";
/// Maximum character count of normalized limitation and recovery detail.
pub const MAX_ANALYSIS_LIMITATION_DETAIL_CHARS: usize = 512;

/// Ends a limitation detail that was cut at the bound.
const DETAIL_CUT_MARK: &str = "...";

/// Recovery texts of the per-file "this file could not be parsed or read"
/// limitations (Rust syntax/nesting, Rust non-UTF-8, Python syntax). The
/// editor keys its parse-failure disclosure on these exact producer-owned
/// texts, so a different per-file `producer_failure` (an internal
/// classification error, a missing Python identity context) is not named a
/// parse failure (#11799).
pub const RUST_PARSE_FAILURE_RECOVERY: &str =
    "Fix the file so it parses as Rust, then re-run the analysis.";
/// Recovery text of the `rust_nesting_budget` static-limit decline. ripr
/// declined to parse the file over a static limit, so it must not read as a
/// syntax error; it does not certify the file as valid Rust either, because
/// the nesting scan runs before parsing and a syntax error can coexist
/// (#13660). The editor still marks the file (see
/// `lsp::diagnostics::limitation_is_file_parse_failure`) with this text.
pub const RUST_NESTING_BUDGET_RECOVERY: &str = "ripr declined to parse this file because it exceeds the nesting budget; split or flatten the deeply nested expression, long operator chain or `else if` chain, then re-run the analysis.";
/// Recovery text for a Rust source file that is not valid UTF-8.
pub const RUST_NOT_UTF8_RECOVERY: &str = "Save the file as UTF-8, then re-run the analysis.";
/// Recovery text for a Python source file that could not be parsed.
pub const PYTHON_PARSE_FAILURE_RECOVERY: &str =
    "Fix the file so it parses as Python, then re-run the analysis.";
/// Recovery attached to the TypeScript workspace-discovery limit. Its wire kind
/// is shared with oversized diffs, which have a different human explanation.
pub const TYPESCRIPT_DISCOVERY_LIMIT_RECOVERY: &str =
    "Raise RIPR_TS_MAX_WORKSPACE_FILES, then re-run the analysis.";
/// Recovery text for a Python source file whose syntax error sits on a
/// Python 3.14 `except A, B:` clause without parentheses (PEP 758): valid
/// Python the preview parser does not read yet, so "fix the file" would be
/// wrong advice (#17648). The editor marks the file with this text too.
pub const PYTHON_PEP758_EXCEPT_RECOVERY: &str = "The file uses Python 3.14 `except A, B:` without parentheses (PEP 758), which the preview parser does not read yet, so the file was not analyzed. `except (A, B):` is equivalent and is read; re-run the analysis after changing it, or treat this file as unanalyzed.";
/// The TypeScript/JavaScript producer reports a parse failure as a
/// `language_scope_unsupported` limitation (not a `producer_failure`), so the
/// editor keys on this text together with that kind (#13371).
pub const TYPESCRIPT_PARSE_FAILURE_RECOVERY: &str =
    "Fix the TypeScript or JavaScript parse error, then re-run the analysis.";

/// Closed completeness states established by an analysis producer.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisOutcomeKind {
    /// The input contains no selected analysis scope.
    NoScope,
    /// The selected scope contains no changed source lines.
    NoChangedLines,
    /// Changed lines exist but produced no behavioral candidate or probe.
    NoBehavioralCandidates,
    /// The behavioral scope was completely analyzed without findings.
    CompleteNoFindings,
    /// The behavioral scope was completely analyzed with findings.
    CompleteWithFindings,
    /// Only the disclosed partial scope was analyzed.
    PartialWithLimitations,
    /// A typed input limitation prevented supported analysis.
    UnsupportedInput,
    /// A producer failure prevented complete analysis.
    AnalysisFailed,
}

/// Which bytes the empty-scope diff names when a base is explicit (#12416).
///
/// MCP's committed refresh and the LSP's saved-content capture are different
/// inputs; only the default-base arms are shared verbatim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmptyScopeDiffAuthority {
    /// Committed snapshot refresh (MCP `empty_scope_hint` gate).
    CommittedSnapshot,
    /// Saved tracked worktree bytes the LSP analyzes (#3183, #5994).
    SavedWorktree,
}

impl AnalysisOutcomeKind {
    /// Stable wire label for this contract value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoScope => "no_scope",
            Self::NoChangedLines => "no_changed_lines",
            Self::NoBehavioralCandidates => "no_behavioral_candidates",
            Self::CompleteNoFindings => "complete_no_findings",
            Self::CompleteWithFindings => "complete_with_findings",
            Self::PartialWithLimitations => "partial_with_limitations",
            Self::UnsupportedInput => "unsupported_input",
            Self::AnalysisFailed => "analysis_failed",
        }
    }

    /// What the outcome means, in words, for the human `check` header. The
    /// schema value (`as_str`) is printed beside it.
    pub const fn plain_label(self) -> &'static str {
        match self {
            Self::NoScope => "nothing was in scope",
            Self::NoChangedLines => "the diff has no changed lines",
            Self::NoBehavioralCandidates => "no changed line is behavior ripr checks",
            Self::CompleteNoFindings => "no findings",
            Self::CompleteWithFindings => "findings below",
            Self::PartialWithLimitations => "limitations below",
            Self::UnsupportedInput => "the input is not supported",
            Self::AnalysisFailed => "the analysis failed",
        }
    }

    /// Whether this kind claims a complete analysis with or without findings.
    pub const fn is_complete(self) -> bool {
        matches!(
            self,
            Self::NoScope
                | Self::NoChangedLines
                | Self::NoBehavioralCandidates
                | Self::CompleteNoFindings
                | Self::CompleteWithFindings
        )
    }

    /// #12416: the empty-scope cause sentence for a snapshot whose outcome is
    /// `NoScope`, `NoChangedLines` or `NoBehavioralCandidates` with zero
    /// items. One owner for the fact wording every agent-facing projection
    /// shares. MCP's `empty_scope_hint.why` uses
    /// [`EmptyScopeDiffAuthority::CommittedSnapshot`]; LSP scope disclosure
    /// and hover use [`EmptyScopeDiffAuthority::SavedWorktree`] because the
    /// editor analyzes saved bytes, not a git commit object.
    /// `requested_base` is the base the caller's user explicitly named
    /// (`None` = the loader's default resolution).
    pub fn empty_scope_cause_sentence(
        self,
        requested_base: Option<&str>,
        authority: EmptyScopeDiffAuthority,
    ) -> String {
        match requested_base {
            Some(base) => match authority {
                EmptyScopeDiffAuthority::CommittedSnapshot => format!(
                    "the committed diff against requested base `{base}` holds no analyzable behavior change; this is not an all-clear for changes outside that diff"
                ),
                EmptyScopeDiffAuthority::SavedWorktree => format!(
                    "the saved diff against requested base `{base}` holds no analyzable behavior change; this is not an all-clear for changes outside that diff"
                ),
            },
            None => match self {
                Self::NoBehavioralCandidates => "no base was passed, so the default base was used; the diff has changed lines but none holds a behavior candidate to analyze (a different base may widen it). This is not an all-clear".to_string(),
                _ => "no base was passed, so the default base was used; when it resolves to the analyzed commit (detached HEAD, or origin/HEAD pointing at HEAD) the diff is empty and nothing was analyzed. This is not an all-clear".to_string(),
            },
        }
    }

    /// #12416: the MCP `ripr_refresh` base-widening retry route, verbatim.
    /// MCP-owned surface phrasing housed in the single wording owner so the
    /// hint cannot drift from the shared cause sentence above.
    pub const EMPTY_SCOPE_MCP_BASE_RETRY_ROUTE: &str = "retry ripr_refresh with `base` set to the revision your change branches from, for example {\"source\": \"committed\", \"base\": \"origin/main\"}";

    /// #13096: concrete retry when the default base resolved to the analyzed
    /// commit and the change under review is the last commit. Named, never
    /// inferred: the server does not silently widen the base.
    pub const EMPTY_SCOPE_MCP_LAST_COMMIT_RETRY_ROUTE: &str = "if the change under review is the last commit, retry ripr_refresh with {\"source\": \"committed\", \"base\": \"HEAD~1\"}; the server does not infer this base";

    /// #13096 worktree leg: a saved worktree diff with changed lines but no
    /// behavior candidate is most often a tests-only edit made after the
    /// production change was committed onto the base. The route names the
    /// base retry and keeps `source: "worktree"`: with `source` omitted, a
    /// checkout with no tracked edits would select committed input and
    /// change what the snapshot's repair cards are bound to. The server
    /// never infers the base.
    pub const EMPTY_SCOPE_MCP_WORKTREE_BASE_RETRY_ROUTE: &str = "if the base already includes the production change (for example only tests changed after it), retry ripr_refresh with the same worktree source and `base` set to a commit before that change, for example {\"source\": \"worktree\", \"base\": \"HEAD~1\"}; the server does not infer this base";

    /// #13096: the default-base-resolved-to-analyzed-commit causes exclude
    /// `no_behavioral_candidates`, whose diff was non-empty.
    pub const fn is_no_behavioral_candidates(self) -> bool {
        matches!(self, Self::NoBehavioralCandidates)
    }

    /// #12416: the MCP `ripr_refresh` worktree-source retry route, verbatim.
    /// Same single-owner rationale as `EMPTY_SCOPE_MCP_BASE_RETRY_ROUTE`.
    pub const EMPTY_SCOPE_MCP_SOURCE_RETRY_ROUTE: &str = "for saved uncommitted tracked edits retry with {\"source\": \"worktree\"}; repair cards and readiness are offered only when the findings and the seam inventory are shown to have consumed the same source bytes, and are withheld with the cause otherwise";

    /// #12416: whether this outcome names an empty analysis scope that a
    /// clean zero-item projection must disclose rather than let read as an
    /// all-clear. `CompleteNoFindings` and `CompleteWithFindings` are real
    /// answers and must stay silent.
    pub const fn is_empty_scope(self) -> bool {
        matches!(
            self,
            Self::NoScope | Self::NoChangedLines | Self::NoBehavioralCandidates
        )
    }
}

impl AnalysisLimitationKind {
    /// A disclosure about the shape of the change that leaves the analysis
    /// complete: the full changed scope was read (`EolOnlyChurn`,
    /// `VerificationOnlyChange`). Every other kind marks the outcome
    /// incomplete.
    pub const fn is_advisory_disclosure(self) -> bool {
        matches!(
            self,
            Self::EolOnlyChurn
                | Self::VerificationOnlyChange
                | Self::EvidenceOnlyChange
                | Self::RequestedScopeExcluded
                | Self::DeletedSourceFiles
        )
    }

    /// #13894: files the operator left out on purpose (`--path`, `--exclude`,
    /// a configured `generated_file_patterns` or preview `excluded_file_patterns`
    /// entry). The requested scope was analyzed in full, so this is an
    /// informational scope note, not a limitation: it rides on a complete
    /// outcome and the quiet `missed-txt`/`github` streams do not repeat it.
    pub const fn is_requested_scope_note(self) -> bool {
        matches!(self, Self::RequestedScopeExcluded)
    }

    /// Stable wire label for this contract value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CombinedHunkUnsupported => "combined_hunk_unsupported",
            Self::UnresolvedConflictMarkers => "unresolved_conflict_markers",
            Self::MalformedDiff => "malformed_diff",
            Self::DiffScopeOversized => "diff_scope_oversized",
            Self::LanguageAdapterUnavailable => "language_adapter_unavailable",
            Self::LanguageScopeUnsupported => "language_scope_unsupported",
            Self::ChangedFileAbsentFromWorktree => "changed_file_absent_from_worktree",
            Self::ProducerTimeout => "producer_timeout",
            Self::ProducerFailure => "producer_failure",
            Self::EolOnlyChurn => "eol_only_churn",
            Self::VerificationOnlyChange => "verification_only_change",
            Self::EvidenceOnlyChange => "evidence_only_change",
            Self::UnevaluatedCondition => "unevaluated_condition",
            Self::RequestedScopeExcluded => "requested_scope_excluded",
            Self::DeletedSourceFiles => "deleted_source_files",
        }
    }

    /// Plain words for human output; `as_str` stays the schema token.
    pub const fn plain_label(self) -> &'static str {
        match self {
            Self::CombinedHunkUnsupported => "a combined (merge) diff hunk is not supported",
            Self::UnresolvedConflictMarkers => "the diff has unresolved conflict markers",
            Self::MalformedDiff => "the diff could not be parsed",
            Self::DiffScopeOversized => "the diff is larger than the configured limit",
            Self::LanguageAdapterUnavailable => "no analyzer is available for a changed language",
            Self::LanguageScopeUnsupported => "some files were not fully analyzed",
            Self::ChangedFileAbsentFromWorktree => "a changed file is absent from the working tree",
            Self::ProducerTimeout => "the analysis ran out of time",
            Self::ProducerFailure => "part of the analysis failed",
            Self::EolOnlyChurn => "some files changed only in line endings",
            Self::VerificationOnlyChange => {
                "verifier-only contract or proof text changed; ripr does not evaluate it"
            }
            Self::EvidenceOnlyChange => {
                "every changed source file in scope is test code (test, bench or example files, inline test code, or files outside a source layout)"
            }
            Self::UnevaluatedCondition => {
                "a test or credited assertion sits under a condition static analysis cannot evaluate"
            }
            Self::RequestedScopeExcluded => "files were left out of the analysis at your request",
            Self::DeletedSourceFiles => "source files the diff also deleted were not analyzed",
        }
    }
}

impl AnalysisStage {
    /// Stable wire label for this contract value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DiffLoad => "diff_load",
            Self::DiffParse => "diff_parse",
            Self::LanguageAdapter => "language_adapter",
            Self::ProbeGeneration => "probe_generation",
            Self::FindingClassification => "finding_classification",
            Self::AnalysisPipeline => "analysis_pipeline",
        }
    }

    /// Plain words for human output; `as_str` stays the schema token.
    pub const fn plain_label(self) -> &'static str {
        match self {
            Self::DiffLoad => "reading the diff",
            Self::DiffParse => "parsing the diff",
            Self::LanguageAdapter => "language analysis",
            Self::ProbeGeneration => "change point detection",
            Self::FindingClassification => "finding classification",
            Self::AnalysisPipeline => "the analysis pipeline",
        }
    }
}

impl AnalysisRecoveryKind {
    /// Stable wire label for this contract value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NarrowDiff => "narrow_diff",
            Self::UseTwoWayDiff => "use_two_way_diff",
            Self::ResolveConflicts => "resolve_conflicts",
            Self::EnableLanguage => "enable_language",
            Self::IncreaseConfiguredLimit => "increase_configured_limit",
            Self::Retry => "retry",
            Self::InspectFailure => "inspect_failure",
            Self::DeclareHandwrittenFiles => "declare_handwritten_files",
            Self::DeclarePreviewExcludedPatterns => "declare_preview_excluded_patterns",
            Self::RenameGeneratedMarkedSource => "rename_generated_marked_source",
            Self::VerifySeparately => "verify_separately",
            Self::EditSource => "edit_source",
            Self::InspectUnindexedTests => "inspect_unindexed_tests",
        }
    }

    /// Plain words for human output; `as_str` stays the schema token.
    pub const fn plain_label(self) -> &'static str {
        match self {
            Self::NarrowDiff => "narrow the diff",
            Self::UseTwoWayDiff => "use a two-way diff",
            Self::ResolveConflicts => "resolve the conflicts",
            Self::EnableLanguage => "enable the language",
            Self::IncreaseConfiguredLimit => "raise the configured limit",
            Self::Retry => "retry",
            Self::InspectFailure => "inspect the failure",
            Self::DeclareHandwrittenFiles => "declare hand-written files",
            Self::DeclarePreviewExcludedPatterns => "declare preview exclusion patterns",
            Self::RenameGeneratedMarkedSource => "rename the generated-marked source",
            Self::VerifySeparately => "check these changes another way",
            Self::EditSource => "edit the file or diff as described",
            Self::InspectUnindexedTests => "check the tests ripr could not index",
        }
    }
}

/// The producer stage at which a limitation arose.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisStage {
    /// Loading the requested diff input.
    DiffLoad,
    /// Parsing the diff structure and changed lines.
    DiffParse,
    /// Reading language-specific source facts.
    LanguageAdapter,
    /// Generating behavioral candidates and probes.
    ProbeGeneration,
    /// Classifying the available probe evidence.
    FindingClassification,
    /// Combining producer facts in the analysis pipeline.
    AnalysisPipeline,
}

/// Typed causes and scope disclosures attached to an analysis outcome.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisLimitationKind {
    /// The diff contains a combined hunk the analyzer does not support.
    CombinedHunkUnsupported,
    /// The source contains unresolved merge-conflict markers.
    UnresolvedConflictMarkers,
    /// The diff cannot supply supported text hunks; detail identifies the cause.
    MalformedDiff,
    /// The requested diff exceeded the supported analysis scope.
    DiffScopeOversized,
    /// The required language adapter could not run.
    LanguageAdapterUnavailable,
    /// A language adapter could not support part of the selected source.
    LanguageScopeUnsupported,
    /// A changed file needed for analysis is absent from the worktree.
    ChangedFileAbsentFromWorktree,
    /// A producer did not finish within its execution deadline.
    ProducerTimeout,
    /// A producer failed while constructing analysis facts.
    ProducerFailure,
    /// #4952: a file's changed lines pair identical before/after text at the
    /// same positions, so the churn is line-ending-only. This is a
    /// disclosure about the churn shape, not an incomplete analysis — the
    /// full changed scope was read and probed — so unlike the kinds above it
    /// may ride on a complete outcome.
    EolOnlyChurn,
    /// RIPR-SPEC-0368: changed lines are verification-erased text (contract
    /// attributes such as `#[requires]`/`#[ensures]`, Creusot/Prusti ghost
    /// items and proof macros). No test can reach or observe them, so they
    /// seed no probe and no repair start. Like `EolOnlyChurn` this is a
    /// disclosure about what the changed lines are, not an incomplete
    /// analysis, so it may ride on a complete outcome.
    VerificationOnlyChange,
    /// #8714: a credited assertion sits under a branch condition static
    /// analysis cannot evaluate, so the credited oracle may never execute.
    /// The limitation content discloses conditional credit rather than
    /// unanalyzed files (#10438 reuses it for a test registered under an
    /// unevaluated `if`, which is indexed for reach but not credited), but unlike `EolOnlyChurn` this kind still marks the
    /// outcome incomplete: consumers gating on `analysis_complete` see these
    /// runs as partial (#8714 review). Letting it ride a complete outcome is
    /// a separate, consumer-visible design decision.
    UnevaluatedCondition,
    /// #13894: the operator asked for a narrower scope (`--path`, `--exclude`,
    /// configured `generated_file_patterns` or preview `excluded_file_patterns`)
    /// and the files left out are named here. The requested scope was fully
    /// analyzed, so like `EolOnlyChurn` this is an informational scope note
    /// that rides on a complete outcome; it is never a limitation. Built-in,
    /// non-configurable skips and unsupported or failed files keep their own
    /// incomplete kinds.
    RequestedScopeExcluded,
    /// #18038: every changed Rust file that could seed a probe is test, bench
    /// or example code, or a loose file outside any `src` layout. ripr reads
    /// those as test evidence for production code, not as behavior to check,
    /// so the run seeded no candidate line. Like `VerificationOnlyChange` this
    /// names why nothing was checked; the full changed scope was read, so it
    /// may ride on a complete outcome.
    EvidenceOnlyChange,
    /// #21609: the diff deleted in-scope source files beside other changes.
    /// A deleted file has no new-side code, so it seeds no probe and is never
    /// a changed file. Every file that remains was read, so this names what
    /// the result does not cover and may ride on a complete outcome. A diff
    /// that only deleted files is `no_scope` and carries no such record.
    DeletedSourceFiles,
}

/// The next action associated with a producer-owned limitation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisRecoveryKind {
    /// Select a smaller diff scope for analysis.
    NarrowDiff,
    /// Supply a supported two-way diff.
    UseTwoWayDiff,
    /// Resolve source conflicts before retrying.
    ResolveConflicts,
    /// Enable the required language adapter.
    EnableLanguage,
    /// Raise the named configured limit when appropriate.
    IncreaseConfiguredLimit,
    /// Retry the producer using the accompanying recovery detail.
    Retry,
    /// Inspect and repair the reported producer failure.
    InspectFailure,
    /// Admit an exact hand-written path past the built-in excluded-directory
    /// conventions through the language's `handwritten_files` list.
    DeclareHandwrittenFiles,
    /// Omit fixture or data paths from preview indexing through
    /// `excluded_file_patterns` (#5380).
    DeclarePreviewExcludedPatterns,
    /// A file name that marks generated code stays excluded even when its
    /// exact path is declared; the only route is renaming the file.
    RenameGeneratedMarkedSource,
    /// Nothing failed: ripr does not analyze this scope by design (a language
    /// it does not read, verifier-only text, a condition static analysis
    /// cannot evaluate), so the changes need another check, such as their
    /// own tests or the verifier the detail names (#17623).
    VerifySeparately,
    /// Nothing failed: the changed file is out of reach until the repository
    /// or the diff input changes (a module no Cargo target compiles, an
    /// unresolvable `#[path]`, a non-UTF-8 file name, a binary or Git LFS
    /// pointer source). The recovery detail names the edit (#17623).
    EditSource,
    /// Some test files register tests in shapes the language's extractor does
    /// not index (#18347). Nothing failed and a re-run cannot change it: the
    /// reader checks whether those tests exercise the change, or rewrites
    /// them in an indexed shape.
    InspectUnindexedTests,
}

/// Portable identities of the exact inputs an outcome describes.
#[derive(Clone, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct AnalysisIdentity {
    /// Stable repository identity or commitment. Absolute checkout paths do
    /// not belong in this portable identity field.
    pub repository_identity: Option<String>,
    /// Stable root identity or commitment. Absolute checkout paths do not
    /// belong in this portable identity field.
    pub root_identity: Option<String>,
    /// Identity of the effective analysis configuration, when available.
    pub config_identity: Option<String>,
    /// The resolved analysis base, when the input has one.
    pub base_revision: Option<String>,
    /// Identity of the analyzed input bytes, when available.
    pub input_identity: Option<String>,
    /// Identity of the exact source snapshot, when available.
    pub snapshot_identity: Option<String>,
    /// #3237/#3278: the immutable Git candidate subject this run
    /// analyzed, when the input was a typed subject. Additive; ordinary
    /// inputs leave it absent.
    pub git_candidate_subject: Option<GitCandidateSubjectIdentity>,
}

/// Machine-visible identity of an analyzed immutable Git candidate
/// (#3278 R3). Every field binds directly to the R2 producer's resolved
/// state — never inferred from command construction.
#[derive(Clone, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct GitCandidateSubjectIdentity {
    /// `subject_kind`: `tree_to_tree`.
    pub subject_kind: String,
    /// The resolved base tree object ID (the empty tree carries the
    /// repository's real per-format empty-tree OID).
    pub base_tree: String,
    /// The exact candidate tree object ID whose blobs were analyzed.
    pub candidate_tree: String,
    /// SHA-256 of the derived base→candidate unified diff.
    pub diff_identity: String,
}

impl AnalysisIdentity {
    fn normalize(&mut self) -> Result<(), String> {
        for (field, value) in [
            ("repository_identity", &mut self.repository_identity),
            ("root_identity", &mut self.root_identity),
            ("config_identity", &mut self.config_identity),
            ("base_revision", &mut self.base_revision),
            ("input_identity", &mut self.input_identity),
            ("snapshot_identity", &mut self.snapshot_identity),
        ] {
            normalize_optional_bounded_text(field, value)?;
        }
        if let Some(subject) = self.git_candidate_subject.as_mut() {
            for (field, value) in [
                ("subject_kind", &mut Some(subject.subject_kind.clone())),
                ("base_tree", &mut Some(subject.base_tree.clone())),
                ("candidate_tree", &mut Some(subject.candidate_tree.clone())),
                ("diff_identity", &mut Some(subject.diff_identity.clone())),
            ] {
                normalize_optional_bounded_text(field, value)?;
            }
        }
        Ok(())
    }
}

/// Counts supplied by the producer for the analyzed scope.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct AnalysisOutcomeCounts {
    /// Changed files in the analyzed input.
    pub changed_file_count: u64,
    /// Changed source lines in the analyzed input.
    pub changed_line_count: u64,
    /// Changed lines for which a behavioral candidate was produced.
    pub candidate_line_count: u64,
    /// Behavioral probes produced for the selected scope.
    pub probe_count: u64,
    /// Findings retained by the analysis producer.
    pub finding_count: u64,
}

/// A typed next action with bounded, nonempty explanatory text.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct AnalysisRecovery {
    /// The typed next action.
    pub kind: AnalysisRecoveryKind,
    /// Normalized instructions explaining that action.
    pub detail: String,
}

impl AnalysisRecovery {
    /// Validate and normalize a recovery action's explanatory text.
    pub fn new(kind: AnalysisRecoveryKind, detail: impl Into<String>) -> Result<Self, String> {
        let detail = bounded_nonempty_text("analysis recovery detail", detail.into())?;
        Ok(Self { kind, detail })
    }

    fn normalize(&mut self) -> Result<(), String> {
        self.detail = bounded_nonempty_text("analysis recovery detail", self.detail.clone())?;
        Ok(())
    }
}

/// Limitation detail for a well-formed diff with only binary or file-mode
/// changes. The schema token stays `malformed_diff`; this detail is what
/// tells the plain-word label that the diff was parsed (#15862).
pub const NON_TEXT_ONLY_DETAIL: &str = "The diff is well formed but contains only binary or file-mode changes, so no text hunk was analyzed.";

/// Plain words for a well-formed diff with only binary or mode changes.
pub(crate) const NON_TEXT_ONLY_LABEL: &str = "the diff has only binary or file-mode changes";

/// A producer-owned scope limitation with its cause and recovery.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct AnalysisLimitation {
    /// The typed cause or informational scope disclosure.
    pub kind: AnalysisLimitationKind,
    /// The stage that established this limitation.
    pub producer_stage: AnalysisStage,
    /// Repository-relative portable path. Absolute paths and parent traversal
    /// are rejected before serialization. Whitespace belongs to the filename
    /// and is preserved, including at the beginning or end.
    pub path: Option<String>,
    /// A positive measured item count, or an unmeasured value.
    pub affected_items: Option<u64>,
    /// Normalized explanatory detail, when the producer supplied it.
    pub bounded_detail: Option<String>,
    /// The producer's typed recovery action and instructions.
    pub recovery: AnalysisRecovery,
}

impl AnalysisLimitation {
    /// Create a limitation with its typed producer stage and recovery.
    pub fn new(
        kind: AnalysisLimitationKind,
        producer_stage: AnalysisStage,
        recovery: AnalysisRecovery,
    ) -> Self {
        Self {
            kind,
            producer_stage,
            path: None,
            affected_items: None,
            bounded_detail: None,
            recovery,
        }
    }

    /// Plain words for human surfaces. A well-formed binary- or mode-only
    /// diff keeps the `malformed_diff` token for schema stability but must
    /// not read "the diff could not be parsed" (#15862).
    pub fn plain_label(&self) -> &'static str {
        if self.is_non_text_only() {
            return NON_TEXT_ONLY_LABEL;
        }
        if self.kind == AnalysisLimitationKind::DiffScopeOversized
            && self.producer_stage == AnalysisStage::LanguageAdapter
            && self.recovery.kind == AnalysisRecoveryKind::IncreaseConfiguredLimit
            && self.recovery.detail == TYPESCRIPT_DISCOVERY_LIMIT_RECOVERY
        {
            return "TypeScript workspace discovery reached its scan limit";
        }
        self.kind.plain_label()
    }

    /// The one classification of a well-formed binary- or mode-only diff:
    /// the stderr zero-findings hedge and the plain-word label both key on it.
    pub fn is_non_text_only(&self) -> bool {
        self.kind == AnalysisLimitationKind::MalformedDiff
            && self.bounded_detail.as_deref() == Some(NON_TEXT_ONLY_DETAIL)
    }

    /// Attach a validated portable path without trimming filename whitespace.
    pub fn with_path(mut self, path: impl AsRef<str>) -> Result<Self, String> {
        self.path = Some(normalize_portable_analysis_path(path.as_ref())?);
        Ok(self)
    }

    /// Attach a positive measured count of affected items.
    pub fn with_affected_items(mut self, affected_items: u64) -> Result<Self, String> {
        if affected_items == 0 {
            return Err("analysis limitation affected_items must be positive; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it".to_string());
        }
        self.affected_items = Some(affected_items);
        Ok(self)
    }

    /// Attach normalized, bounded detail that does not change the typed cause.
    /// A producer's detail can quote the user's code at any length, so a longer
    /// text is cut and ends in `...`; refusing it would end the analysis and
    /// lose every finding (#22854). A serialized detail over the bound is
    /// still refused when it is read.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Result<Self, String> {
        let detail = detail.into();
        let detail = detail.trim();
        let detail = if detail.chars().count() > MAX_ANALYSIS_LIMITATION_DETAIL_CHARS {
            let kept: String = detail
                .chars()
                .take(MAX_ANALYSIS_LIMITATION_DETAIL_CHARS - DETAIL_CUT_MARK.len())
                .collect();
            format!("{kept}{DETAIL_CUT_MARK}")
        } else {
            detail.to_string()
        };
        self.bounded_detail = Some(bounded_nonempty_text("analysis limitation detail", detail)?);
        Ok(self)
    }

    fn normalize(&mut self) -> Result<(), String> {
        if let Some(path) = self.path.take() {
            self.path = Some(normalize_portable_analysis_path(&path)?);
        }
        if self.affected_items == Some(0) {
            return Err("analysis limitation affected_items must be positive; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it".to_string());
        }
        normalize_optional_bounded_text("analysis limitation detail", &mut self.bounded_detail)?;
        self.recovery.normalize()
    }
}

/// A validated outcome whose serialization carries only portable facts.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AnalysisOutcome {
    /// The version validated before accepting a serialized outcome.
    pub schema_version: String,
    /// The producer's validated completeness state.
    pub kind: AnalysisOutcomeKind,
    /// Portable identities of the exact analyzed inputs.
    pub identity: AnalysisIdentity,
    /// Counts that must agree with the completeness state.
    pub counts: AnalysisOutcomeCounts,
    /// Sorted, deduplicated limitations and scope disclosures.
    pub limitations: Vec<AnalysisLimitation>,
    /// The fixed statement limiting what this outcome proves.
    pub claim_boundary: String,
    /// Run-local producer inputs, never reconstructed from a serialized outcome.
    #[serde(skip)]
    pub check_findings_inputs: Option<CheckFindingsInputs>,
    /// Run-local mixed-language completeness view (#11272). Read only by the
    /// check JSON renderer's `language_completeness` member; never part of the
    /// serialized outcome or its identity.
    #[serde(skip)]
    pub language_view: Option<crate::analysis::language_outcome::LanguageCompletenessView>,
    /// Run-local index of the diff's changed new-side lines (#15039). Read
    /// only by the `explain`/`context` location-miss diagnosis; never part of
    /// the serialized outcome or its identity.
    #[serde(skip)]
    pub changed_lines: Option<ChangedLineIndex>,
}

/// Which new-side lines the analyzed diff added or modified, per changed
/// file (#15039). Built by the diff pipeline from the same parsed diff the
/// counts come from, so a consumer never re-derives it from Git. A file the
/// diff only removed lines from is present with no lines. It also names the
/// changed files the operator's own configuration left out of analysis, with
/// the setting that matched (#16250), and the files the diff deleted, which
/// seed no probe and are never changed files.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ChangedLineIndex {
    files: std::collections::BTreeMap<String, std::collections::BTreeSet<usize>>,
    removed_lines: std::collections::BTreeMap<String, Vec<(usize, String)>>,
    configured_exclusions: std::collections::BTreeMap<String, String>,
    deleted_files: std::collections::BTreeSet<String>,
    other_file_sections: bool,
}

impl ChangedLineIndex {
    /// Record one changed file by its stable root-relative path text.
    pub fn record(&mut self, path: String, lines: impl IntoIterator<Item = usize>) {
        self.files.entry(path).or_default().extend(lines);
    }

    /// The changed new-side lines of `path`, or `None` when the diff does
    /// not touch that file.
    pub fn lines_of(&self, path: &str) -> Option<&std::collections::BTreeSet<usize>> {
        self.files.get(path)
    }

    /// Each changed file with its changed new-side lines.
    pub fn changed_files(
        &self,
    ) -> impl Iterator<Item = (&str, &std::collections::BTreeSet<usize>)> {
        self.files
            .iter()
            .map(|(path, lines)| (path.as_str(), lines))
    }

    /// Record the removed lines of one changed file, each as its place in the
    /// new file and its text.
    pub fn record_removed_lines(
        &mut self,
        path: String,
        lines: impl IntoIterator<Item = (usize, String)>,
    ) {
        self.removed_lines.entry(path).or_default().extend(lines);
    }

    /// The removed lines of `path`, each as its place in the new file and its
    /// text. Empty when the diff removes none there.
    pub fn removed_lines_of(&self, path: &str) -> &[(usize, String)] {
        self.removed_lines.get(path).map_or(&[], Vec::as_slice)
    }

    /// Record that `setting` in the operator's configuration left the
    /// changed file `path` out of this run's analysis.
    pub fn record_configured_exclusion(&mut self, path: String, setting: String) {
        self.configured_exclusions.insert(path, setting);
    }

    /// The configuration setting that left `path` out of this run's
    /// analysis, or `None` when no configured exclusion matched it.
    pub fn configured_exclusion_of(&self, path: &str) -> Option<&str> {
        self.configured_exclusions.get(path).map(String::as_str)
    }

    /// Record that the analyzed diff deleted the file at `path` (stable
    /// root-relative path text). A deleted file has no new-side code, so it
    /// seeds no probe and is not a changed file.
    pub fn record_deleted(&mut self, path: String) {
        self.deleted_files.insert(path);
    }

    /// The files the analyzed diff deleted, in path order.
    pub fn deleted_files(&self) -> impl Iterator<Item = &str> {
        self.deleted_files.iter().map(String::as_str)
    }

    /// Record that the analyzed diff also held a file section that was not a
    /// deletion (an edit, an addition, including an empty file with no hunk,
    /// a rename, mode, submodule or symlink section), whether or not ripr
    /// reads that file.
    pub fn record_other_file_sections(&mut self) {
        self.other_file_sections = true;
    }

    /// Whether the analyzed diff deleted at least one file and held no other
    /// file section of any kind.
    pub fn is_deletion_only(&self) -> bool {
        !self.deleted_files.is_empty() && !self.other_file_sections
    }
}

/// Run-local inputs used to bind follow-up checks to the same analysis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckFindingsInputs {
    /// Identity of the effective configuration for the original run.
    pub config_identity: String,
    /// Whether unchanged tests were included in the original analysis.
    pub include_unchanged_tests: bool,
    /// The selected language set for the original run.
    pub languages: Vec<crate::domain::LanguageId>,
    /// Whether the original run consumed Perl facts.
    pub perl_facts_used: bool,
}

#[derive(Deserialize)]
struct AnalysisOutcomeWire {
    schema_version: String,
    kind: AnalysisOutcomeKind,
    identity: AnalysisIdentity,
    counts: AnalysisOutcomeCounts,
    limitations: Vec<AnalysisLimitation>,
    claim_boundary: String,
}

impl<'de> Deserialize<'de> for AnalysisOutcome {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = AnalysisOutcomeWire::deserialize(deserializer)?;
        if wire.schema_version != ANALYSIS_OUTCOME_SCHEMA_VERSION {
            return Err(D::Error::custom(format!(
                "analysis outcome schema_version must be {ANALYSIS_OUTCOME_SCHEMA_VERSION}, got {}",
                wire.schema_version
            )));
        }
        if wire.claim_boundary != ANALYSIS_OUTCOME_CLAIM_BOUNDARY {
            return Err(D::Error::custom(
                "analysis outcome claim_boundary does not match the versioned contract",
            ));
        }
        AnalysisOutcome::new(wire.kind, wire.identity, wire.counts, wire.limitations)
            .map_err(D::Error::custom)
    }
}

impl AnalysisOutcome {
    /// Normalize limitations and reject contradictory outcome claims.
    pub fn new(
        kind: AnalysisOutcomeKind,
        mut identity: AnalysisIdentity,
        counts: AnalysisOutcomeCounts,
        mut limitations: Vec<AnalysisLimitation>,
    ) -> Result<Self, String> {
        identity.normalize()?;
        for limitation in &mut limitations {
            limitation.normalize()?;
        }
        limitations.sort();
        limitations.dedup();
        validate_outcome(kind, counts, &limitations)?;
        Ok(Self {
            schema_version: ANALYSIS_OUTCOME_SCHEMA_VERSION.to_string(),
            kind,
            identity,
            counts,
            limitations,
            claim_boundary: ANALYSIS_OUTCOME_CLAIM_BOUNDARY.to_string(),
            check_findings_inputs: None,
            language_view: None,
            changed_lines: None,
        })
    }

    /// Whether any limitation is more than the requested-scope note (#13894).
    /// Quiet streams (`missed-txt`, `github`) repeat only these; the note
    /// itself stays in the JSON and human reports.
    pub fn has_advisory_limitations(&self) -> bool {
        self.limitations
            .iter()
            .any(|limitation| !limitation.kind.is_requested_scope_note())
    }

    /// Stable semantic commitment over the versioned typed outcome. The DTO
    /// contains no timestamp, duration, map, or absolute checkout path; the
    /// constructor sorts and deduplicates limitations before hashing.
    pub fn semantic_digest(&self) -> Result<String, String> {
        let bytes = serde_json::to_vec(self)
            .map_err(|error| format!("serialize analysis outcome for digest failed: {error}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"))?;
        let digest = Sha256::digest(bytes);
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in digest {
            write!(&mut hex, "{byte:02x}")
                .map_err(|error| format!("format analysis outcome digest failed: {error}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"))?;
        }
        Ok(format!("sha256:{hex}"))
    }

    /// The not-all-clear sentence for an incomplete outcome (`partial_with_limitations`,
    /// `unsupported_input`, `analysis_failed`), `None` for a complete or
    /// empty-scope one (#13562). It reuses the plain labels and the producer-owned
    /// recovery text that the human `check` limitation lines print, so an editor
    /// marker cannot drift from `ripr check`. At most
    /// `MAX_INCOMPLETE_SENTENCE_LIMITATIONS` scoping limitations are named; an
    /// advisory disclosure (`eol_only_churn`, `verification_only_change`) does not
    /// scope the analysis down and is not named.
    pub fn incomplete_scope_sentence(&self) -> Option<String> {
        if self.kind.is_complete() {
            return None;
        }
        let scoping = self
            .limitations
            .iter()
            .filter(|limitation| !limitation.kind.is_advisory_disclosure())
            .collect::<Vec<_>>();
        let mut sentence = format!(
            "the analysis is incomplete ({}), so having no findings here does not mean the changed behavior is clean.",
            self.kind.plain_label()
        );
        for limitation in scoping.iter().take(MAX_INCOMPLETE_SENTENCE_LIMITATIONS) {
            sentence.push_str(&format!(
                " Limitation: {} during {}",
                limitation.plain_label(),
                limitation.producer_stage.plain_label()
            ));
            if let Some(path) = &limitation.path {
                sentence.push_str(&format!("; file: {}", prose_path_text(path)));
            }
            if let Some(count) = limitation.affected_items {
                sentence.push_str(&format!("; affected items: {count}"));
            }
            if let Some(detail) = &limitation.bounded_detail {
                sentence.push_str(&format!("; {}", detail.trim_end_matches('.')));
            }
            sentence.push_str(&format!(
                "; recovery: {} — {}.",
                limitation.recovery.kind.plain_label(),
                limitation.recovery.detail.trim_end_matches('.')
            ));
        }
        let unnamed = scoping
            .len()
            .saturating_sub(MAX_INCOMPLETE_SENTENCE_LIMITATIONS);
        if unnamed > 0 {
            sentence.push_str(&format!(
                " {unnamed} more limitation(s) are in the full analysis outcome."
            ));
        }
        Some(sentence)
    }
}

/// Bound on the limitations one editor marker names (#13562).
pub(crate) const MAX_INCOMPLETE_SENTENCE_LIMITATIONS: usize = 3;

/// Validate a relative portable path while preserving filename whitespace.
pub fn normalize_portable_analysis_path(path: &str) -> Result<String, String> {
    // Paths are filesystem identities, not prose: trimming can name a different
    // existing file and disconnect a limitation from its admitted diff path.
    let normalized = path.replace('\\', "/");
    let without_current = normalized.trim_start_matches("./");
    let bytes = without_current.as_bytes();
    let has_drive_prefix = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if without_current.is_empty() || without_current.starts_with('/') || has_drive_prefix {
        return Err(format!(
            "analysis limitation path must be repository-relative: {path}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
        ));
    }

    let mut segments = Vec::new();
    for segment in without_current.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                return Err(format!(
                    "analysis limitation path contains parent traversal: {path}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                ));
            }
            value => segments.push(value),
        }
    }
    if segments.is_empty() {
        return Err(format!(
            "analysis limitation path has no portable segments: {path}; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
        ));
    }
    Ok(segments.join("/"))
}

fn normalize_optional_bounded_text(field: &str, value: &mut Option<String>) -> Result<(), String> {
    if let Some(current) = value.take() {
        *value = Some(bounded_nonempty_text(field, current)?);
    }
    Ok(())
}

fn bounded_nonempty_text(field: &str, value: String) -> Result<String, String> {
    let value = value.trim().to_string();
    if value.is_empty() {
        return Err(format!(
            "{field} must not be empty; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
        ));
    }
    let count = value.chars().count();
    if count > MAX_ANALYSIS_LIMITATION_DETAIL_CHARS {
        return Err(format!(
            "{field} has {count} characters; maximum is {MAX_ANALYSIS_LIMITATION_DETAIL_CHARS}"
        ));
    }
    Ok(value)
}

fn validate_outcome(
    kind: AnalysisOutcomeKind,
    counts: AnalysisOutcomeCounts,
    limitations: &[AnalysisLimitation],
) -> Result<(), String> {
    let complete_or_subject_absent = matches!(
        kind,
        AnalysisOutcomeKind::NoScope
            | AnalysisOutcomeKind::NoChangedLines
            | AnalysisOutcomeKind::NoBehavioralCandidates
            | AnalysisOutcomeKind::CompleteNoFindings
            | AnalysisOutcomeKind::CompleteWithFindings
    );
    // #4952: EolOnlyChurn (and RIPR-SPEC-0368 VerificationOnlyChange) is a
    // change-shape disclosure, not an incomplete-analysis limitation — the
    // changed scope was fully analyzed — so a complete outcome may carry
    // those, and only those. Every other kind
    // still marks the outcome incomplete.
    if complete_or_subject_absent
        && limitations
            .iter()
            .any(|limitation| !limitation.kind.is_advisory_disclosure())
    {
        return Err(format!(
            "analysis outcome {kind:?} cannot carry incomplete-analysis limitations; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
        ));
    }

    let limited_or_failed = matches!(
        kind,
        AnalysisOutcomeKind::PartialWithLimitations
            | AnalysisOutcomeKind::UnsupportedInput
            | AnalysisOutcomeKind::AnalysisFailed
    );
    if limited_or_failed && limitations.is_empty() {
        return Err(format!(
            "analysis outcome {kind:?} requires at least one typed limitation; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
        ));
    }

    match kind {
        AnalysisOutcomeKind::NoScope => {
            if counts != AnalysisOutcomeCounts::default() {
                return Err("analysis outcome NoScope requires every count to be zero; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it".to_string());
            }
        }
        AnalysisOutcomeKind::NoChangedLines => {
            if counts.changed_line_count != 0
                || counts.candidate_line_count != 0
                || counts.probe_count != 0
                || counts.finding_count != 0
            {
                return Err(
                    "analysis outcome NoChangedLines requires zero changed-line, candidate, probe, and finding counts; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                        .to_string(),
                );
            }
        }
        AnalysisOutcomeKind::NoBehavioralCandidates => {
            if counts.changed_line_count == 0
                || counts.candidate_line_count != 0
                || counts.probe_count != 0
                || counts.finding_count != 0
            {
                return Err(format!(
                    "no_behavioral_candidates requires changed lines and zero candidate, probe, and finding counts (changed_line_count={}, candidate_line_count={}, probe_count={}, finding_count={}); regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it",
                    counts.changed_line_count,
                    counts.candidate_line_count,
                    counts.probe_count,
                    counts.finding_count,
                ));
            }
        }
        AnalysisOutcomeKind::CompleteNoFindings => {
            if counts.finding_count != 0 {
                return Err("complete_no_findings requires finding_count = 0; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it".to_string());
            }
            if counts.candidate_line_count == 0 && counts.probe_count == 0 {
                return Err(
                    "complete_no_findings requires a behavioral candidate or probe subject; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it"
                        .to_string(),
                );
            }
        }
        AnalysisOutcomeKind::CompleteWithFindings => {
            if counts.finding_count == 0 {
                return Err("complete_with_findings requires finding_count > 0; regenerate the artifact with the current ripr, or report this as a ripr bug with the command that produced it".to_string());
            }
        }
        AnalysisOutcomeKind::PartialWithLimitations
        | AnalysisOutcomeKind::UnsupportedInput
        | AnalysisOutcomeKind::AnalysisFailed => {}
    }
    Ok(())
}

/// Spell a path for one line of human prose (#16494): a line break or tab in
/// a tracked file name renders as `\r`, `\n` or `\t`, so the name's tail
/// cannot print as its own line. Mirrors `ripr`'s `terminal_text::prose_path_text`,
/// which this crate cannot import; machine formats keep the raw value.
fn prose_path_text(path: &str) -> String {
    if !path.contains(['\r', '\n', '\t']) {
        return path.to_string();
    }
    path.replace('\r', "\\r")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

#[cfg(test)]
mod tests;
