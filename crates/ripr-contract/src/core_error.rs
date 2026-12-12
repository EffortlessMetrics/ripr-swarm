//! Crate-internal typed error authority (#4859 / ERR1 under #2688).
//!
//! Git invocation timeout is the first migrated matchable family. Later
//! PR-sized slices add cancellation (#4860), oversized-diff (#4861),
//! check-refusal (#6834), and the sibling-command refusal families (#7331)
//! variants. Unmigrated failures travel as [`CoreError::Message`] until
//! those migrations; they are not a semantic family.
//!
//! Public CLI, JSON, and LSP text is rendered at [`Display`](fmt::Display)
//! boundaries. Semantic consumers match variants (including through
//! [`CoreError::with_context`]), not rendered prefixes. #2811 remains the
//! public/LSP projection owner: a typed timeout maps to the existing
//! `git_invocation_timeout` kind string.

use std::error::Error;
use std::fmt;

/// Public/LSP projection token for git invocation timeout (#2303 / #2811).
pub const GIT_INVOCATION_TIMEOUT_KIND: &str = "git_invocation_timeout";

/// Refusal identity for a `check --json` failure outside every named family
/// (#6834): the honest fallback, never a claim about what failed.
pub const ANALYSIS_FAILED_IDENTITY: &str = "analysis_failed";

/// Repair route for the [`ANALYSIS_FAILED_IDENTITY`] fallback.
pub const ANALYSIS_FAILED_REPAIR_ROUTE: &str = "analysis/failure";

/// Repair route for a typed git timeout inside a `check --json` refusal.
pub const GIT_TIMEOUT_REPAIR_ROUTE: &str = "analysis/git-timeout";

/// Repair sentence appended to the display text of a git invocation that
/// exceeded its deadline. It starts with a space so it follows the cause
/// sentence directly.
pub const GIT_TIMEOUT_REPAIR_GUIDANCE: &str = " Repair route: raise or disable the git deadline (0 disables it) — \
     --git-timeout SECS or RIPR_GIT_TIMEOUT=<seconds> for CLI runs, \
     RIPR_GIT_TIMEOUT in the server environment for MCP sessions, the \
     gitTimeoutMs initialization option for editor sessions — then re-run.";

/// Crate-internal error used for semantic control flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// A git invocation that was given a zero deadline, or that exceeded its
    /// cooperative deadline and was terminated.
    GitInvocationTimeout {
        /// Description of the git operation that timed out, such as a rendered
        /// command line or a label like `git root probe in <dir>`.
        operation: String,
        /// The deadline in milliseconds.
        timeout_ms: u128,
        /// Whether git was started. `false` means the deadline was zero and
        /// the process was never spawned.
        spawned: bool,
    },
    /// Cooperative analysis cancellation observed at a checkpoint (#4860).
    /// Display keeps the public `analysis cancelled: <Kind>` wording.
    AnalysisCancelled(crate::analysis::cancellation::AnalysisCancellation),
    /// A named `check` failure family (#6834). The producing branch knows
    /// which input or operation failed, so it constructs this variant
    /// directly; consumers match [`CheckFailureKind`] structurally, never
    /// message text. `detail` is the exact human diagnostic also printed on
    /// stderr, kept verbatim so typed construction never rewords prose.
    CheckFailure {
        /// The named failure family.
        kind: CheckFailureKind,
        /// The exact human diagnostic, also printed on stderr.
        detail: String,
    },
    /// Fail-closed diff-scope guard with governed limit/count/route facts (#4861).
    DiffScopeOversized(crate::diff_scope_guard::DiffScopeOversized),
    /// Unmigrated remainder. Display-only until a later family is typed.
    Message(String),
    /// Structured wrap that preserves the source kind.
    Context {
        /// Human context, rendered before the source as `context: source`.
        context: String,
        /// The wrapped error, whose kind stays matchable.
        source: Box<CoreError>,
    },
}

