/// Output renderer selection for `ripr` reports.
///
/// Most automation should prefer [`OutputFormat::Json`] for stable
/// machine-readable data. Badge and repo-inventory formats exist for specific
/// downstream integrations and may require additional artifacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    /// Bounded human-readable triage report.
    Human,
    /// Exhaustive human-readable report with every finding body.
    HumanFull,
    /// Versioned JSON report for automation.
    Json,
    /// The same versioned JSON report as [`OutputFormat::Json`], minified
    /// for machine/agent consumers (#13103). Parsed values are identical;
    /// only insignificant whitespace differs.
    JsonCompact,
    /// The same findings, verdicts and identity fields as
    /// [`OutputFormat::Json`], semantically compacted for token-priced LLM
    /// consumers: repeated prose templates in `evidence_path`/`evidence`/
    /// `missing`/`assertion_texts` become legend codes, and same-value alias
    /// fields are emitted once. The full strings are recoverable from the
    /// document-head `evidence_legend`; no finding or verdict is dropped,
    /// and the one omitted member, `finding_routes`, is documented. See
    /// `docs/OUTPUT_SCHEMA.md` "json-terse".
    JsonTerse,
    /// Unbounded `json` check findings with the producer `artifact` identity
    /// envelope (ADR 0020 amendment), so a gap-keyed verify can reject a
    /// fabricated, edited or incomplete snapshot.
    CheckFindingsJson,
    /// GitHub annotation output suitable for CI logs.
    Github,
    /// SARIF 2.1.0 report for diff-scoped static exposure Findings.
    Sarif,
    /// Minified SARIF 2.1.0 report (#13195). Parsed values match
    /// [`OutputFormat::Sarif`] exactly, including its
    /// `RIPR_SARIF_RESULTS_BYTES` bound and disclosed truncation (#13102).
    SarifCompact,
    /// Plain-text gap list (#13626): one sorted
    /// `path:line:col: <classification> <family>: <expression> -> <missing discriminator>`
    /// line per candidate-actionable, unsuppressed, non-exposed finding;
    /// nothing for exposed findings. A projection of the shared finding
    /// owner in static vocabulary; it claims no runtime mutation outcome.
    MissedTxt,
    /// Native `ripr` badge JSON (snake_case wire shape with full counts,
    /// reason counts, and policy). Consumed by tools and CI artifacts.
    BadgeJson,
    /// Shields-compatible projection for the `ripr` badge: exactly four
    /// top-level fields (`schemaVersion`, `label`, `message`, `color`).
    BadgeShields,
    /// Native `ripr+` badge JSON. Sums unsuppressed exposure gaps and
    /// unsuppressed actionable test-efficiency findings, excluding
    /// declared intent. When `target/ripr/reports/test-efficiency.json`
    /// is missing, renders a neutral badge-generator-safe response.
    BadgePlusJson,
    /// Shields-compatible projection for the `ripr+` badge.
    BadgePlusShields,
    /// Repo-scoped native `ripr` badge JSON. Renders unresolved actionable
    /// canonical repair items rather than diff-scoped `Finding` counts or
    /// seam-native inventory. Carries `scope: "repo"` and
    /// `basis: "canonical_actionable_gap"` so README/store endpoints can
    /// distinguish public repair signal from PR/diff and inventory artifacts.
    RepoBadgeJson,
    /// Repo-scoped Shields projection for the `ripr` badge. Same four
    /// fields as the diff-scoped Shields shape; native-only fields like
    /// `scope` and `basis` do not leak into Shields.
    RepoBadgeShields,
    /// Repo-scoped native `ripr+` badge JSON. Uses the same
    /// test-efficiency report as `BadgePlusJson` when present, but raw
    /// test-efficiency debt does not move the repo headline until it is
    /// lifted into the same actionable repair / verify / receipt model as
    /// canonical gaps.
    RepoBadgePlusJson,
    /// Repo-scoped Shields projection for the `ripr+` badge.
    RepoBadgePlusShields,
    /// Repo seam inventory rendered as JSON. Walks production Rust
    /// files and emits `RepoSeam` records per RIPR-SPEC-0005. Schema
    /// version is documented in `docs/OUTPUT_SCHEMA.md` under
    /// `repo-seams.json`. Independent of the diff-scoped `Findings`
    /// pipeline.
    RepoSeamsJson,
    /// Repo seam inventory rendered as Markdown for human review.
    RepoSeamsMd,
    /// Classified seam inventory rendered as a repo exposure JSON
    /// report. Adds per-seam grip class and per-class metrics on top
    /// of the seam inventory. Schema in `docs/OUTPUT_SCHEMA.md` under
    /// `repo-exposure.json`.
    RepoExposureJson,
    /// Bounded repo exposure summary rendered as JSON. Emits aggregate
    /// canonical actionable gap counts, reason breakdowns, and a capped
    /// top-file summary without per-seam evidence payloads.
    RepoExposureSummaryJson,
    /// Repo exposure report rendered as Markdown for human review.
    RepoExposureMd,
    /// SARIF 2.1.0 report for repo-scoped classified seam evidence.
    RepoSarif,
    /// Minified repo-scoped SARIF 2.1.0 report (#13195). Parsed values
    /// match [`OutputFormat::RepoSarif`] exactly, bound included (#13102).
    RepoSarifCompact,
    /// Agent-ready seam packets per RIPR-SPEC-0005 - one
    /// `write_targeted_test` packet per headline-eligible classified
    /// seam, plus conservative `inspect_static_limitation` packets for
    /// opaque seams. Schema 0.5 in `docs/OUTPUT_SCHEMA.md` section "Agent
    /// Seam Packets". Strongly-gripped, intentional, and suppressed
    /// seams emit no packet.
    AgentSeamPacketsJson,
    /// Compact, legend-free, line-oriented diff-scoped report for coding
    /// agents (#11580): verdict counts, bounded top gaps with `file:line`,
    /// missing discriminator, strongest related test and finding id, an
    /// explicit `done=`/`stop=` terminal line, and the shared `next=`
    /// command. A projection of the human triage; carries no new verdict.
    Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OutputFormatSpec {
    format: OutputFormat,
    cli_names: &'static [&'static str],
    is_repo_seam_inventory: bool,
    /// `true` for the full-repo audit-path formats (the help's
    /// "Repo-scope (full-repo analysis)" group plus
    /// `agent-seam-packets-json`): every invocation walks and classifies the
    /// whole Rust corpus, so the CLI discloses the expected cost class at
    /// invocation time (#4945). The seam-native repo badge formats joined
    /// this class when their `canonical_actionable_gap` basis moved onto the
    /// full classified inventory so it agrees with repo-exposure (#5261);
    /// the repo badge-plus measured path renders that same walk when a
    /// test-efficiency report exists (#5263 review), so it discloses too.
    is_full_repo_analysis: bool,
    /// `true` only when warm reruns of the format's walk can hit a
    /// seam-facts cache: the classified and compact-classified inventory
    /// paths (`seam_inventory.rs` `RepoSeamFactCache::at` /
    /// `::at_compact_classified`). The raw `repo-seams-*` walks rebuild the
    /// corpus index on every invocation and read no cache, so their
    /// disclosure must not promise cache-backed warm reruns (#4945 review).
    is_seam_fact_cache_backed: bool,
}

