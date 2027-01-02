use crate::app::agent_brief::{AGENT_BRIEF_HARD_MAX_SEAMS, DEFAULT_AGENT_BRIEF_MAX_SEAMS};
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AgentCommand {
    Help,
    StartHelp,
    BriefHelp,
    PacketHelp,
    CardHelp,
    StubHelp,
    VerifyHelp,
    VerifyExecuteHelp,
    ReceiptHelp,
    StatusHelp,
    ReviewSummaryHelp,
    RepairHelp,
    Start(AgentStartOptions),
    Brief(AgentBriefOptions),
    Packet(AgentPacketOptions),
    Card(AgentCardOptions),
    Stub(AgentStubOptions),
    Verify(AgentVerifyOptions),
    VerifyExecute(AgentVerifyExecuteOptions),
    Receipt(AgentReceiptOptions),
    Status(AgentStatusOptions),
    ReviewSummary(AgentReviewSummaryOptions),
    Repair(AgentRepairOptions),
}

use crate::app::gap_bound_repair::{GAP_BOUND_REPAIR_GAP_PREFIX, PYTHON_GAP_BOUND_PREFIX};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentStartOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8872).
    pub(super) root_explicit: bool,
    pub(super) seam_id: String,
    pub(super) out_dir: PathBuf,
    /// Emit one machine-readable JSON document (schema_version "0.1") instead
    /// of the `Wrote <path>` / `Next: <cmd>` prose lines. Opt-in only; the
    /// prose output remains the default.
    pub(super) json: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentBriefOptions {
    pub(super) line_ranges: bool,
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8902).
    pub(super) root_explicit: bool,
    pub(super) working_set: AgentBriefWorkingSet,
    pub(super) json: bool,
    pub(super) max_seams: usize,
    /// Write the document here instead of stdout; a relative path resolves
    /// against the root (#20525).
    pub(super) out: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentPacketOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8902).
    pub(super) root_explicit: bool,
    pub(super) seam_id: Option<String>,
    pub(super) gap_ledger: Option<PathBuf>,
    pub(super) gap_id: Option<String>,
    pub(super) json: bool,
    /// Write the document here instead of stdout; a relative path resolves
    /// against the root (#20525).
    pub(super) out: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentCardOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8872).
    pub(super) root_explicit: bool,
    pub(super) seam_id: String,
    /// Diff base for the card's witness pass: the `--base` given to
    /// `ripr repair` (#17670). `None` resolves the default base.
    pub(super) base: Option<String>,
    /// Emit the versioned `RepairCardV1` JSON document instead of the compact
    /// human summary. The card is the default handoff; the JSON document is
    /// the machine-readable form of the same typed fields.
    pub(super) json: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentStubOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8767).
    pub(super) root_explicit: bool,
    pub(super) selector: crate::app::test_stub::TestStubSelector,
    /// `--was`: the condition the changed comparison replaced (#21814).
    pub(super) was: Option<String>,
    /// Apply the stub to the working tree instead of only printing it.
    pub(super) write: bool,
    /// Accept the nearest gap when none is at the `--at` line (#11978).
    pub(super) nearest: bool,
    pub(super) json: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentVerifyOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8872).
    pub(super) root_explicit: bool,
    pub(super) before: PathBuf,
    pub(super) after: PathBuf,
    /// Bind the verify result to one canonical gap id (`--gap-id`): the gap
    /// must close between two `check-findings-json` snapshots.
    pub(super) gap_id: Option<String>,
    pub(super) json: bool,
    /// Write the document here instead of stdout; a relative path resolves
    /// against the root (#20525).
    pub(super) out: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentVerifyExecuteOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8902).
    pub(super) root_explicit: bool,
    pub(super) packet: PathBuf,
    pub(super) result_json: PathBuf,
    pub(super) authorize: bool,
    pub(super) cancel_after_ms: Option<u64>,
    pub(super) json: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentReceiptOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8902).
    pub(super) root_explicit: bool,
    pub(super) verify_json: PathBuf,
    pub(super) seam_id: String,
    /// Selects one repair attempt by id when several exist for the seam
    /// (#4332). Mirrors `agent repair --attempt`: the binding scan demands
    /// exactly one match across all states, so a failed attempt followed by
    /// a fresh one is otherwise permanently ambiguous.
    pub(super) attempt_id: Option<String>,
    pub(super) test_changed: Option<String>,
    pub(super) commands_run: Vec<String>,
    pub(super) json: bool,
    pub(super) out: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentStatusOptions {
    pub(super) out_dir: Option<PathBuf>,
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8872).
    pub(super) root_explicit: bool,
    pub(super) json: bool,
    /// Explicit repair-attempt store locator, resolved against `root`.
    /// `None` is the repository-local default.
    pub(super) store: Option<PathBuf>,
    /// Select exactly one attempt by ID and report its typed state,
    /// currentness, and one next or recovery action (#4798). `None` lists
    /// every attempt in the store and selects a next command only when that
    /// choice is unambiguous.
    pub(super) attempt_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentReviewSummaryOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8902).
    pub(super) root_explicit: bool,
    pub(super) json: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AgentRepairOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8872).
    pub(super) root_explicit: bool,
    pub(super) seam_id: Option<String>,
    /// Canonical TypeScript gap to start a gap-bound repair attempt from
    /// (#9103, RIPR-SPEC-0311). Exclusive with `seam_id`; before phase only.
    /// The attempt records the gap id in the manifest's seam identity slot.
    pub(super) gap_id: Option<String>,
    /// Diff base a gap-bound attempt analyzes. `ripr check` findings are
    /// diff-scoped, so the base is recorded for the later after phase.
    /// The task-first facade also carries its selection base here so the
    /// seam admission check reads the same comparison.
    pub(super) base: Option<String>,
    pub(super) attempt_id: Option<String>,
    pub(super) phase: AgentRepairPhase,
    /// Optional digest-bound reference into the accepted Python repair-trust
    /// selection manifest (#3568). Present only with the explicit trust flags
    /// and only for the before phase; the after phase consumes the retained
    /// binding artifact instead.
    pub(super) python_repair_trust:
        Option<crate::app::python_repair_binding::PythonRepairTrustSelection>,
    /// Explicit operator/agent edit authorization. Both signals are required
    /// together whenever a trust binding is prepared or re-verified.
    pub(super) edit_authorization: crate::app::python_repair_binding::EditAuthorization,
    /// Explicit operator/agent verification authorization (#3570). Both
    /// signals are required together for the verify phase; the phase
    /// re-affirms the retained binding's authority against it.
    pub(super) verify_authorization: crate::app::python_repair_verification::VerifyAuthorization,
    /// Request the rollback proof as part of the verify phase (#3570).
    pub(super) verify_rollback: bool,
    /// `--test-result <path>` (#13203 slice B): a caller-supplied focused
    /// `cargo test` result that the after phase validates and records. After
    /// phase only; ripr never runs the tests itself.
    pub(super) test_result: Option<PathBuf>,
    /// Explicit repair-attempt store locator, resolved against `root`.
    /// `None` is the repository-local default and keeps next-command bytes
    /// compatible.
    pub(super) store: Option<PathBuf>,
    /// Print the phase's JSON document on stdout. Without it stdout carries
    /// a short human summary and the documents stay in their artifact files,
    /// the same split `ripr agent status` uses.
    pub(super) json: bool,
    /// `ripr repair --quiet` / `ripr continue --quiet` (#11598): drop the
    /// phase's progress narration and `wrote <path>` lines. `RIPR_QUIET`
    /// does the same without the flag. Results and refusal prose always print.
    pub(super) quiet: bool,
    /// Started through the `ripr repair <item>` façade (#14394): a refusal
    /// that names a restart names that spelling, not `ripr agent repair`.
    pub(super) facade_start: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AgentRepairPhase {
    Before,
    After,
    Verify,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AgentBriefWorkingSet {
    Diff(PathBuf),
    Base(String),
    Files(Vec<PathBuf>),
    SeamId(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WorkingSetCandidate {
    Diff(PathBuf),
    Base(String),
    Files(Vec<PathBuf>),
    SeamId(String),
}

impl WorkingSetCandidate {
    fn into_working_set(self) -> AgentBriefWorkingSet {
        match self {
            Self::Diff(path) => AgentBriefWorkingSet::Diff(path),
            Self::Base(base) => AgentBriefWorkingSet::Base(base),
            Self::Files(paths) => AgentBriefWorkingSet::Files(paths),
            Self::SeamId(seam_id) => AgentBriefWorkingSet::SeamId(seam_id),
        }
    }
}

pub(super) fn parse_agent_args(args: &[String]) -> Result<AgentCommand, String> {
    match args.first().map(|arg| arg.as_str()) {
        None | Some("--help" | "-h") => Ok(AgentCommand::Help),
        Some("start") => parse_agent_start_command(&args[1..]),
        Some("brief") => parse_agent_brief_command(&args[1..]),
        Some("packet") => parse_agent_packet_command(&args[1..]),
        Some("card") => parse_agent_card_command(&args[1..]),
        Some("stub") => parse_agent_stub_command(&args[1..]),
        Some("verify") => parse_agent_verify_command(&args[1..]),
        Some("verify-execute") => parse_agent_verify_execute_command(&args[1..]),
        Some("receipt") => parse_agent_receipt_command(&args[1..]),
        Some("status") => parse_agent_status_command(&args[1..]),
        Some("review-summary") => parse_agent_review_summary_command(&args[1..]),
        Some("repair") => parse_agent_repair_command(&args[1..]),
        Some(other) => {
            let mut message = unknown_value(
                "agent subcommand",
                other,
                &[
                    "start",
                    "brief",
                    "packet",
                    "card",
                    "stub",
                    "verify",
                    "verify-execute",
                    "receipt",
                    "status",
                    "review-summary",
                    "repair",
                ],
            );
            if other == "pilot" {
                message.push_str(" `pilot` is a top-level command. Try `ripr pilot --root <dir>`.");
            }
            Err(message)
        }
    }
}

/// Where a seam id comes from, for the missing-`--seam-id` errors of
/// `agent card` and `agent packet`. One copy so the messages cannot drift.
pub(crate) const SEAM_ID_SOURCE_HINT: &str =
    "Use an id that `ripr check` or `ripr pilot --root <dir>` printed";

/// Where the id comes from for `agent start` and `agent brief`, which take an
/// exact seam id and do not resolve a `ripr check` finding id the way
/// `agent packet` does. Naming `ripr check` alone would send the reader to a
/// `probe:...` id these two refuse (#15985).
pub(crate) const EXACT_SEAM_ID_SOURCE_HINT: &str = "Use an id that `ripr pilot --root <dir>` lists, or the spot id on the `ripr repair` line that `ripr check` prints; a `probe:...` finding id is not accepted here";

fn parse_agent_start_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::StartHelp);
    }
    parse_agent_start_options(args).map(AgentCommand::Start)
}