/// Named refusal failure families (#6834, extended #7331), in the
/// owner-ruled vocabulary.
///
/// Each kind is both the refusal `run_status`/`category`/`limitation` value
/// and the `basis`: a refusal names the limiting condition, and there is no
/// separate budget authority behind it. Scope-guard identities stay owned by
/// #4861 and are not members here. `check` producers cover the first four
/// families; the sibling `--json` commands (#7331) add their own operational
/// families so every pinned failure mode carries a discriminating identity
/// instead of the honest fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckFailureKind {
    /// The requested base revision does not resolve to a commit.
    BaseUnresolvable,
    /// The repository root cannot be worked with: not a directory, not
    /// inside a Git work tree, or a repository Git cannot read.
    RepositoryRootUnusable,
    /// `ripr.toml` (or the candidate tree's config) failed to load or parse.
    ConfigInvalid,
    /// An explicit `--suppression-policy` file is missing or malformed.
    SuppressionPolicyInvalid,
    /// A `ripr context --from` check artifact is unreadable, malformed, not
    /// written by ripr, or fails an identity/scope assertion (#7331).
    CheckArtifactUnusable,
    /// A `ripr rerun --gap-ledger` file cannot be read (#7331).
    GapLedgerUnusable,
    /// A `ripr agent packet --seam-id` names no seam in the current
    /// inventory (#7331).
    SeamIdUnknown,
    /// A `ripr agent packet|start --seam-id` names a seam the inventory has
    /// but agent policy withholds (configured off, already gripped, or not
    /// agent-visible). A typed refusal like [`Self::SeamIdUnknown`], with its
    /// own cause so callers never read "not found" for a seam they can see
    /// (#10712).
    SeamPolicyOmitted,
    /// A `ripr agent start --seam-id` names a seam the inventory has and
    /// policy permits, but the shared repair-admission gate refuses: its
    /// class (opaque or `*_unknown`) is a static limitation, not a repairable
    /// gap, or `ripr repair` reports it not repair-eligible, so no workflow
    /// can start. Not a policy decision; `agent packet` still renders its
    /// inspection packet.
    SeamNotActionable,
    /// A `--at`/`--finding`/`explain` selector matched no finding. This is
    /// usage-class, not an operational failure: the CLI keeps it prose-only
    /// (empty stdout, exit 2) instead of writing a refusal envelope, so the
    /// kind is a sentinel for that routing decision, not an envelope
    /// identity that reaches the wire.
    SelectorMiss,
    /// The `ripr check` wall-clock budget ran out before analysis finished
    /// (#5369). The run produced no findings: a refusal, never a clean pass.
    AnalysisTimeout,
    /// The shared diff parser refused part of an agent brief working set.
    DiffInputUnsupported,
    /// The `ripr check` analysis worker stopped without producing a result,
    /// almost always a panic (#11116). No findings exist: a refusal, never a
    /// clean or partial result.
    AnalysisWorkerStopped,
}

impl CheckFailureKind {
    /// Stable wire identity for the refusal envelope.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BaseUnresolvable => "base_unresolvable",
            Self::RepositoryRootUnusable => "repository_root_unusable",
            Self::ConfigInvalid => "config_invalid",
            Self::SuppressionPolicyInvalid => "suppression_policy_invalid",
            Self::CheckArtifactUnusable => "check_artifact_unusable",
            Self::GapLedgerUnusable => "gap_ledger_unusable",
            Self::SeamIdUnknown => "seam_id_unknown",
            Self::SeamPolicyOmitted => "seam_policy_omitted",
            Self::SeamNotActionable => "seam_not_actionable",
            Self::SelectorMiss => "selector_miss",
            Self::AnalysisTimeout => "analysis_timeout",
            Self::DiffInputUnsupported => "diff_input_unsupported",
            Self::AnalysisWorkerStopped => "analysis_worker_stopped",
        }
    }

    /// Stable repair route for the refusal envelope, in the
    /// existing `analysis/<kebab>` vocabulary.
    pub fn repair_route(self) -> &'static str {
        match self {
            Self::BaseUnresolvable => "analysis/base-resolution",
            Self::RepositoryRootUnusable => "analysis/repository-root",
            Self::ConfigInvalid => "analysis/config-load",
            Self::SuppressionPolicyInvalid => "analysis/suppression-policy",
            Self::CheckArtifactUnusable => "analysis/check-artifact",
            Self::GapLedgerUnusable => "analysis/gap-ledger",
            Self::SeamIdUnknown => "analysis/seam-inventory",
            Self::SeamPolicyOmitted => "analysis/seam-policy",
            Self::SeamNotActionable => "analysis/seam-limitation",
            Self::SelectorMiss => "analysis/selector",
            Self::AnalysisTimeout => "analysis/timeout",
            Self::DiffInputUnsupported => "analysis/diff-input",
            Self::AnalysisWorkerStopped => "analysis/worker-stopped",
        }
    }
}

