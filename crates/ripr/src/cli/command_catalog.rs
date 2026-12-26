//! Typed public command catalog for RIPR CLI identity and alias parity.
//!
//! RIPR-SPEC-0184 / issue #4822 (command-discovery C1). This catalog owns
//! canonical command paths, aliases, and public/compatibility/advanced/internal
//! classification. Parser generation is not required: `CliCommand::from_parts`
//! keeps help/version dispatch, then resolves top-level spellings through this
//! catalog. Nested parsers stay in their owners; two-way tests keep them aligned.
//!
//! Out of scope for this slice (#4823/#4824/#4825): rich cost/side-effect
//! metadata, human-help rewrites, `help workflow`, and `help --json`.

use std::collections::{BTreeMap, BTreeSet};

const PARSER_TOP: &str = "cli::command";
const DISPATCH_TOP: &str = "cli::execute";
const HELP_TOP: &str = "cli::help";
const PARSER_AGENT: &str = "cli::agent";
const DISPATCH_AGENT: &str = "cli::commands::agent";
const HELP_AGENT: &str = "cli::help::agent";
const PARSER_COMMANDS: &str = "cli::commands";
const PARSER_CONFIG: &str = "cli::commands::config";
const PARSER_GATE: &str = "cli::commands::gate";
const PARSER_BASELINE: &str = "cli::commands::baseline";
const PARSER_RECEIPT: &str = "cli::commands::receipt";
const PARSER_FEEDBACK: &str = "cli::commands::feedback";
const PARSER_SWARM: &str = "cli::commands::swarm";
const PARSER_CACHE: &str = "cli::commands::cache";
const HELP_POLICY: &str = "cli::help::policy";
const HELP_REPORTS: &str = "cli::help::reports";
const HELP_SWARM: &str = "cli::help::swarm";
const HELP_PR: &str = "cli::help::pr";

#[derive(Clone, Copy)]
struct CommandOwners {
    parser: &'static str,
    dispatch: &'static str,
    help: &'static str,
}

const TOP: CommandOwners = CommandOwners {
    parser: PARSER_TOP,
    dispatch: DISPATCH_TOP,
    help: HELP_TOP,
};
const AGENT: CommandOwners = CommandOwners {
    parser: PARSER_AGENT,
    dispatch: DISPATCH_AGENT,
    help: HELP_AGENT,
};
const COMMANDS: CommandOwners = CommandOwners {
    parser: PARSER_COMMANDS,
    dispatch: DISPATCH_TOP,
    help: HELP_TOP,
};
const CONFIG: CommandOwners = CommandOwners {
    parser: PARSER_CONFIG,
    dispatch: DISPATCH_TOP,
    help: HELP_TOP,
};
const GATE: CommandOwners = CommandOwners {
    parser: PARSER_GATE,
    dispatch: DISPATCH_TOP,
    help: HELP_POLICY,
};
const BASELINE: CommandOwners = CommandOwners {
    parser: PARSER_BASELINE,
    dispatch: DISPATCH_TOP,
    help: HELP_POLICY,
};
const POLICY: CommandOwners = CommandOwners {
    parser: PARSER_COMMANDS,
    dispatch: DISPATCH_TOP,
    help: HELP_POLICY,
};
const PR: CommandOwners = CommandOwners {
    parser: PARSER_COMMANDS,
    dispatch: DISPATCH_TOP,
    help: HELP_PR,
};
const REPORTS: CommandOwners = CommandOwners {
    parser: PARSER_COMMANDS,
    dispatch: DISPATCH_TOP,
    help: HELP_REPORTS,
};
const RECEIPT: CommandOwners = CommandOwners {
    parser: PARSER_RECEIPT,
    dispatch: DISPATCH_TOP,
    help: HELP_TOP,
};
const FEEDBACK: CommandOwners = CommandOwners {
    parser: PARSER_FEEDBACK,
    dispatch: DISPATCH_TOP,
    help: HELP_TOP,
};
const SWARM: CommandOwners = CommandOwners {
    parser: PARSER_SWARM,
    dispatch: DISPATCH_TOP,
    help: HELP_SWARM,
};
const CACHE: CommandOwners = CommandOwners {
    parser: PARSER_CACHE,
    dispatch: DISPATCH_TOP,
    help: HELP_TOP,
};