fn parse_agent_brief_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::BriefHelp);
    }
    parse_agent_brief_options(args).map(AgentCommand::Brief)
}

fn parse_agent_packet_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::PacketHelp);
    }
    parse_agent_packet_options(args).map(AgentCommand::Packet)
}

fn parse_agent_card_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::CardHelp);
    }
    parse_agent_card_options(args).map(AgentCommand::Card)
}

fn parse_agent_verify_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::VerifyHelp);
    }
    parse_agent_verify_options(args).map(AgentCommand::Verify)
}

fn parse_agent_verify_execute_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::VerifyExecuteHelp);
    }
    parse_agent_verify_execute_options(args).map(AgentCommand::VerifyExecute)
}

fn parse_agent_receipt_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::ReceiptHelp);
    }
    parse_agent_receipt_options(args).map(AgentCommand::Receipt)
}

fn parse_agent_status_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::StatusHelp);
    }
    parse_agent_status_options(args).map(AgentCommand::Status)
}

fn parse_agent_review_summary_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::ReviewSummaryHelp);
    }
    parse_agent_review_summary_options(args).map(AgentCommand::ReviewSummary)
}

fn parse_agent_repair_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::RepairHelp);
    }
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut seam_id: Option<String> = None;
    let mut gap_id: Option<String> = None;
    let mut base: Option<String> = None;
    let mut attempt_id: Option<String> = None;
    let mut phase: Option<AgentRepairPhase> = None;
    let mut trust_manifest: Option<PathBuf> = None;
    let mut trust_attempt: Option<String> = None;
    let mut edit_authorized = false;
    let mut edit_authority: Option<String> = None;
    let mut verify_authorized = false;
    let mut verify_authority: Option<String> = None;
    let mut verify_rollback = false;
    let mut test_result: Option<PathBuf> = None;
    let mut store: Option<PathBuf> = None;
    let mut json = false;
    let mut quiet = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            // Same meaning as `ripr repair --quiet`: the flag twin of
            // `RIPR_QUIET`, which this phase already honors.
            "--quiet" => quiet = true,
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent repair",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--seam-id" => {
                i += 1;
                refuse_repeated_flag(seam_id.is_some(), "agent repair", "--seam-id")?;
                let value = expect_value(args, i, "--seam-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--seam-id",
                        "agent repair --seam-id requires a non-empty ID; pass a value right after --seam-id",
                    ));
                }
                seam_id = Some(value.to_string());
            }
            "--gap-id" => {
                i += 1;
                refuse_repeated_flag(gap_id.is_some(), "agent repair", "--gap-id")?;
                let value = expect_value(args, i, "--gap-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap-id",
                        "agent repair --gap-id requires a non-empty ID; pass a value right after --gap-id",
                    ));
                }
                gap_id = Some(value.to_string());
            }
            "--base" => {
                i += 1;
                refuse_repeated_flag(base.is_some(), "agent repair", "--base")?;
                let value = expect_value(args, i, "--base")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--base",
                        "agent repair --base requires a non-empty ref; pass a value right after --base",
                    ));
                }
                base = Some(value.to_string());
            }
            "--attempt" => {
                i += 1;
                refuse_repeated_flag(attempt_id.is_some(), "agent repair", "--attempt")?;
                let value = expect_value(args, i, "--attempt")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--attempt",
                        "agent repair --attempt requires a non-empty ID; pass a value right after --attempt",
                    ));
                }
                attempt_id = Some(value.to_string());
            }
            "--python-repair-trust-manifest" => {
                i += 1;
                refuse_repeated_flag(
                    trust_manifest.is_some(),
                    "agent repair",
                    "--python-repair-trust-manifest",
                )?;
                let value = expect_value(args, i, "--python-repair-trust-manifest")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--python-repair-trust-manifest",
                        "agent repair --python-repair-trust-manifest requires a non-empty path; pass a value right after --python-repair-trust-manifest",
                    ));
                }
                trust_manifest = Some(PathBuf::from(value));
            }
            "--python-repair-trust-attempt" => {
                i += 1;
                refuse_repeated_flag(
                    trust_attempt.is_some(),
                    "agent repair",
                    "--python-repair-trust-attempt",
                )?;
                let value = expect_value(args, i, "--python-repair-trust-attempt")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--python-repair-trust-attempt",
                        "agent repair --python-repair-trust-attempt requires a non-empty attempt identity; pass a value right after --python-repair-trust-attempt",
                    ));
                }
                trust_attempt = Some(value.to_string());
            }
            "--edit-authorized" => {
                edit_authorized = true;
            }
            "--edit-authority" => {
                i += 1;
                refuse_repeated_flag(edit_authority.is_some(), "agent repair", "--edit-authority")?;
                let value = expect_value(args, i, "--edit-authority")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--edit-authority",
                        "agent repair --edit-authority requires a non-empty operator or agent identity; pass a value right after --edit-authority",
                    ));
                }
                edit_authority = Some(value.to_string());
            }
            "--verify-authorized" => {
                verify_authorized = true;
            }
            "--verify-authority" => {
                i += 1;
                refuse_repeated_flag(
                    verify_authority.is_some(),
                    "agent repair",
                    "--verify-authority",
                )?;
                let value = expect_value(args, i, "--verify-authority")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--verify-authority",
                        "agent repair --verify-authority requires a non-empty operator or agent identity; pass a value right after --verify-authority",
                    ));
                }
                verify_authority = Some(value.to_string());
            }
            "--verify-rollback" => {
                verify_rollback = true;
            }
            "--test-result" => {
                i += 1;
                refuse_repeated_flag(test_result.is_some(), "agent repair", "--test-result")?;
                let value = expect_value(args, i, "--test-result")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--test-result",
                        "agent repair --test-result requires a non-empty path; pass the focused test result file right after --test-result",
                    ));
                }
                test_result = Some(PathBuf::from(value));
            }
            "--store" => {
                i += 1;
                refuse_repeated_flag(store.is_some(), "agent repair", "--store")?;
                let value = expect_value(args, i, "--store")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--store",
                        "agent repair --store requires a non-empty path; pass a value right after --store",
                    ));
                }
                store = Some(PathBuf::from(value));
            }
            "--phase" => {
                i += 1;
                refuse_repeated_flag(phase.is_some(), "agent repair", "--phase")?;
                let value = expect_value(args, i, "--phase")?;
                phase = Some(match value {
                    "before" => AgentRepairPhase::Before,
                    "after" => AgentRepairPhase::After,
                    "verify" => AgentRepairPhase::Verify,
                    other => {
                        return Err(unknown_value(
                            "--phase",
                            other,
                            &["before", "after", "verify"],
                        ));
                    }
                });
            }
            other => return Err(unknown_argument("agent repair", other)),
        }
        i += 1;
    }
    let phase = phase.unwrap_or(AgentRepairPhase::Before);

    // A gap-bound start (#9103, RIPR-SPEC-0311) selects its subject by
    // canonical TypeScript or Python gap id and the diff base `ripr check`
    // printed. It is exclusive with `--seam-id` and belongs to the before
    // phase: the after and verify phases select the recorded attempt. It is
    // the unbound start for both languages; the governed Python repair-trust
    // binding (RIPR-SPEC-0176) stays seam-scoped. A Rust producer gap id is
    // the same canonical identity `--seam-id` already resolves (#16327), so
    // it is normalized to that existing seam repair route below rather than
    // admitted to the TypeScript/Python snapshot loop.
    if seam_id.is_some() && gap_id.is_some() {
        return Err("agent repair takes either --seam-id or --gap-id".to_string());
    }
    let rust_gap = gap_id.as_deref().is_some_and(|gap| {
        gap.strip_prefix("gap:rust:")
            .is_some_and(|rest| !rest.is_empty())
    });
    if let Some(gap) = gap_id.as_deref() {
        if phase != AgentRepairPhase::Before {
            return Err(
                "agent repair --gap-id and --base are only valid with --phase before; the later phases select the recorded attempt with --attempt"
                    .to_string(),
            );
        }
        if !rust_gap && !crate::app::gap_bound_repair::is_gap_bound_subject(gap) {
            return Err(match crate::app::task_first::non_rust_item_language(gap) {
                Some(language) if !matches!(language, "TypeScript" | "Python") => format!(
                    "agent repair --gap-id `{gap}` is not a Rust, TypeScript, or Python gap: {}",
                    crate::app::task_first::no_seam_inventory_reason(language, "")
                ),
                _ if gap.starts_with("probe:") => format!(
                    "agent repair --gap-id `{gap}` is a finding id, not a gap id: `ripr explain` and `ripr context` take it, `agent repair` does not. Use the start command `ripr check` prints for that finding (a `ripr agent repair --gap-id <gap> --base <ref> ...` line for a ready TypeScript or Python gap, or a `ripr repair <id> ...` line for a Rust finding); when it prints no start, follow the manual route it prints, then rerun `ripr check`"
                ),
                _ => format!(
                    "agent repair --gap-id accepts a canonical Rust gap (`gap:rust:<file>:...`), TypeScript preview gap (`{GAP_BOUND_REPAIR_GAP_PREFIX}<id>`), or Python gap (`{PYTHON_GAP_BOUND_PREFIX}<file>:...`) as `ripr check` prints it; got `{gap}`"
                ),
            });
        }
        if !rust_gap && base.is_none() {
            return Err(
                "agent repair --gap-id requires --base <ref> for a TypeScript or Python gap; those findings are diff-scoped, so the base the check ran against must be recorded; pass `--base <ref>` with the ref you gave `ripr check`"
                    .to_string(),
            );
        }
    } else if base.is_some() {
        return Err("agent repair --base is only valid with --gap-id".to_string());
    }
    if rust_gap {
        seam_id = gap_id.take();
    }

    // The trust flags are a pair and belong to the before phase only: the
    // after phase consumes the retained binding artifact, never a fresh
    // manifest path.
    let python_repair_trust = match (trust_manifest, trust_attempt) {
        (Some(manifest_path), Some(trust_attempt_id)) => {
            if phase != AgentRepairPhase::Before {
                return Err(
                    "agent repair --python-repair-trust-manifest/--python-repair-trust-attempt are only valid with --phase before; the after and verify phases re-verify the attempt's retained binding"
                        .to_string(),
                );
            }
            Some(
                crate::app::python_repair_binding::PythonRepairTrustSelection {
                    manifest_path,
                    attempt_id: trust_attempt_id,
                },
            )
        }
        (Some(_), None) => {
            return Err(
                "agent repair --python-repair-trust-manifest requires --python-repair-trust-attempt <id>; add `--python-repair-trust-attempt <id>` to the command"
                    .to_string(),
            );
        }
        (None, Some(_)) => {
            return Err(
                "agent repair --python-repair-trust-attempt requires --python-repair-trust-manifest <path>; add `--python-repair-trust-manifest <path>` to the command"
                    .to_string(),
            );
        }
        (None, None) => None,
    };

    if (gap_id.is_some() || rust_gap) && python_repair_trust.is_some() {
        return Err(
            "agent repair --gap-id does not take the Python repair-trust flags; a gap-bound start carries no Python trust binding; drop the Python repair-trust flags, or use `--seam-id` instead of `--gap-id`"
                .to_string(),
        );
    }

    // The authorization signals are a pair; an authorization without a
    // binding to authorize (or a binding without authorization) is refused
    // rather than silently downgraded.
    let edit_authorization = crate::app::python_repair_binding::EditAuthorization {
        authorized: edit_authorized,
        authority: edit_authority,
    };
    if edit_authorization.authority.is_some() && !edit_authorization.authorized {
        return Err(
            "agent repair --edit-authority requires --edit-authorized; the driver accepts only the explicit pair; pass `--edit-authorized` together with `--edit-authority <identity>`"
                .to_string(),
        );
    }
    if edit_authorization.authorized && edit_authorization.authority.is_none() {
        return Err(
            "agent repair --edit-authorized requires --edit-authority <identity>; the driver never authorizes an edit automatically; pass `--edit-authority <identity>` with it"
                .to_string(),
        );
    }
    match (&python_repair_trust, &phase) {
        (None, AgentRepairPhase::Before) if edit_authorization.authorized => {
            return Err(
                "agent repair --edit-authorized/--edit-authority require --python-repair-trust-manifest and --python-repair-trust-attempt; the unbound driver flow retains no edit authorization; pass both Python repair-trust flags, or drop the edit flags"
                    .to_string(),
            );
        }
        (Some(_), AgentRepairPhase::Before) if !edit_authorization.authorized => {
            return Err(
                "agent repair --python-repair-trust-manifest/--python-repair-trust-attempt require --edit-authorized and --edit-authority <identity>; the driver never authorizes an edit automatically"
                    .to_string(),
            );
        }
        _ => {}
    }

    // The verification authorization is a pair and belongs to the verify
    // phase only; the verify phase never consumes the edit pair.
    let verify_authorization = crate::app::python_repair_verification::VerifyAuthorization {
        authorized: verify_authorized,
        authority: verify_authority,
    };
    if verify_authorization.authority.is_some() && !verify_authorization.authorized {
        return Err(
            "agent repair --verify-authority requires --verify-authorized; the driver accepts only the explicit pair; pass `--verify-authorized` together with `--verify-authority <identity>`"
                .to_string(),
        );
    }
    if verify_authorization.authorized && verify_authorization.authority.is_none() {
        return Err(
            "agent repair --verify-authorized requires --verify-authority <identity>; the driver never authorizes a verification automatically; pass `--verify-authority <identity>` with it"
                .to_string(),
        );
    }
    // The rollback demand belongs to the verify phase exactly like the
    // authorization pair: accepting it on another phase would silently drop
    // the operator's requested rollback.
    if (verify_authorized || verify_rollback) && phase != AgentRepairPhase::Verify {
        return Err(
            "agent repair --verify-authorized/--verify-authority/--verify-rollback are only valid with --phase verify"
                .to_string(),
        );
    }
    if test_result.is_some() && phase != AgentRepairPhase::After {
        return Err(
            "agent repair --test-result is only valid with --phase after; the focused run happens after the edit and the after phase records it"
                .to_string(),
        );
    }
    if phase == AgentRepairPhase::Verify && edit_authorization.authorized {
        return Err(
            "agent repair --edit-authorized/--edit-authority are only valid with --phase before; the verify phase takes --verify-authorized and --verify-authority <identity>"
                .to_string(),
        );
    }
    if phase == AgentRepairPhase::Verify && verify_rollback && !verify_authorized {
        // Reached by `--verify-rollback` alone: the pair rules above only
        // refuse a half-supplied pair, not an absent one. A rollback demand
        // can never ride on an absent verification authorization.
        return Err(
            "agent repair --verify-rollback requires --verify-authorized and --verify-authority <identity>; pass `--verify-authorized --verify-authority <identity>` together with `--verify-rollback`"
                .to_string(),
        );
    }

    match phase {
        AgentRepairPhase::Before => {
            if attempt_id.is_some() {
                return Err(
                    "agent repair --attempt is only valid with --phase after or --phase verify"
                        .to_string(),
                );
            }
            if seam_id.is_none() && gap_id.is_none() {
                let pilot_root = crate::agent::loop_commands::shell_arg(
                    &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
                );
                return Err(crate::cli::usage_refusal::missing_required(
                    "--seam-id",
                    &format!(
                        "agent repair --phase before requires --seam-id <id>; run `ripr pilot --root {pilot_root}` to list repair IDs with their exact repair commands, or pass a `ripr check` finding ID (`probe:...` or `repo-probe:...`), a canonical gap ID, or a `file:line` naming one repair-eligible gap"
                    ),
                ));
            }
        }
        AgentRepairPhase::After => match (seam_id.is_some(), attempt_id.is_some()) {
            (true, true) => {
                return Err(crate::cli::usage_refusal::conflicting_flags(
                    "--seam-id",
                    "agent repair --phase after accepts either --attempt <id> or --seam-id <id>, not both",
                ));
            }
            (false, false) => {
                return Err(crate::cli::usage_refusal::missing_required(
                    "--attempt",
                    "agent repair --phase after requires --attempt <id> or --seam-id <id>; pass the attempt ID the before phase printed, or the seam ID",
                ));
            }
            _ => {}
        },
        AgentRepairPhase::Verify => {
            if seam_id.is_some() {
                return Err(
                    "agent repair --phase verify accepts only --attempt <id>; a verification selects the exact durable attempt"
                        .to_string(),
                );
            }
            if attempt_id.is_none() {
                return Err(crate::cli::usage_refusal::missing_required(
                    "--attempt",
                    "agent repair --phase verify requires --attempt <id>; add `--attempt <id>` to the command",
                ));
            }
        }
    }
    Ok(AgentCommand::Repair(AgentRepairOptions {
        root,
        root_explicit,
        seam_id,
        gap_id,
        base,
        attempt_id,
        phase,
        python_repair_trust,
        edit_authorization,
        verify_authorization,
        verify_rollback,
        test_result,
        store,
        json,
        quiet,
        facade_start: false,
    }))
}