/// Envelope projection for a `check --json` refusal (#6834): the identity,
/// repair route, and redaction duty the renderer needs, decided here so no
/// renderer matches error text or invents taxonomy.
#[derive(Debug)]
pub struct CheckRefusal {
    /// The refusal identity, such as a [`CheckFailureKind`] wire word or
    /// [`ANALYSIS_FAILED_IDENTITY`].
    pub identity: &'static str,
    /// The repair route, such as [`GIT_TIMEOUT_REPAIR_ROUTE`].
    pub repair_route: &'static str,
    /// Whether the envelope message must be the redacted config summary
    /// (`ripr::config::config_error_summary`) instead of the full
    /// diagnostic: config file contents never enter machine output
    /// (RIPR-SPEC-0007). Every other family echoes the stderr diagnostic
    /// verbatim, exactly what the caller already sees.
    pub redact_message: bool,
}

/// A fully resolved refusal for machine renderers (#7331/#7332): the typed
/// identity, the repair route, and the machine-safe message (redacted when
/// the family requires it). One shape feeds every refusal renderer — the
/// JSON envelope, SARIF notifications, GitHub annotations, and the badge /
/// repo-exposure / agent-seam-packets JSON documents — so each format's
/// refusal document carries the same branchable identity.
#[derive(Debug)]
pub struct RefusalNotice {
    /// The refusal identity, as in [`CheckRefusal::identity`].
    pub identity: &'static str,
    /// The repair route, as in [`CheckRefusal::repair_route`].
    pub repair_route: &'static str,
    /// The machine-safe message, redacted when the family requires it.
    pub message: String,
    /// The structured next step the `message` prose states (#11790), derived
    /// once here from the same redacted message every renderer prints.
    pub remedy: crate::domain::RefusalRemedy,
}

impl CoreError {
    /// Builds a [`Self::GitInvocationTimeout`].
    pub fn git_invocation_timeout(
        operation: impl Into<String>,
        timeout_ms: u128,
        spawned: bool,
    ) -> Self {
        Self::GitInvocationTimeout {
            operation: operation.into(),
            timeout_ms,
            spawned,
        }
    }