/// Stable classification for a catalog row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandClass {
    Public,
    Compatibility,
    Advanced,
    Internal,
}

impl CommandClass {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Compatibility => "compatibility",
            Self::Advanced => "advanced",
            Self::Internal => "internal",
        }
    }
}

/// Whether a row is listed in the ordinary public inventory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DiscoveryPosture {
    OrdinaryPublic,
    CompatibilityAlias,
    Advanced,
    Hidden,
}

impl DiscoveryPosture {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::OrdinaryPublic => "ordinary_public",
            Self::CompatibilityAlias => "compatibility_alias",
            Self::Advanced => "advanced",
            Self::Hidden => "hidden",
        }
    }
}

/// Replacement or retirement relation for a catalog row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandRelation {
    Canonical,
    AliasOf(&'static str),
    Retired { replacement: Option<&'static str> },
}

/// Parser/dispatch family used after top-level spelling resolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandDispatch {
    Help,
    Init,
    Config,
    Pilot,
    Outcome,
    EvidenceHealth,
    ReviewComments,
    Gate,
    Baseline,
    Zero,
    Policy,
    PrLedger,
    PrComments,
    PrReview,
    CoverageGrip,
    AssistantLoop,
    FirstPr,
    FirstAction,
    Reports,
    Calibrate,
    Receipt,
    Feedback,
    Agent,
    Swarm,
    Diff,
    Check,
    Explain,
    Context,
    Doctor,
    Capabilities,
    Completions,
    Lsp,
    PrSummary,
    Annotations,
    PrEvidence,
    ImpactedEvidence,
    RiprPlus,
    Cache,
    Rerun,
    Mcp,
    Repair,
    Continue,
    Status,
}

/// One governed command identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CommandCatalogEntry {
    pub(crate) id: &'static str,
    pub(crate) path: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) class: CommandClass,
    pub(crate) dispatch: CommandDispatch,
    pub(crate) parser_owner: &'static str,
    pub(crate) dispatch_owner: &'static str,
    pub(crate) help_owner: &'static str,
    pub(crate) discovery: DiscoveryPosture,
    pub(crate) relation: CommandRelation,
}

const fn row(
    id: &'static str,
    path: &'static str,
    class: CommandClass,
    dispatch: CommandDispatch,
    owners: CommandOwners,
    discovery: DiscoveryPosture,
) -> CommandCatalogEntry {
    CommandCatalogEntry {
        id,
        path,
        aliases: &[],
        class,
        dispatch,
        parser_owner: owners.parser,
        dispatch_owner: owners.dispatch,
        help_owner: owners.help,
        discovery,
        relation: CommandRelation::Canonical,
    }
}

const fn public_top(
    id: &'static str,
    path: &'static str,
    dispatch: CommandDispatch,
) -> CommandCatalogEntry {
    row(
        id,
        path,
        CommandClass::Public,
        dispatch,
        TOP,
        DiscoveryPosture::OrdinaryPublic,
    )
}

const fn nested(
    id: &'static str,
    path: &'static str,
    class: CommandClass,
    dispatch: CommandDispatch,
    owners: CommandOwners,
    discovery: DiscoveryPosture,
) -> CommandCatalogEntry {
    row(id, path, class, dispatch, owners, discovery)
}

const fn compat_alias(
    id: &'static str,
    path: &'static str,
    canonical: &'static str,
    dispatch: CommandDispatch,
) -> CommandCatalogEntry {
    CommandCatalogEntry {
        id,
        path,
        aliases: &[],
        class: CommandClass::Compatibility,
        dispatch,
        parser_owner: TOP.parser,
        dispatch_owner: TOP.dispatch,
        help_owner: TOP.help,
        discovery: DiscoveryPosture::CompatibilityAlias,
        relation: CommandRelation::AliasOf(canonical),
    }
}