/// Refuse a repeated value flag (#10542): the `ripr agent` family contract is
/// that value flags are single-use — `agent stub` (`takes --kind once`) and
/// `agent brief` (`exactly one of ...`) already refuse repeats — so a repeat
/// is a usage error, not a silent last-win that lets
/// `agent verify --before a --before b` compare `b` against itself. `--root`
/// is the exception: an identical repeat is absorbed so scripted double-root
/// invocations keep working, and a different value is refused (#9008).
fn refuse_repeated_flag(slot_filled: bool, command: &str, flag: &str) -> Result<(), String> {
    if slot_filled {
        return Err(format!("{command} takes {flag} once"));
    }
    Ok(())
}

pub(super) fn parse_agent_start_options(args: &[String]) -> Result<AgentStartOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut seam_id: Option<String> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent start",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--seam-id" => {
                i += 1;
                refuse_repeated_flag(seam_id.is_some(), "agent start", "--seam-id")?;
                let value = expect_value(args, i, "--seam-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--seam-id",
                        "agent start --seam-id requires a non-empty ID; pass a value right after --seam-id",
                    ));
                }
                seam_id = Some(value.to_string());
            }
            "--out" => {
                i += 1;
                refuse_repeated_flag(out_dir.is_some(), "agent start", "--out")?;
                let value = expect_value(args, i, "--out")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--out",
                        "agent start --out requires a non-empty path; pass a value right after --out",
                    ));
                }
                out_dir = Some(PathBuf::from(value));
            }
            "--json" => json = true,
            other => return Err(unknown_argument("agent start", other)),
        }
        i += 1;
    }

    Ok(AgentStartOptions {
        root,
        root_explicit,
        seam_id: seam_id.ok_or_else(|| {
            crate::cli::usage_refusal::missing_required(
                "--seam-id",
                &format!(
                    "agent start requires --seam-id; add `--seam-id <id>`. {EXACT_SEAM_ID_SOURCE_HINT}"
                ),
            )
        })?,
        out_dir: out_dir.unwrap_or_else(|| PathBuf::from("target/ripr/workflow")),
        json,
    })
}