    /// Builds an unmigrated [`Self::Message`] error.
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    /// A base revision that does not resolve to a commit (#6834). `detail`
    /// is the exact human diagnostic, kept verbatim.
    pub fn base_unresolvable(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::BaseUnresolvable,
            detail: detail.into(),
        }
    }

    /// A repository root Git cannot work with (#6834). `detail` is the
    /// exact human diagnostic, kept verbatim.
    pub fn repository_root_unusable(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::RepositoryRootUnusable,
            detail: detail.into(),
        }
    }

    /// A `ripr.toml` (or candidate-tree config) that failed to load (#6834).
    /// `detail` is the exact human diagnostic, kept verbatim; the refusal
    /// renderer redacts it for machine output.
    pub fn config_invalid(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::ConfigInvalid,
            detail: detail.into(),
        }
    }

    /// An explicit suppression policy that is missing or malformed (#6834).
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn suppression_policy_invalid(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::SuppressionPolicyInvalid,
            detail: detail.into(),
        }
    }

    /// A `ripr context --from` check artifact that cannot be used (#7331).
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn check_artifact_unusable(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::CheckArtifactUnusable,
            detail: detail.into(),
        }
    }

    /// A `ripr rerun --gap-ledger` file that cannot be read (#7331).
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn gap_ledger_unusable(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::GapLedgerUnusable,
            detail: detail.into(),
        }
    }

    /// A `ripr agent packet --seam-id` that names no current seam (#7331).
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn seam_id_unknown(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::SeamIdUnknown,
            detail: detail.into(),
        }
    }

    /// A `ripr agent packet|start --seam-id` for a seam agent policy withholds
    /// (#10712). `detail` is the exact human diagnostic, kept verbatim.
    pub fn seam_policy_omitted(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::SeamPolicyOmitted,
            detail: detail.into(),
        }
    }

    /// A `ripr agent start --seam-id` the repair-admission gate refuses (#10712).
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn seam_not_actionable(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::SeamNotActionable,
            detail: detail.into(),
        }
    }

    /// A `ripr check` run that exhausted its wall-clock budget (#5369).
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn analysis_timeout(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::AnalysisTimeout,
            detail: detail.into(),
        }
    }

    /// A `ripr check` analysis worker that stopped without a result (#11116).
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn analysis_worker_stopped(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::AnalysisWorkerStopped,
            detail: detail.into(),
        }
    }

    /// A brief diff contains regions the shared parser could not examine.
    pub fn diff_input_unsupported(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::DiffInputUnsupported,
            detail: detail.into(),
        }
    }

    /// A `--at`/`--finding`/`explain` selector that matched no finding.
    /// Usage-class, not an operational refusal: the CLI routes this to
    /// prose-only output (empty stdout, exit 2), so the kind is the
    /// routing sentinel — no artifact or analysis defect is claimed.
    /// `detail` is the exact human diagnostic, kept verbatim.
    pub fn selector_miss(detail: impl Into<String>) -> Self {
        Self::CheckFailure {
            kind: CheckFailureKind::SelectorMiss,
            detail: detail.into(),
        }
    }

    /// Whether this error is the usage-class selector miss the CLI keeps
    /// prose-only instead of enveloping (#7331 review: selector misses
    /// predate and stay outside the refusal-envelope contract).
    pub fn is_selector_miss(&self) -> bool {
        self.check_failure_kind() == Some(CheckFailureKind::SelectorMiss)
    }

    /// Attach human context without dropping a typed timeout kind.
    pub fn with_context(self, context: impl fmt::Display) -> Self {
        Self::Context {
            context: context.to_string(),
            source: Box::new(self),
        }
    }

    /// Whether this error, or the error any [`Self::Context`] wraps, is a git
    /// invocation timeout.
    pub fn is_git_invocation_timeout(&self) -> bool {
        match self {
            Self::GitInvocationTimeout { .. } => true,
            Self::Context { source, .. } => source.is_git_invocation_timeout(),
            Self::AnalysisCancelled(_)
            | Self::CheckFailure { .. }
            | Self::DiffScopeOversized(_)
            | Self::Message(_) => false,
        }
    }

    /// True for a typed cancellation, including through `with_context`.
    /// Timeout is a distinct family and never reads as cancellation.
    pub fn is_analysis_cancelled(&self) -> bool {
        match self {
            Self::AnalysisCancelled(_) => true,
            Self::Context { source, .. } => source.is_analysis_cancelled(),
            Self::GitInvocationTimeout { .. }
            | Self::CheckFailure { .. }
            | Self::DiffScopeOversized(_)
            | Self::Message(_) => false,
        }
    }

    /// True for a typed diff-scope guard, including through `with_context` (#4861).
    pub fn is_diff_scope_oversized(&self) -> bool {
        self.diff_scope_oversized().is_some()
    }

    /// The originating oversized scope facts, through any context wrappers.
    pub fn diff_scope_oversized(&self) -> Option<&crate::diff_scope_guard::DiffScopeOversized> {
        match self {
            Self::DiffScopeOversized(guard) => Some(guard),
            Self::Context { source, .. } => source.diff_scope_oversized(),
            Self::GitInvocationTimeout { .. }
            | Self::AnalysisCancelled(_)
            | Self::CheckFailure { .. }
            | Self::Message(_) => None,
        }
    }

    /// The #2811 / component-outcome kind when this error is a git timeout.
    pub fn git_invocation_timeout_kind(&self) -> Option<&'static str> {
        self.is_git_invocation_timeout()
            .then_some(GIT_INVOCATION_TIMEOUT_KIND)
    }

    /// The named `check` failure family, including through `with_context`
    /// (#6834). A [`CoreError::Message`] is never a family, even when its
    /// text names one: lookalikes stay on the [`ANALYSIS_FAILED_IDENTITY`]
    /// fallback.
    pub fn check_failure_kind(&self) -> Option<CheckFailureKind> {
        match self {
            Self::CheckFailure { kind, .. } => Some(*kind),
            Self::Context { source, .. } => source.check_failure_kind(),
            Self::GitInvocationTimeout { .. }
            | Self::AnalysisCancelled(_)
            | Self::DiffScopeOversized(_)
            | Self::Message(_) => None,
        }
    }

    /// The `--json` refusal projection for this error (#6834): the named
    /// family when one is typed, the existing timeout identity for a typed
    /// timeout, and [`ANALYSIS_FAILED_IDENTITY`] for everything else
    /// (unmigrated messages, cancellation, and any future family until it
    /// is typed). Purely structural: message text is never inspected, so a
    /// diff-scope guard returns `ANALYSIS_FAILED_IDENTITY` here — the CLI routes
    /// those to the frozen scope-guard renderer first.
    pub fn check_refusal(&self) -> CheckRefusal {
        if let Some(kind) = self.check_failure_kind() {
            return CheckRefusal {
                identity: kind.as_str(),
                repair_route: kind.repair_route(),
                redact_message: matches!(kind, CheckFailureKind::ConfigInvalid),
            };
        }
        if self.is_git_invocation_timeout() {
            return CheckRefusal {
                identity: GIT_INVOCATION_TIMEOUT_KIND,
                repair_route: GIT_TIMEOUT_REPAIR_ROUTE,
                redact_message: false,
            };
        }
        CheckRefusal {
            identity: ANALYSIS_FAILED_IDENTITY,
            repair_route: ANALYSIS_FAILED_REPAIR_ROUTE,
            redact_message: false,
        }
    }

    /// The resolved refusal for machine renderers (#7331/#7332): identity and
    /// repair route from [`CoreError::check_refusal`], plus the message with
    /// the same redaction duty applied — config file contents never enter
    /// any machine output (RIPR-SPEC-0007), whatever the target format.
    pub fn refusal_notice(&self, config_error_summary: &dyn Fn(&str) -> String) -> RefusalNotice {
        let refusal = self.check_refusal();
        let message = if refusal.redact_message {
            config_error_summary(&self.to_string())
        } else {
            self.to_string()
        };
        let remedy = crate::domain::RefusalRemedy::from_prose(&message);
        RefusalNotice {
            identity: refusal.identity,
            repair_route: refusal.repair_route,
            message,
            remedy,
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GitInvocationTimeout {
                operation,
                spawned: false,
                ..
            } => write!(
                formatter,
                "{GIT_INVOCATION_TIMEOUT_KIND}: {operation} was given a zero deadline (not spawned)"
            ),
            Self::GitInvocationTimeout {
                operation,
                timeout_ms,
                spawned: true,
            } => write!(
                formatter,
                "{GIT_INVOCATION_TIMEOUT_KIND}: {operation} exceeded the {timeout_ms}ms deadline (process terminated).{}",
                GIT_TIMEOUT_REPAIR_GUIDANCE
            ),
            Self::AnalysisCancelled(cancellation) => cancellation.fmt(formatter),
            Self::DiffScopeOversized(guard) => guard.fmt(formatter),
            Self::CheckFailure { detail, .. } => formatter.write_str(detail),
            Self::Message(message) => formatter.write_str(message),
            Self::Context { context, source } => write!(formatter, "{context}: {source}"),
        }
    }
}

impl Error for CoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Context { source, .. } => Some(source.as_ref()),
            Self::GitInvocationTimeout { .. }
            | Self::AnalysisCancelled(_)
            | Self::CheckFailure { .. }
            | Self::DiffScopeOversized(_)
            | Self::Message(_) => None,
        }
    }
}

impl From<crate::diff_scope_guard::DiffScopeOversized> for CoreError {
    fn from(guard: crate::diff_scope_guard::DiffScopeOversized) -> Self {
        Self::DiffScopeOversized(guard)
    }
}

impl From<crate::analysis::cancellation::AnalysisCancellation> for CoreError {
    fn from(cancellation: crate::analysis::cancellation::AnalysisCancellation) -> Self {
        Self::AnalysisCancelled(cancellation)
    }
}

impl From<String> for CoreError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for CoreError {
    fn from(message: &str) -> Self {
        Self::Message(message.to_string())
    }
}

impl From<CoreError> for String {
    fn from(error: CoreError) -> Self {
        error.to_string()
    }
}

#[cfg(test)]
mod tests;