const FORMAT_SPECS: &[OutputFormatSpec] = &[
    OutputFormatSpec {
        format: OutputFormat::Human,
        cli_names: &["human", "text"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::HumanFull,
        cli_names: &["human-full", "text-full"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::Json,
        cli_names: &["json"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::JsonCompact,
        cli_names: &["json-compact"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::JsonTerse,
        cli_names: &["json-terse"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::CheckFindingsJson,
        cli_names: &["check-findings-json"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::Github,
        cli_names: &["github"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::MissedTxt,
        cli_names: &["missed-txt"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::Agent,
        cli_names: &["agent"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::Sarif,
        cli_names: &["sarif"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::SarifCompact,
        cli_names: &["sarif-compact"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::BadgeJson,
        cli_names: &["badge-json"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::BadgeShields,
        cli_names: &["badge-shields"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::BadgePlusJson,
        cli_names: &["badge-plus-json"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::BadgePlusShields,
        cli_names: &["badge-plus-shields"],
        is_full_repo_analysis: false,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: false,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoBadgeJson,
        cli_names: &["repo-badge-json"],
        // #5261: the canonical_actionable_gap basis now derives from the
        // full classified inventory so the badge cannot contradict
        // repo-exposure on the same tree; the cost disclosure follows.
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoBadgeShields,
        cli_names: &["repo-badge-shields"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoBadgePlusJson,
        cli_names: &["repo-badge-plus-json"],
        // #5263 review: the measured repo ripr+ path renders the same full
        // classified walk as repo-badge-json when a test-efficiency report
        // exists, so it discloses the same cost class; the neutral
        // missing-report path stays cheap and merely over-discloses.
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoBadgePlusShields,
        cli_names: &["repo-badge-plus-shields"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoSeamsJson,
        cli_names: &["repo-seams-json"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoSeamsMd,
        cli_names: &["repo-seams-md"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: false,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoExposureJson,
        cli_names: &["repo-exposure-json"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoExposureSummaryJson,
        cli_names: &["repo-exposure-summary-json"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoExposureMd,
        cli_names: &["repo-exposure-md"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoSarif,
        cli_names: &["repo-sarif"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::RepoSarifCompact,
        cli_names: &["repo-sarif-compact"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
    OutputFormatSpec {
        format: OutputFormat::AgentSeamPacketsJson,
        cli_names: &["agent-seam-packets-json"],
        is_full_repo_analysis: true,
        is_seam_fact_cache_backed: true,
        is_repo_seam_inventory: true,
    },
];

impl OutputFormat {
    /// Parses a CLI output format name or alias.
    pub(crate) fn parse_cli_name(value: &str) -> Option<Self> {
        FORMAT_SPECS
            .iter()
            .find_map(|spec| spec.cli_names.contains(&value).then_some(spec.format))
    }

    /// Returns the preferred CLI spelling for this output format.
    pub(crate) fn primary_cli_name(&self) -> &'static str {
        FORMAT_SPECS
            .iter()
            .find(|spec| spec.format == *self)
            .and_then(|spec| spec.cli_names.first().copied())
            .unwrap_or("unknown")
    }

    /// Every CLI name this build accepts for `--format`, in declaration
    /// order.
    ///
    /// Derived from [`FORMAT_SPECS`] so an error message can enumerate the
    /// accepted set without a second list that could drift from the parser.
    pub(crate) fn accepted_cli_names() -> Vec<&'static str> {
        FORMAT_SPECS
            .iter()
            .flat_map(|spec| spec.cli_names.iter().copied())
            .collect()
    }

    /// Returns `true` when the format targets full-repo scope rather than
    /// diff scope.
    ///
    /// Repo-scope formats use full-repo inputs. Native repo badge JSON carries
    /// `scope: "repo"` and public repo badge formats carry
    /// `basis: "canonical_actionable_gap"`. The Shields projection stays
    /// four-field for both scopes.
    pub fn is_repo_scope(&self) -> bool {
        self.is_repo_seam_inventory()
    }

    /// Returns `true` when the format renders repo seam-driven artifacts
    /// that do not consume legacy repo `Finding` output.
    ///
    /// These formats short-circuit legacy repo Finding analysis because they
    /// either walk/classify repo seams directly or render badge summaries from
    /// classified seams. Running legacy repo Finding analysis first would add
    /// cost and then be discarded.
    pub fn is_repo_seam_inventory(&self) -> bool {
        FORMAT_SPECS
            .iter()
            .find(|spec| spec.format == *self)
            .is_some_and(|spec| spec.is_repo_seam_inventory)
    }

    /// Returns `true` when the format runs the full-repo seam analysis walk:
    /// the help's "Repo-scope (full-repo analysis)" group plus
    /// `agent-seam-packets-json` and the seam-native repo badge formats
    /// (#5261). Every such invocation walks and classifies the whole
    /// analyzable Rust corpus, so these are the audit-path surfaces the CLI
    /// must disclose invocation-time cost for (#4945). The repo badge-plus
    /// formats render disk reports only and stay outside this class.
    pub(crate) fn is_full_repo_analysis(&self) -> bool {
        FORMAT_SPECS
            .iter()
            .find(|spec| spec.format == *self)
            .is_some_and(|spec| spec.is_full_repo_analysis)
    }

    /// Returns `true` for formats a program or an agent consumes rather than a
    /// person reading a terminal: the JSON, SARIF and badge documents and the
    /// compact `agent` report (#11598). With one of these on a non-terminal
    /// stderr, `ripr progress:` lines are off by default. Exhaustive on
    /// purpose: a new format must decide.
    pub(crate) fn is_machine_readable(&self) -> bool {
        match self {
            Self::Json
            | Self::JsonCompact
            | Self::JsonTerse
            | Self::CheckFindingsJson
            | Self::Sarif
            | Self::SarifCompact
            | Self::BadgeJson
            | Self::BadgeShields
            | Self::BadgePlusJson
            | Self::BadgePlusShields
            | Self::RepoBadgeJson
            | Self::RepoBadgeShields
            | Self::RepoBadgePlusJson
            | Self::RepoBadgePlusShields
            | Self::RepoSeamsJson
            | Self::RepoExposureJson
            | Self::RepoExposureSummaryJson
            | Self::RepoSarif
            | Self::RepoSarifCompact
            | Self::AgentSeamPacketsJson
            | Self::MissedTxt
            | Self::Agent => true,
            Self::Human
            | Self::HumanFull
            | Self::Github
            | Self::RepoSeamsMd
            | Self::RepoExposureMd => false,
        }
    }

    /// Returns `true` for formats whose stdout is a JSON document a caller
    /// parses as JSON: the `json` family and every `*-json` document. An
    /// explicit `--format` naming one is a JSON request, so a usage error on
    /// that run also writes the `cli_refusal` document (#11584). SARIF and
    /// the Shields endpoint projections are their own external document
    /// shapes and are not JSON requests. Exhaustive on purpose: a new format
    /// must decide.
    pub(crate) fn is_json_request(&self) -> bool {
        match self {
            Self::Json
            | Self::JsonCompact
            | Self::JsonTerse
            | Self::CheckFindingsJson
            | Self::BadgeJson
            | Self::BadgePlusJson
            | Self::RepoBadgeJson
            | Self::RepoBadgePlusJson
            | Self::RepoSeamsJson
            | Self::RepoExposureJson
            | Self::RepoExposureSummaryJson
            | Self::AgentSeamPacketsJson => true,
            Self::Human
            | Self::HumanFull
            | Self::Github
            | Self::Agent
            | Self::Sarif
            | Self::SarifCompact
            | Self::BadgeShields
            | Self::BadgePlusShields
            | Self::RepoBadgeShields
            | Self::RepoBadgePlusShields
            | Self::RepoSeamsMd
            | Self::RepoExposureMd
            | Self::RepoSarif
            | Self::RepoSarifCompact
            | Self::MissedTxt => false,
        }
    }

    /// Returns `true` only when warm reruns of the format's walk can hit a
    /// seam-facts cache: the classified and compact-classified inventory
    /// paths. The raw `repo-seams-*` walks rebuild the corpus index on every
    /// invocation and read no cache, so only this group may claim faster
    /// warm reruns (#4945 review).
    pub(crate) fn is_seam_fact_cache_backed(&self) -> bool {
        FORMAT_SPECS
            .iter()
            .find(|spec| spec.format == *self)
            .is_some_and(|spec| spec.is_seam_fact_cache_backed)
    }

    /// Invocation-time stderr disclosure naming the expected cost class for
    /// full-repo audit-path formats (#4945). One line, emitted before the run
    /// begins; honest to the measured magnitude (release notes: a cold
    /// `repo-exposure-json` run took about 76 minutes on 4 vCPUs, a warm run
    /// with the classified cache 42 seconds), without promising a wall clock.
    /// The warm-rerun clause is honest per format: only the
    /// cache-backed classified/compact-classified walks claim seam-facts
    /// cache reuse; the raw `repo-seams-*` walks disclose that every run
    /// pays the full walk (#4945 review).
    pub(crate) fn repo_audit_path_disclosure(
        &self,
        workspace_root: &std::path::Path,
    ) -> Option<String> {
        if !self.is_full_repo_analysis() {
            return None;
        }
        let warm_rerun_clause = if self.is_seam_fact_cache_backed() {
            let compact = matches!(self, OutputFormat::RepoExposureSummaryJson);
            if crate::analysis::seam_cache::RepoSeamFactCache::seam_facts_cache_has_stored_entries(
                workspace_root,
                compact,
            ) {
                "warm reruns can reuse the seam-facts cache when an entry matches this workspace state, and are much faster."
            } else {
                "no seam-facts cache present yet; the first run on this workspace pays the full walk."
            }
        } else {
            "raw seam inventory does not read the seam-facts cache, so every run pays the full walk."
        };
        Some(format!(
            "ripr: {} is the full-repo audit path: a cold run analyzes every seam in the \
             workspace and can take minutes on large repositories; {warm_rerun_clause}",
            self.primary_cli_name()
        ))
    }
}

#[cfg(test)]
mod tests;