/// The one `--out PATH` value of `agent brief`, `agent packet` and `agent
/// verify`. An empty path would otherwise resolve to the root directory.
fn parse_agent_document_out(
    args: &[String],
    index: usize,
    repeated: bool,
    command: &str,
) -> Result<PathBuf, String> {
    refuse_repeated_flag(repeated, command, "--out")?;
    let value = expect_value(args, index, "--out")?;
    if value.trim().is_empty() {
        return Err(crate::cli::usage_refusal::empty_value(
            "--out",
            &format!("{command} --out requires a non-empty path; pass a value right after --out"),
        ));
    }
    Ok(PathBuf::from(value))
}

pub(super) fn parse_agent_brief_options(args: &[String]) -> Result<AgentBriefOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut working_set: Option<WorkingSetCandidate> = None;
    let mut json = false;
    let mut out: Option<PathBuf> = None;
    let mut line_ranges = false;
    let mut max_seams = DEFAULT_AGENT_BRIEF_MAX_SEAMS;
    let mut max_seams_explicit = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent brief",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--diff" => {
                i += 1;
                set_working_set(
                    &mut working_set,
                    WorkingSetCandidate::Diff(PathBuf::from(expect_value(args, i, "--diff")?)),
                )?;
            }
            "--base" => {
                i += 1;
                set_working_set(
                    &mut working_set,
                    WorkingSetCandidate::Base(expect_value(args, i, "--base")?.to_string()),
                )?;
            }
            "--files" => {
                i += 1;
                set_working_set(
                    &mut working_set,
                    WorkingSetCandidate::Files(parse_files_value(expect_value(
                        args, i, "--files",
                    )?)?),
                )?;
            }
            "--seam-id" => {
                i += 1;
                set_working_set(
                    &mut working_set,
                    WorkingSetCandidate::SeamId(expect_value(args, i, "--seam-id")?.to_string()),
                )?;
            }
            "--json" => json = true,
            "--out" => {
                i += 1;
                out = Some(parse_agent_document_out(
                    args,
                    i,
                    out.is_some(),
                    "agent brief",
                )?);
            }
            "--line-ranges" => line_ranges = true,
            "--max-seams" => {
                refuse_repeated_flag(max_seams_explicit, "agent brief", "--max-seams")?;
                i += 1;
                max_seams = parse_max_seams(expect_value(args, i, "--max-seams")?)?;
                max_seams_explicit = true;
            }
            other => return Err(unknown_argument("agent brief", other)),
        }
        i += 1;
    }

    let working_set = working_set
        .ok_or_else(|| {
            crate::cli::usage_refusal::missing_required(
                "--diff",
                &format!(
                    "agent brief requires exactly one of --diff, --base, --files, or --seam-id; pass `--base <rev> --json` to brief the changes since that revision, or `--seam-id <id> --json` for one seam. {EXACT_SEAM_ID_SOURCE_HINT}"
                ),
            )
        })?
        .into_working_set();

    if line_ranges && !json {
        return Err(
            "agent brief --line-ranges requires --json; add --json to the command".to_string(),
        );
    }

    if !json {
        return Err(
            "agent brief requires --json (the supported output for this subcommand); add --json to the command".to_string(),
        );
    }

    Ok(AgentBriefOptions {
        line_ranges,
        root,
        root_explicit,
        working_set,
        json,
        max_seams,
        out,
    })
}