const CATALOG: &[CommandCatalogEntry] = &[
    public_top("cmd:help", "help", CommandDispatch::Help),
    public_top("cmd:init", "init", CommandDispatch::Init),
    public_top("cmd:config", "config", CommandDispatch::Config),
    nested(
        "cmd:config.show",
        "config show",
        CommandClass::Public,
        CommandDispatch::Config,
        CONFIG,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:config.validate",
        "config validate",
        CommandClass::Public,
        CommandDispatch::Config,
        CONFIG,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:pilot", "pilot", CommandDispatch::Pilot),
    public_top("cmd:outcome", "outcome", CommandDispatch::Outcome),
    public_top(
        "cmd:evidence-health",
        "evidence-health",
        CommandDispatch::EvidenceHealth,
    ),
    public_top(
        "cmd:review-comments",
        "review-comments",
        CommandDispatch::ReviewComments,
    ),
    public_top("cmd:gate", "gate", CommandDispatch::Gate),
    nested(
        "cmd:gate.evaluate",
        "gate evaluate",
        CommandClass::Public,
        CommandDispatch::Gate,
        GATE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:gate.check",
        "gate check",
        CommandClass::Public,
        CommandDispatch::Gate,
        GATE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:baseline", "baseline", CommandDispatch::Baseline),
    nested(
        "cmd:baseline.create",
        "baseline create",
        CommandClass::Public,
        CommandDispatch::Baseline,
        BASELINE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:baseline.diff",
        "baseline diff",
        CommandClass::Public,
        CommandDispatch::Baseline,
        BASELINE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:baseline.update",
        "baseline update",
        CommandClass::Public,
        CommandDispatch::Baseline,
        BASELINE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:zero", "zero", CommandDispatch::Zero),
    nested(
        "cmd:zero.status",
        "zero status",
        CommandClass::Public,
        CommandDispatch::Zero,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:policy", "policy", CommandDispatch::Policy),
    nested(
        "cmd:policy.readiness",
        "policy readiness",
        CommandClass::Public,
        CommandDispatch::Policy,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:policy.operations",
        "policy operations",
        CommandClass::Public,
        CommandDispatch::Policy,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:policy.history",
        "policy history",
        CommandClass::Public,
        CommandDispatch::Policy,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:policy.promote",
        "policy promote",
        CommandClass::Public,
        CommandDispatch::Policy,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:policy.preview-promote",
        "policy preview-promote",
        CommandClass::Public,
        CommandDispatch::Policy,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:policy.waiver-aging",
        "policy waiver-aging",
        CommandClass::Public,
        CommandDispatch::Policy,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:policy.suppression-health",
        "policy suppression-health",
        CommandClass::Public,
        CommandDispatch::Policy,
        POLICY,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:pr-ledger", "pr-ledger", CommandDispatch::PrLedger),
    nested(
        "cmd:pr-ledger.record",
        "pr-ledger record",
        CommandClass::Public,
        CommandDispatch::PrLedger,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top(
        "cmd:pr-comments",
        "pr-comments",
        CommandDispatch::PrComments,
    ),
    nested(
        "cmd:pr-comments.existing",
        "pr-comments existing",
        CommandClass::Public,
        CommandDispatch::PrComments,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:pr-comments.plan",
        "pr-comments plan",
        CommandClass::Public,
        CommandDispatch::PrComments,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:pr-comments.requests",
        "pr-comments requests",
        CommandClass::Public,
        CommandDispatch::PrComments,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:pr-comments.summary",
        "pr-comments summary",
        CommandClass::Public,
        CommandDispatch::PrComments,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:pr-review", "pr-review", CommandDispatch::PrReview),
    nested(
        "cmd:pr-review.front-panel",
        "pr-review front-panel",
        CommandClass::Public,
        CommandDispatch::PrReview,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top(
        "cmd:coverage-grip",
        "coverage-grip",
        CommandDispatch::CoverageGrip,
    ),
    nested(
        "cmd:coverage-grip.frontier",
        "coverage-grip frontier",
        CommandClass::Public,
        CommandDispatch::CoverageGrip,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top(
        "cmd:assistant-loop",
        "assistant-loop",
        CommandDispatch::AssistantLoop,
    ),
    nested(
        "cmd:assistant-loop.proof",
        "assistant-loop proof",
        CommandClass::Public,
        CommandDispatch::AssistantLoop,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:assistant-loop.health",
        "assistant-loop health",
        CommandClass::Public,
        CommandDispatch::AssistantLoop,
        PR,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:first-pr", "first-pr", CommandDispatch::FirstPr),
    compat_alias(
        "cmd:compat.start-here",
        "start-here",
        "first-pr",
        CommandDispatch::FirstPr,
    ),
    public_top(
        "cmd:first-action",
        "first-action",
        CommandDispatch::FirstAction,
    ),
    public_top("cmd:reports", "reports", CommandDispatch::Reports),
    nested(
        "cmd:reports.index",
        "reports index",
        CommandClass::Public,
        CommandDispatch::Reports,
        REPORTS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:reports.ci-packet",
        "reports ci-packet",
        CommandClass::Public,
        CommandDispatch::Reports,
        REPORTS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:reports.ci-summary",
        "reports ci-summary",
        CommandClass::Public,
        CommandDispatch::Reports,
        REPORTS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:reports.gap-ledger",
        "reports gap-ledger",
        CommandClass::Public,
        CommandDispatch::Reports,
        REPORTS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:reports.kani",
        "reports kani",
        CommandClass::Public,
        CommandDispatch::Reports,
        REPORTS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:reports.ts-limitations",
        "reports ts-limitations",
        CommandClass::Public,
        CommandDispatch::Reports,
        REPORTS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:reports.ts-false-actionable",
        "reports ts-false-actionable",
        CommandClass::Public,
        CommandDispatch::Reports,
        REPORTS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:calibrate", "calibrate", CommandDispatch::Calibrate),
    nested(
        "cmd:calibrate.cargo-mutants",
        "calibrate cargo-mutants",
        CommandClass::Public,
        CommandDispatch::Calibrate,
        COMMANDS,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:receipt", "receipt", CommandDispatch::Receipt),
    nested(
        "cmd:receipt.write",
        "receipt write",
        CommandClass::Public,
        CommandDispatch::Receipt,
        RECEIPT,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:receipt.check",
        "receipt check",
        CommandClass::Public,
        CommandDispatch::Receipt,
        RECEIPT,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:feedback", "feedback", CommandDispatch::Feedback),
    nested(
        "cmd:feedback.record",
        "feedback record",
        CommandClass::Public,
        CommandDispatch::Feedback,
        FEEDBACK,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:feedback.export",
        "feedback export",
        CommandClass::Public,
        CommandDispatch::Feedback,
        FEEDBACK,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:agent", "agent", CommandDispatch::Agent),
    // #6305: the task-first `repair` / `continue` / `status` façade is the
    // ordinary public route into the repair transaction; the `agent`
    // spellings stay supported as the advanced routes over the same
    // services.
    nested(
        "cmd:agent.repair",
        "agent repair",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.status",
        "agent status",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.start",
        "agent start",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.brief",
        "agent brief",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.packet",
        "agent packet",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.card",
        "agent card",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.stub",
        "agent stub",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.verify",
        "agent verify",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.verify-execute",
        "agent verify-execute",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.receipt",
        "agent receipt",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    nested(
        "cmd:agent.review-summary",
        "agent review-summary",
        CommandClass::Advanced,
        CommandDispatch::Agent,
        AGENT,
        DiscoveryPosture::Advanced,
    ),
    public_top("cmd:repair", "repair", CommandDispatch::Repair),
    public_top("cmd:continue", "continue", CommandDispatch::Continue),
    public_top("cmd:status", "status", CommandDispatch::Status),
    public_top("cmd:swarm", "swarm", CommandDispatch::Swarm),
    nested(
        "cmd:swarm.queue",
        "swarm queue",
        CommandClass::Public,
        CommandDispatch::Swarm,
        SWARM,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:swarm.ingest",
        "swarm ingest",
        CommandClass::Public,
        CommandDispatch::Swarm,
        SWARM,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:diff", "diff", CommandDispatch::Diff),
    public_top("cmd:check", "check", CommandDispatch::Check),
    public_top("cmd:explain", "explain", CommandDispatch::Explain),
    public_top("cmd:context", "context", CommandDispatch::Context),
    public_top("cmd:doctor", "doctor", CommandDispatch::Doctor),
    public_top(
        "cmd:capabilities",
        "capabilities",
        CommandDispatch::Capabilities,
    ),
    public_top(
        "cmd:completions",
        "completions",
        CommandDispatch::Completions,
    ),
    public_top("cmd:lsp", "lsp", CommandDispatch::Lsp),
    public_top("cmd:cache", "cache", CommandDispatch::Cache),
    nested(
        "cmd:cache.export",
        "cache export",
        CommandClass::Public,
        CommandDispatch::Cache,
        CACHE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:cache.status",
        "cache status",
        CommandClass::Public,
        CommandDispatch::Cache,
        CACHE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    nested(
        "cmd:cache.clear",
        "cache clear",
        CommandClass::Public,
        CommandDispatch::Cache,
        CACHE,
        DiscoveryPosture::OrdinaryPublic,
    ),
    public_top("cmd:pr-summary", "pr-summary", CommandDispatch::PrSummary),
    public_top(
        "cmd:annotations",
        "annotations",
        CommandDispatch::Annotations,
    ),
    public_top(
        "cmd:pr-evidence",
        "pr-evidence",
        CommandDispatch::PrEvidence,
    ),
    public_top(
        "cmd:impacted-evidence",
        "impacted-evidence",
        CommandDispatch::ImpactedEvidence,
    ),
    public_top("cmd:plus", "plus", CommandDispatch::RiprPlus),
    public_top("cmd:rerun", "rerun", CommandDispatch::Rerun),
    public_top("cmd:mcp", "mcp", CommandDispatch::Mcp),
];

/// Versioned contract identity of the governed catalog tables (C1 command
/// catalog, C2 metadata, C3 workflow catalog). A material shape change to any
/// projected row bumps this; it ships in the `help --json` document
/// (RIPR-SPEC-0190 / #4825) so machine consumers can pin the contract.
pub(crate) const CATALOG_CONTRACT_VERSION: &str = "1";

/// The governed catalog of public command identity and aliases.
pub(crate) fn catalog() -> &'static [CommandCatalogEntry] {
    let violations = catalog_violations(CATALOG);
    debug_assert!(
        violations.is_empty(),
        "command catalog integrity failed: {violations:?}"
    );
    let _ = violations;
    CATALOG
}

/// Resolve a top-level spelling (canonical path or alias) to its catalog row.
pub(crate) fn resolve_top_level(spelling: &str) -> Option<&'static CommandCatalogEntry> {
    if spelling.contains(' ') {
        return None;
    }
    catalog().iter().find(|entry| {
        !entry.path.contains(' ') && (entry.path == spelling || entry.aliases.contains(&spelling))
    })
}

/// Canonical public paths that belong in the ordinary public inventory.
#[cfg(test)]
pub(crate) fn public_inventory_paths(entries: &[CommandCatalogEntry]) -> Vec<&'static str> {
    let mut paths: Vec<&'static str> = entries
        .iter()
        .filter(|entry| {
            entry.class == CommandClass::Public
                && entry.discovery == DiscoveryPosture::OrdinaryPublic
                && matches!(entry.relation, CommandRelation::Canonical)
        })
        .map(|entry| entry.path)
        .collect();
    paths.sort_unstable();
    paths
}

/// Top-level spellings used for typo suggestions.
pub(crate) fn typo_suggestable_spellings() -> Vec<&'static str> {
    typo_suggestable_spellings_from(catalog())
}

fn typo_suggestable_spellings_from(entries: &[CommandCatalogEntry]) -> Vec<&'static str> {
    let mut spellings = BTreeSet::new();
    for entry in entries {
        if !typo_suggestable(entry) {
            continue;
        }
        if !entry.path.contains(' ') {
            spellings.insert(entry.path);
        }
        for alias in entry.aliases {
            spellings.insert(*alias);
        }
    }
    spellings.into_iter().collect()
}

/// The one nested command whose subcommand is exactly `word` (`ci-summary` ->
/// `reports ci-summary`). A word typed at the top level that is really a
/// family's subcommand deserves its full path, not a typo guess. Ambiguous
/// words (the same subcommand under several families) name nothing.
pub(crate) fn nested_route_for_subcommand(word: &str) -> Option<&'static str> {
    let mut matches = catalog().iter().filter(|entry| {
        typo_suggestable(entry)
            && entry
                .path
                .split_once(' ')
                .is_some_and(|(_, sub)| sub == word)
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first.path)
}

fn typo_suggestable(entry: &CommandCatalogEntry) -> bool {
    entry.class != CommandClass::Internal
        && !is_retired_relation(entry.relation)
        && entry.discovery != DiscoveryPosture::Hidden
}

fn is_retired_relation(relation: CommandRelation) -> bool {
    relation == CommandRelation::Retired { replacement: None }
        || matches!(
            relation,
            CommandRelation::Retired {
                replacement: Some(_)
            }
        )
}

/// Byte-stable normalized catalog text, independent of source-row order.
#[cfg(test)]
pub(crate) fn normalized_catalog_text(entries: &[CommandCatalogEntry]) -> String {
    let mut rows: Vec<&CommandCatalogEntry> = entries.iter().collect();
    rows.sort_by_key(|entry| (entry.path, entry.id));
    let mut out = String::new();
    for entry in rows {
        out.push_str(entry.id);
        out.push('\t');
        out.push_str(entry.path);
        out.push('\t');
        let mut aliases = entry.aliases.to_vec();
        aliases.sort_unstable();
        out.push_str(&aliases.join(","));
        out.push('\t');
        out.push_str(entry.class.as_str());
        out.push('\t');
        out.push_str(entry.discovery.as_str());
        out.push('\t');
        match entry.relation {
            CommandRelation::Canonical => out.push_str("canonical"),
            CommandRelation::AliasOf(canonical) => {
                out.push_str("alias_of:");
                out.push_str(canonical);
            }
            CommandRelation::Retired {
                replacement: Some(replacement),
            } => {
                out.push_str("retired:");
                out.push_str(replacement);
            }
            CommandRelation::Retired { replacement: None } => out.push_str("retired"),
        }
        out.push('\n');
    }
    out
}

/// Fail-closed catalog integrity violations.
pub(crate) fn catalog_violations(entries: &[CommandCatalogEntry]) -> Vec<String> {
    let mut violations = Vec::new();
    let mut ids = BTreeMap::<&str, usize>::new();
    let mut paths = BTreeMap::<&str, usize>::new();
    let mut spellings = BTreeMap::<&str, Vec<&str>>::new();
    let path_set: BTreeSet<&str> = entries.iter().map(|entry| entry.path).collect();

    for entry in entries {
        *ids.entry(entry.id).or_insert(0) += 1;
        *paths.entry(entry.path).or_insert(0) += 1;
        if entry.path.is_empty() || entry.path.trim() != entry.path || entry.path.contains("  ") {
            violations.push(format!(
                "catalog path {:?} is empty or not a normalized space-separated command path",
                entry.path
            ));
        }
        spellings.entry(entry.path).or_default().push(entry.id);
        for alias in entry.aliases {
            spellings.entry(*alias).or_default().push(entry.id);
            if path_set.contains(alias) {
                violations.push(format!(
                    "alias {alias:?} on {} collides with a canonical catalog path",
                    entry.id
                ));
            }
        }
        let expected = expected_discovery(entry);
        if entry.discovery != expected {
            violations.push(format!(
                "{} discovery {} does not match class {} relation {:?}",
                entry.id,
                entry.discovery.as_str(),
                entry.class.as_str(),
                expected
            ));
        }
        if let CommandRelation::AliasOf(canonical) = entry.relation {
            if !path_set.contains(canonical) {
                violations.push(format!(
                    "{} aliases unknown canonical path {canonical:?}",
                    entry.id
                ));
            }
            if canonical == entry.path {
                violations.push(format!("{} aliases itself", entry.id));
            }
        }
    }

    for (id, count) in ids {
        if count > 1 {
            violations.push(format!("duplicate catalog identity {id:?}"));
        }
    }
    for (path, count) in paths {
        if count > 1 {
            violations.push(format!("duplicate canonical path {path:?}"));
        }
    }
    for (spelling, owners) in spellings {
        if owners.len() > 1 {
            violations.push(format!(
                "alias or path collision on {spelling:?} owned by {owners:?}"
            ));
        }
    }

    violations.extend(alias_cycle_violations(entries));
    violations
}

fn expected_discovery(entry: &CommandCatalogEntry) -> DiscoveryPosture {
    match (entry.class, entry.relation) {
        (CommandClass::Internal, _) | (_, CommandRelation::Retired { .. }) => {
            DiscoveryPosture::Hidden
        }
        (_, CommandRelation::AliasOf(_)) | (CommandClass::Compatibility, _) => {
            DiscoveryPosture::CompatibilityAlias
        }
        (CommandClass::Public, CommandRelation::Canonical) => DiscoveryPosture::OrdinaryPublic,
        (CommandClass::Advanced, CommandRelation::Canonical) => DiscoveryPosture::Advanced,
    }
}

fn alias_cycle_violations(entries: &[CommandCatalogEntry]) -> Vec<String> {
    let mut by_path = BTreeMap::new();
    for entry in entries {
        by_path.insert(entry.path, entry);
    }
    let mut violations = Vec::new();
    for entry in entries {
        let CommandRelation::AliasOf(mut current) = entry.relation else {
            continue;
        };
        let mut seen = BTreeSet::from([entry.path]);
        loop {
            if !seen.insert(current) {
                violations.push(format!("alias cycle involving {} at {current:?}", entry.id));
                break;
            }
            match by_path.get(current).map(|row| row.relation) {
                Some(CommandRelation::AliasOf(next)) => current = next,
                Some(_) => break,
                None => break,
            }
        }
    }
    violations
}

/// Two-way coverage between catalog paths and parser-accepted paths.
#[cfg(test)]
pub(crate) fn two_way_path_violations(
    catalog_paths: &[&str],
    parser_paths: &[&str],
) -> Vec<String> {
    let catalog: BTreeSet<&str> = catalog_paths.iter().copied().collect();
    let parser: BTreeSet<&str> = parser_paths.iter().copied().collect();
    let mut violations = Vec::new();
    for path in catalog.difference(&parser) {
        violations.push(format!("catalog-only command path {path:?}"));
    }
    for path in parser.difference(&catalog) {
        violations.push(format!("parser-only command path {path:?}"));
    }
    violations
}

#[cfg(test)]
fn backtick_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('`') else {
            break;
        };
        tokens.push(after[..end].to_string());
        rest = &after[end + 1..];
    }
    tokens
}

/// Parse the expected-subcommand list from a parser unknown-subcommand error.
///
/// Nested family errors still use two wordings: inline `expected \`a\`, \`b\``
/// lists, and the shared `unknown_value` `Accepted: a, b.` list. The catalog
/// parity probe has to read both so a group can move to `unknown_value`
/// without dropping out of the child-set check.
#[cfg(test)]
pub(crate) fn expected_subcommands_from_unknown_error(
    message: &str,
) -> Result<Vec<String>, String> {
    if let Some(idx) = message.find("expected `") {
        return Ok(backtick_tokens(&message[idx..]));
    }
    if let Some((_, rest)) = message.split_once("Accepted: ") {
        let tokens: Vec<String> = rest
            .trim()
            .trim_end_matches('.')
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(ToString::to_string)
            .collect();
        if !tokens.is_empty() {
            return Ok(tokens);
        }
    }
    Err(format!(
        "unknown-subcommand error did not list expected tokens: {message}"
    ))
}

#[cfg(test)]
mod tests;