pub(super) fn parse_agent_packet_options(args: &[String]) -> Result<AgentPacketOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut seam_id: Option<String> = None;
    let mut gap_ledger: Option<PathBuf> = None;
    let mut gap_id: Option<String> = None;
    let mut json = false;
    let mut out: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent packet",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--seam-id" => {
                i += 1;
                refuse_repeated_flag(seam_id.is_some(), "agent packet", "--seam-id")?;
                let value = expect_value(args, i, "--seam-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--seam-id",
                        "agent packet --seam-id requires a non-empty ID; pass a value right after --seam-id",
                    ));
                }
                seam_id = Some(value.to_string());
            }
            "--gap-ledger" => {
                i += 1;
                refuse_repeated_flag(gap_ledger.is_some(), "agent packet", "--gap-ledger")?;
                let value = expect_value(args, i, "--gap-ledger")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap-ledger",
                        "agent packet --gap-ledger requires a non-empty path; pass a value right after --gap-ledger",
                    ));
                }
                gap_ledger = Some(PathBuf::from(value));
            }
            "--gap-id" => {
                i += 1;
                refuse_repeated_flag(gap_id.is_some(), "agent packet", "--gap-id")?;
                let value = expect_value(args, i, "--gap-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap-id",
                        "agent packet --gap-id requires a non-empty ID; pass a value right after --gap-id",
                    ));
                }
                gap_id = Some(value.to_string());
            }
            "--json" => json = true,
            "--out" => {
                i += 1;
                out = Some(parse_agent_document_out(
                    args,
                    i,
                    out.is_some(),
                    "agent packet",
                )?);
            }
            other => return Err(unknown_argument("agent packet", other)),
        }
        i += 1;
    }

    if seam_id.is_some() && (gap_ledger.is_some() || gap_id.is_some()) {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--seam-id",
            "agent packet accepts either --seam-id or --gap-ledger with --gap-id, not both",
        ));
    }
    match (seam_id.is_some(), gap_ledger.is_some(), gap_id.is_some()) {
        (true, false, false) | (false, true, true) => {}
        (false, true, false) => {
            return Err(crate::cli::usage_refusal::missing_required(
                "--gap-id",
                "agent packet --gap-ledger requires --gap-id; add `--gap-id` to the command",
            ));
        }
        (false, false, true) => {
            return Err(crate::cli::usage_refusal::missing_required(
                "--gap-ledger",
                "agent packet --gap-id requires --gap-ledger; add `--gap-ledger` to the command",
            ));
        }
        (false, false, false) => {
            return Err(crate::cli::usage_refusal::missing_required(
                "--seam-id",
                &format!(
                    "agent packet requires --seam-id or --gap-ledger with --gap-id; pass `--seam-id <id>`, or pass both `--gap-ledger <path>` and `--gap-id <id>`. {SEAM_ID_SOURCE_HINT}"
                ),
            ));
        }
        _ => {}
    }

    if !json {
        return Err(
            "agent packet requires --json (the supported output for this subcommand); add --json to the command".to_string(),
        );
    }

    Ok(AgentPacketOptions {
        root,
        root_explicit,
        seam_id,
        gap_ledger,
        gap_id,
        json,
        out,
    })
}

pub(super) fn parse_agent_card_options(args: &[String]) -> Result<AgentCardOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut seam_id: Option<String> = None;
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent card",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--seam-id" => {
                i += 1;
                refuse_repeated_flag(seam_id.is_some(), "agent card", "--seam-id")?;
                let value = expect_value(args, i, "--seam-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--seam-id",
                        "agent card --seam-id requires a non-empty ID; pass a value right after --seam-id",
                    ));
                }
                seam_id = Some(value.to_string());
            }
            "--json" => json = true,
            other => return Err(unknown_argument("agent card", other)),
        }
        i += 1;
    }

    let seam_id = seam_id.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--seam-id",
            &format!("agent card requires --seam-id; add `--seam-id <id>`. {SEAM_ID_SOURCE_HINT}"),
        )
    })?;

    Ok(AgentCardOptions {
        root,
        root_explicit,
        seam_id,
        base: None,
        json,
    })
}

fn parse_agent_stub_command(args: &[String]) -> Result<AgentCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(AgentCommand::StubHelp);
    }
    parse_agent_stub_options(args).map(AgentCommand::Stub)
}

pub(super) fn parse_agent_stub_options(args: &[String]) -> Result<AgentStubOptions, String> {
    use crate::app::test_stub::TestStubSelector;
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut selector: Option<TestStubSelector> = None;
    let mut kind: Option<String> = None;
    let mut was: Option<String> = None;
    let mut write = false;
    let mut nearest = false;
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent stub",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--kind" => {
                i += 1;
                if kind.is_some() {
                    return Err("agent stub takes --kind once".to_string());
                }
                kind = Some(expect_value(args, i, "--kind")?.to_string());
            }
            "--was" => {
                i += 1;
                if was.is_some() {
                    return Err("agent stub takes --was once".to_string());
                }
                let value = expect_value(args, i, "--was")?.trim();
                if !crate::analysis::test_stub::is_condition(value) {
                    return Err(format!(
                        "--was expects the old Rust condition, such as 'value >= 10', or `false` when the change added the condition, got {value:?}"
                    ));
                }
                was = Some(value.to_string());
            }
            "--seam-id" | "--at" => {
                let flag = args[i].clone();
                i += 1;
                if selector.is_some() {
                    return Err("agent stub takes one of --seam-id or --at".to_string());
                }
                let value = expect_value(args, i, &flag)?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        &flag,
                        &format!(
                            "agent stub {flag} requires a non-empty value; pass a value right after {flag}"
                        ),
                    ));
                }
                selector = Some(if flag == "--at" {
                    TestStubSelector::parse_at(value)?
                } else {
                    TestStubSelector::SeamId(value.to_string())
                });
            }
            "--write" => write = true,
            "--nearest" => nearest = true,
            "--json" => json = true,
            other => return Err(unknown_argument("agent stub", other)),
        }
        i += 1;
    }

    let selector = selector.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--seam-id",
            "agent stub requires --seam-id ID or --at FILE:LINE (the location `ripr check` prints)",
        )
    })?;
    let selector = match kind {
        Some(kind) => selector.with_kind(&kind)?,
        None => selector,
    };
    if nearest && !matches!(selector, TestStubSelector::At { .. }) {
        return Err("agent stub --nearest applies to --at only".to_string());
    }
    if was.is_some()
        && let TestStubSelector::At {
            kind: Some(kind), ..
        } = &selector
        && kind != "predicate"
    {
        return Err(format!(
            "--was names the old side of a changed condition, so it takes --kind predicate, not {kind}"
        ));
    }
    Ok(AgentStubOptions {
        root,
        root_explicit,
        selector,
        was,
        write,
        nearest,
        json,
    })
}

pub(super) fn parse_agent_verify_options(args: &[String]) -> Result<AgentVerifyOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut before: Option<PathBuf> = None;
    let mut after: Option<PathBuf> = None;
    let mut gap_id: Option<String> = None;
    let mut json = false;
    let mut out: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent verify",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--before" => {
                i += 1;
                refuse_repeated_flag(before.is_some(), "agent verify", "--before")?;
                before = Some(PathBuf::from(expect_value(args, i, "--before")?));
            }
            "--after" => {
                i += 1;
                refuse_repeated_flag(after.is_some(), "agent verify", "--after")?;
                after = Some(PathBuf::from(expect_value(args, i, "--after")?));
            }
            "--gap-id" => {
                i += 1;
                refuse_repeated_flag(gap_id.is_some(), "agent verify", "--gap-id")?;
                let value = expect_value(args, i, "--gap-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap-id",
                        "agent verify --gap-id requires a non-empty ID; pass a value right after --gap-id",
                    ));
                }
                gap_id = Some(value.to_string());
            }
            "--json" => json = true,
            "--out" => {
                i += 1;
                out = Some(parse_agent_document_out(
                    args,
                    i,
                    out.is_some(),
                    "agent verify",
                )?);
            }
            other => return Err(unknown_argument("agent verify", other)),
        }
        i += 1;
    }

    let before = before.ok_or_else(|| crate::cli::usage_refusal::missing_required("--before", "agent verify requires --before <path>; pass the snapshot saved before the edit (`ripr agent verify --help` shows the loop)"))?;
    let after = after.ok_or_else(|| crate::cli::usage_refusal::missing_required("--after", "agent verify requires --after <path>; pass the snapshot saved after the edit (`ripr agent verify --help` shows the loop)"))?;
    if !json {
        return Err(
            "agent verify requires --json (the supported output for this subcommand); add --json to the command".to_string(),
        );
    }

    Ok(AgentVerifyOptions {
        root,
        root_explicit,
        before,
        after,
        gap_id,
        json,
        out,
    })
}

pub(super) fn parse_agent_verify_execute_options(
    args: &[String],
) -> Result<AgentVerifyExecuteOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut packet: Option<PathBuf> = None;
    let mut result_json: Option<PathBuf> = None;
    let mut authorize = false;
    let mut cancel_after_ms = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent verify-execute",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--packet" => {
                i += 1;
                refuse_repeated_flag(packet.is_some(), "agent verify-execute", "--packet")?;
                packet = Some(PathBuf::from(expect_value(args, i, "--packet")?));
            }
            "--result-json" => {
                i += 1;
                refuse_repeated_flag(
                    result_json.is_some(),
                    "agent verify-execute",
                    "--result-json",
                )?;
                result_json = Some(PathBuf::from(expect_value(args, i, "--result-json")?));
            }
            "--authorize" => authorize = true,
            "--cancel-after-ms" => {
                i += 1;
                refuse_repeated_flag(
                    cancel_after_ms.is_some(),
                    "agent verify-execute",
                    "--cancel-after-ms",
                )?;
                let value = expect_value(args, i, "--cancel-after-ms")?;
                cancel_after_ms = Some(super::commands_numeric::parse_positive_u64(
                    value,
                    "--cancel-after-ms",
                )?);
            }
            "--json" => json = true,
            other => return Err(unknown_argument("agent verify-execute", other)),
        }
        i += 1;
    }
    if !json {
        return Err(
            "agent verify-execute requires --json (the supported output for this subcommand); add --json to the command"
                .to_string(),
        );
    }
    // Missing authorization is deliberately not a usage error: it is a policy
    // refusal, and the app layer renders it as the typed
    // `verification_rejected_policy` disposition so every terminal state of
    // this surface is machine-readable on stdout.
    Ok(AgentVerifyExecuteOptions {
        root,
        root_explicit,
        packet: packet
            .ok_or_else(|| crate::cli::usage_refusal::missing_required("--packet", "agent verify-execute requires --packet <path>; add `--packet <path>` to the command"))?,
        result_json: result_json
            .ok_or_else(|| crate::cli::usage_refusal::missing_required("--result-json", "agent verify-execute requires --result-json <path>; add `--result-json <path>` to the command"))?,
        authorize,
        cancel_after_ms,
        json,
    })
}

pub(super) fn parse_agent_receipt_options(args: &[String]) -> Result<AgentReceiptOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut verify_json: Option<PathBuf> = None;
    let mut seam_id: Option<String> = None;
    let mut attempt_id: Option<String> = None;
    let mut test_changed: Option<String> = None;
    let mut commands_run = Vec::new();
    let mut json = false;
    let mut out: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent receipt",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--verify-json" => {
                i += 1;
                refuse_repeated_flag(verify_json.is_some(), "agent receipt", "--verify-json")?;
                verify_json = Some(PathBuf::from(expect_value(args, i, "--verify-json")?));
            }
            "--seam-id" => {
                i += 1;
                refuse_repeated_flag(seam_id.is_some(), "agent receipt", "--seam-id")?;
                let value = expect_value(args, i, "--seam-id")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--seam-id",
                        "agent receipt --seam-id requires a non-empty ID; pass a value right after --seam-id",
                    ));
                }
                seam_id = Some(value.to_string());
            }
            "--attempt" => {
                i += 1;
                refuse_repeated_flag(attempt_id.is_some(), "agent receipt", "--attempt")?;
                let value = expect_value(args, i, "--attempt")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--attempt",
                        "agent receipt --attempt requires a non-empty ID; pass a value right after --attempt",
                    ));
                }
                attempt_id = Some(value.to_string());
            }
            "--test" => {
                i += 1;
                refuse_repeated_flag(test_changed.is_some(), "agent receipt", "--test")?;
                let value = expect_value(args, i, "--test")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--test",
                        "agent receipt --test requires a non-empty value; pass a value right after --test",
                    ));
                }
                test_changed = Some(value.to_string());
            }
            "--command" => {
                i += 1;
                let value = expect_value(args, i, "--command")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--command",
                        "agent receipt --command requires a non-empty value; pass a value right after --command",
                    ));
                }
                commands_run.push(value.to_string());
            }
            "--json" => json = true,
            "--out" => {
                i += 1;
                refuse_repeated_flag(out.is_some(), "agent receipt", "--out")?;
                out = Some(PathBuf::from(expect_value(args, i, "--out")?));
            }
            other => return Err(unknown_argument("agent receipt", other)),
        }
        i += 1;
    }

    let verify_json = verify_json.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required("--verify-json", "agent receipt requires --verify-json <path>; add `--verify-json <path>` to the command")
    })?;
    let seam_id = seam_id.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--seam-id",
            "agent receipt requires --seam-id; add `--seam-id` to the command",
        )
    })?;
    if !json {
        return Err(
            "agent receipt requires --json (the supported output for this subcommand); add --json to the command".to_string(),
        );
    }

    Ok(AgentReceiptOptions {
        root,
        root_explicit,
        verify_json,
        seam_id,
        attempt_id,
        test_changed,
        commands_run,
        json,
        out,
    })
}

pub(super) fn parse_agent_status_options(args: &[String]) -> Result<AgentStatusOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut json = false;
    let mut out_dir = None;
    let mut store: Option<PathBuf> = None;
    let mut attempt_id: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent status",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--json" => json = true,
            "--out" => {
                i += 1;
                refuse_repeated_flag(out_dir.is_some(), "agent status", "--out")?;
                out_dir = Some(PathBuf::from(expect_value(args, i, "--out")?));
            }
            "--store" => {
                i += 1;
                refuse_repeated_flag(store.is_some(), "agent status", "--store")?;
                let value = expect_value(args, i, "--store")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--store",
                        "agent status --store requires a non-empty path; pass a value right after --store",
                    ));
                }
                store = Some(PathBuf::from(value));
            }
            "--attempt" => {
                i += 1;
                refuse_repeated_flag(attempt_id.is_some(), "agent status", "--attempt")?;
                let value = expect_value(args, i, "--attempt")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--attempt",
                        "agent status --attempt requires a non-empty repair attempt ID; pass a value right after --attempt",
                    ));
                }
                attempt_id = Some(value.to_string());
            }
            other => return Err(unknown_argument("agent status", other)),
        }
        i += 1;
    }

    Ok(AgentStatusOptions {
        root,
        root_explicit,
        json,
        out_dir,
        store,
        attempt_id,
    })
}

pub(super) fn parse_agent_review_summary_options(
    args: &[String],
) -> Result<AgentReviewSummaryOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, i, "--root")?,
                    "agent review-summary",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--json" => json = true,
            other => return Err(unknown_argument("agent review-summary", other)),
        }
        i += 1;
    }

    Ok(AgentReviewSummaryOptions {
        root,
        root_explicit,
        json,
    })
}

fn set_working_set(
    current: &mut Option<WorkingSetCandidate>,
    next: WorkingSetCandidate,
) -> Result<(), String> {
    if current.is_some() {
        return Err(
            "agent brief requires exactly one of --diff, --base, --files, or --seam-id".to_string(),
        );
    }
    *current = Some(next);
    Ok(())
}

fn parse_files_value(value: &str) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    for part in value.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            let message = "agent brief --files requires non-empty paths; pass comma-separated paths with no empty entries, such as `--files src/a.rs,src/b.rs`";
            crate::cli::usage_refusal::note_invalid_value(value, message);
            return Err(message.to_string());
        }
        paths.push(PathBuf::from(trimmed));
    }
    Ok(paths)
}

fn parse_max_seams(value: &str) -> Result<usize, String> {
    let parsed = super::commands_numeric::parse_positive_usize(value, "--max-seams")?;
    if parsed > AGENT_BRIEF_HARD_MAX_SEAMS {
        // #8835: name the typed value, like the shared numeric refusals.
        let message = format!(
            "--max-seams takes at most {AGENT_BRIEF_HARD_MAX_SEAMS}; pass a whole number from 1 to {AGENT_BRIEF_HARD_MAX_SEAMS}, got {value:?}"
        );
        super::usage_refusal::note_invalid_value(value, &message);
        return Err(message);
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests;
