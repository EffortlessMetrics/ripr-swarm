//! One canonical next action projected from current first-hour state (#6304).
//!
//! [`select_canonical_next_action`] is the single semantic authority answering:
//!
//! > Given this exact current state, what is the one safest useful thing the
//! > user or agent can do next?
//!
//! Producers (`ripr check` top result, default RepairCard `next_action`,
//! RepairAttempt status, precise `doctor` recovery, and pilot delegation)
//! normalize their state into a [`NextActionInput`] and receive one
//! [`CanonicalNextActionV1`]: at most one primary action, bounded subordinate
//! alternatives, exact subject/currentness/root binding, and a typed
//! prerequisite or stop â€” never a best-effort command string.
//!
//! This module selects meaning and applicability only. [`CommandSpec`] remains
//! the authority for argv/cwd/expected reads/writes and safe rendering: the
//! selector never builds a command, it only references a producer-offered
//! spec, and only when the underlying route admits the selected target on the
//! current platform. Surfaces that only have command *lines* (strings) can
//! never yield [`NextActionClass::RunCommand`]; they yield a typed stop naming
//! the real route instead.
//!
//! [`CommandSpec`]: super::CommandSpec

use ripr_contract::domain::CommandId;
use ripr_contract::domain::command_spec::{
    CommandExecutionMode, CommandPlatform, CommandRole, CommandSpec,
};

/// Versioned canonical-action schema. Additive changes keep this version and
/// add `#[serde(default)]` fields; breaking shape changes mint a new version.
pub(crate) const CANONICAL_NEXT_ACTION_SCHEMA_VERSION: &str = "canonical_next_action.v1";

/// Alternatives are bounded and subordinate: they can never silently compete
/// as equally preferred routes. Producer refs come first; selector-added refs
/// (receipt, platform alternative) fill remaining room only.
pub(crate) const MAX_NEXT_ACTION_ALTERNATIVES: usize = 3;

/// Candidate identities carried inside a choose stop. The stop always names
/// the total so truncation is explicit, never silent.
pub(crate) const MAX_NEXT_ACTION_STOP_CANDIDATES: usize = 8;

/// What a canonical action never claims. Execution, correctness, and
/// completion stay with the executing route and the attempt/receipt
/// authorities.
pub(crate) const CANONICAL_NEXT_ACTION_NON_CLAIM: &str = "Advisory selection from producer-bound state; it does not execute, complete, or prove the repair, and the display string is never execution authority.";

/// The canonical next actions for a run with no analysis scope: `ripr check`
/// is diff-first, so the primary remedy is to provide a diff scope, and the
/// whole-repository alternative is `ripr pilot` — the route README and
/// QUICKSTART name for exploration when there is no active diff. Pilot writes
/// the same repo-exposure artifacts as the repo-scoped check formats and adds
/// seam ranking plus a supported repair route, and it keeps its repo-wide
/// ranking when Git or a default base is unavailable, so it is runnable in
/// every no-scope state. `ripr check --format repo-exposure-md` remains a
/// valid explicit output format, but guidance must not recommend it as the
/// escape hatch: every format (human triage and note, JSON, GitHub) and every
/// failure path (default-base resolution, doctor) names these same commands.
pub(crate) const NO_SCOPE_BASE_COMMAND: &str = "ripr check --base BASE";
pub(crate) const WHOLE_REPO_PILOT_COMMAND: &str = "ripr pilot --root .";

/// The whole-repository pilot command bound to an already shell-quoted root
/// argument, for producers (doctor) that bind a physical root instead of `.`.
pub(crate) fn whole_repo_pilot_command(root_arg: &str) -> String {
    format!("ripr pilot --root {root_arg}")
}

/// The first-commit analysis command for an unborn `HEAD` (#16959): `--worktree`
/// diffs every tracked (`git add`-ed) file as it is now in the working tree,
/// unstaged edits included, against the empty tree; untracked files are skipped.
/// Bound to an already shell-quoted root argument.
pub(crate) fn unborn_first_commit_check_command(root_arg: &str) -> String {
    format!("ripr check --root {root_arg} --base HEAD --worktree")
}

/// The one first-commit route for an unborn `HEAD` (#16959). `ripr check` has
/// no base to diff until a commit exists, so doctor, check and pilot all print
/// this same pair in this order, from the one `check_command`.
pub(crate) fn unborn_first_commit_route(check_command: &str) -> String {
    format!(
        "analyze the files you have `git add`-ed, as they are now in the working tree, with `{check_command}`, or commit once first"
    )
}

const TRANSITION_EVIDENCE_CURRENT: &str = "evidence_current";
const TRANSITION_ATTEMPT_RESTARTED: &str = "attempt_restarted";
const TRANSITION_PREREQUISITE_SATISFIED: &str = "prerequisite_satisfied";
const TRANSITION_ROUTE_ADMITTED: &str = "route_admitted";
const TRANSITION_MANUAL_STEP_COMPLETE: &str = "manual_step_complete";
const TRANSITION_RECOVERY_APPLIED: &str = "recovery_applied";
const TRANSITION_SCOPE_PROVIDED: &str = "scope_provided";
const PILOT_INVENTION_LIMITATION: &str =
    "pilot names no action outside its delegated check/repair transaction";
const ROUTE_REFUSAL_DETAIL: &str = "the route refused the selected target";

/// The first-hour producer that normalized the input state. Protocol/editor
/// renderers consume the authority through their existing owners; they never
/// appear here as independent selectors.
#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum NextActionProducer {
    CheckTopResult,
    RepairCard,
    RepairAttemptStatus,
    Doctor,
    PilotDelegation,
    /// The task-first `ripr repair` start decision (#6305): it enumerates
    /// repair-eligible seams through the existing inventory and eligibility
    /// authorities and offers the before-phase command only for a single
    /// bound subject.
    RepairStart,
}

impl NextActionProducer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CheckTopResult => "check_top_result",
            Self::RepairCard => "repair_card",
            Self::RepairAttemptStatus => "repair_attempt_status",
            Self::Doctor => "doctor",
            Self::PilotDelegation => "pilot_delegation",
            Self::RepairStart => "repair_start",
        }
    }
}

/// The closed action-class vocabulary. Only [`Self::RunCommand`] is
/// executable, and only with a referenced [`CommandSpec`]; every other class
/// carries a typed [`NextActionStop`] and no command.
#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum NextActionClass {
    RunCommand,
    InspectDetails,
    ChooseItem,
    ChooseAttempt,
    SatisfyPrerequisite,
    RetryCurrentSubject,
    TerminalNoAction,
    UnsupportedOrLimited,
}

impl NextActionClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RunCommand => "run_command",
            Self::InspectDetails => "inspect_details",
            Self::ChooseItem => "choose_item",
            Self::ChooseAttempt => "choose_attempt",
            Self::SatisfyPrerequisite => "satisfy_prerequisite",
            Self::RetryCurrentSubject => "retry_current_subject",
            Self::TerminalNoAction => "terminal_no_action",
            Self::UnsupportedOrLimited => "unsupported_or_limited",
        }
    }

    pub fn is_executable(self) -> bool {
        matches!(self, Self::RunCommand)
    }

    /// Classes whose action moves state forward name their expected
    /// transition; observation/selection/terminal classes carry none.
    fn requires_transition(self) -> bool {
        matches!(
            self,
            Self::RunCommand | Self::SatisfyPrerequisite | Self::RetryCurrentSubject
        )
    }
}

/// The exact diff-source mode the producer analyzed. The mode is always
/// bound; base/head identities ride along when the producer binds them.
/// `select_canonical_next_action` copies the mode verbatim and never
/// substitutes one mode for another (control 3).
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NextActionDiffSource {
    WorkingTree {
        head: Option<String>,
    },
    Committed {
        base: Option<String>,
        head: Option<String>,
    },
}

impl NextActionDiffSource {
    pub fn mode_label(&self) -> &'static str {
        match self {
            Self::WorkingTree { .. } => "working_tree",
            Self::Committed { .. } => "committed",
        }
    }
}

/// The exact subject the action binds: producer-bound root (never the process
/// CWD), exact diff-source mode, and the one bound item â€” or no item exactly
/// when the action is a selection among stop-carried candidates.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NextActionSubject {
    pub root: String,
    pub diff_source: NextActionDiffSource,
    pub item: Option<String>,
}

/// The currentness comparison the action was selected under. `None` is an
/// explicit "this producer does not track this axis", never a silent pass:
/// divergence (both bound, differ) invalidates the action, and an executable
/// action additionally requires bound fresh heads.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NextActionCurrentness {
    pub head_expected: Option<String>,
    pub head_observed: Option<String>,
    pub config_expected: Option<String>,
    pub config_observed: Option<String>,
}

impl NextActionCurrentness {
    fn heads_diverge(&self) -> bool {
        match (&self.head_expected, &self.head_observed) {
            (Some(expected), Some(observed)) => expected != observed,
            _ => false,
        }
    }

    fn configs_diverge(&self) -> bool {
        match (&self.config_expected, &self.config_observed) {
            (Some(expected), Some(observed)) => expected != observed,
            _ => false,
        }
    }

    fn heads_bound_and_fresh(&self) -> bool {
        match (&self.head_expected, &self.head_observed) {
            (Some(expected), Some(observed)) => expected == observed,
            _ => false,
        }
    }
}

/// The coarse `ripr check` triage case behind a check action. The case decides
/// the action class; fine renderer prose stays with the triage renderer keyed
/// off this case, so no renderer can strengthen the class.
#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum NextActionCheckCase {
    TopGap,
    SuppressedByPolicy,
    CandidateFilterHidAll,
    NoDiffFinding,
    StaticLimited,
    PreviewAdvisory,
    ScopeMissing,
}

impl NextActionCheckCase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopGap => "top_gap",
            Self::SuppressedByPolicy => "suppressed_by_policy",
            Self::CandidateFilterHidAll => "candidate_filter_hid_all",
            Self::NoDiffFinding => "no_diff_finding",
            Self::StaticLimited => "static_limited",
            Self::PreviewAdvisory => "preview_advisory",
            Self::ScopeMissing => "scope_missing",
        }
    }

    fn action_class(self) -> NextActionClass {
        match self {
            Self::TopGap => NextActionClass::InspectDetails,
            Self::ScopeMissing => NextActionClass::SatisfyPrerequisite,
            Self::NoDiffFinding => NextActionClass::TerminalNoAction,
            Self::SuppressedByPolicy
            | Self::CandidateFilterHidAll
            | Self::StaticLimited
            | Self::PreviewAdvisory => NextActionClass::UnsupportedOrLimited,
        }
    }
}

/// The typed prerequisite or stop carried by every non-executable action.
/// Each variant names its machine kind plus the exact identities and routes
/// the user or agent needs; human detail rides in the named fields, never as
/// an unqualified command string.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NextActionStop {
    SelectItem {
        candidates: Vec<String>,
        /// Human-facing location or context beside each id when the producer
        /// knows it (#9006). Empty or shorter than `candidates` means render
        /// the ids alone.
        #[serde(default)]
        labels: Vec<String>,
        total: usize,
    },
    SelectAttempt {
        candidates: Vec<String>,
        total: usize,
    },
    ResolveDisagreement {
        check_item: String,
        card_item: String,
    },
    RefreshCurrentness {
        observed: String,
        expected: String,
        restart_route: String,
    },
    RefreshConfig {
        observed: String,
        expected: String,
        restart_route: String,
    },
    ProvideInput {
        input: String,
        detail_route: String,
    },
    RestartAttempt {
        attempt_id: String,
        restart_route: String,
    },
    RouteRefused {
        command_id: CommandId,
        reason: String,
    },
    PlatformUnavailable {
        command_id: CommandId,
        supported_platforms: Vec<CommandPlatform>,
        alternative_route: String,
    },
    ManualStep {
        command_id: CommandId,
        instruction: String,
    },
    TerminalComplete {
        receipt_ref: String,
    },
    Unsupported {
        limitation: String,
        detail_route: String,
    },
    InspectTarget {
        detail_route: String,
    },
    CheckTriage {
        case: NextActionCheckCase,
        /// Followable inspect or restart route for this triage case. The
        /// check producer copies `NextActionInput::detail_route` here so a
        /// JSON consumer can replay the printed command without assembling
        /// `--root` / mode flags from the finding id. Empty when there is
        /// no inspect target (for example missing scope) or a fixture
        /// constructs the stop without a route.
        #[serde(default)]
        detail_route: String,
        /// The guided `ripr agent repair` start for the selected finding,
        /// present only when the check's shared repair-route decision says
        /// the gap can be started. The class stays non-executable: this
        /// names the route, it does not run it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        repair_route: String,
        /// The one `ripr check` rerun that gives an empty-by-construction
        /// `scope_missing` range a scope (#14423): on the base branch with a
        /// parent commit, `--base HEAD~1` checks the last commit, the same
        /// command the human `Safe next action` prints. Present only when that
        /// decision holds; the class stays non-executable.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        scope_route: String,
    },
    DoctorRecovery {
        check_name: String,
        recovery_route: String,
    },
    PilotDelegated {
        transaction_ref: String,
        route: String,
    },
}

impl NextActionStop {
    /// The wire spelling of the stop kind, exactly as it appears in the
    /// DTO's `stop.kind` field.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SelectItem { .. } => "select_item",
            Self::SelectAttempt { .. } => "select_attempt",
            Self::ResolveDisagreement { .. } => "resolve_disagreement",
            Self::RefreshCurrentness { .. } => "refresh_currentness",
            Self::RefreshConfig { .. } => "refresh_config",
            Self::ProvideInput { .. } => "provide_input",
            Self::RestartAttempt { .. } => "restart_attempt",
            Self::RouteRefused { .. } => "route_refused",
            Self::PlatformUnavailable { .. } => "platform_unavailable",
            Self::ManualStep { .. } => "manual_step",
            Self::TerminalComplete { .. } => "terminal_complete",
            Self::Unsupported { .. } => "unsupported",
            Self::InspectTarget { .. } => "inspect_target",
            Self::CheckTriage { .. } => "check_triage",
            Self::DoctorRecovery { .. } => "doctor_recovery",
            Self::PilotDelegated { .. } => "pilot_delegated",
        }
    }
}

/// A reference to the producer-offered [`CommandSpec`]: identity plus the
/// spec's own verbatim display. argv/cwd/expected reads/writes stay with the
/// spec; this reference never reconstructs them.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NextActionCommandRef {
    pub command_id: CommandId,
    pub role: CommandRole,
    pub display: String,
}

/// The state transition the action is expected to produce. Producer-owned
/// `from` labels name the current state; canonical `to` labels name the
/// outcome vocabulary, except [`NextActionClass::RunCommand`] whose effect the
/// offering producer names.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NextActionTransition {
    pub from_state: String,
    pub to_state: String,
}

/// One bounded subordinate alternative: a detail reference, never a competing
/// command. Labels and routes are producer-owned; empties fail closed.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NextActionAlternative {
    pub label: String,
    pub route: String,
}

/// One repair attempt as the status/inventory producer sees it. Terminality,
/// edit obligation, and restart recommendation are producer-owned facts the
/// selector branches on; it never re-derives attempt lifecycle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NextActionAttemptView {
    pub(crate) id: String,
    pub(crate) terminal: bool,
    pub(crate) awaits_edit: bool,
    pub(crate) restart_recommended: bool,
    pub(crate) restart_route: String,
    pub(crate) receipt_ref: Option<String>,
}

/// A pilot delegation handle: the exact check/repair transaction pilot acts
/// inside. Pilot names an action only through this handle, never by
/// inventing a separate route.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NextActionPilotDelegation {
    pub(crate) transaction_ref: String,
    pub(crate) route: String,
}

/// One precise doctor setup/recovery action: the failing check plus its exact
/// recovery route. Doctor states without a precise recovery declare a
/// limitation instead; the selector never invents a recovery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NextActionDoctorRecovery {
    pub(crate) check_name: String,
    pub(crate) recovery_route: String,
}

/// Normalized producer state for [`select_canonical_next_action`]. Every
/// field is producer-owned: the selector branches on these facts and never
/// re-derives lifecycle, readiness, ranking, or command authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NextActionInput<'a> {
    pub(crate) producer: NextActionProducer,
    /// Producer-bound root. The selector copies it verbatim and never reads
    /// the process working directory (control 4).
    pub(crate) root: String,
    pub(crate) diff_source: NextActionDiffSource,
    /// The single bound subject item (seam, finding, gap, check name, or
    /// attempt id). Empty exactly when the producer binds no single item.
    pub(crate) item_id: String,
    /// The check-selected item, when the producer knows the check's pick.
    pub(crate) check_item: Option<String>,
    /// The card-selected item, when the producer knows the card's pick.
    pub(crate) card_item: Option<String>,
    /// Unranked item candidates. Non-empty exactly when the producer cannot
    /// bind one item; producers with their own selection law (check triage
    /// rank) bind the winner and leave this empty.
    pub(crate) item_candidates: Vec<String>,
    /// Optional parallel labels for `item_candidates` (same order, one row
    /// per visible candidate). Used only for human select_item rendering.
    pub(crate) item_candidate_labels: Vec<String>,
    /// Visible attempts, oldest first. Empty for producers without attempt
    /// state; more than one forces an explicit selection.
    pub(crate) attempts: Vec<NextActionAttemptView>,
    pub(crate) currentness: NextActionCurrentness,
    /// The one command the producer offers as the primary action, if any.
    pub(crate) offered_command: Option<&'a CommandSpec>,
    /// Whether the underlying route would admit the selected target. A
    /// syntactically valid command the route would refuse can never be the
    /// primary action (control 2).
    pub(crate) route_admitted: bool,
    /// Producer-owned refusal text, carried verbatim when the route is
    /// closed and a command was offered.
    pub(crate) route_refusal: Option<String>,
    /// Producer-owned missing prerequisite that blocks the route when no
    /// command is offered (for example the card's missing evidence). The
    /// selector names it as the input to satisfy; an admitted offered
    /// command always wins over it.
    pub(crate) missing_input: Option<String>,
    /// The platform commands must render on. `None` fails closed: no command
    /// renders against an unknown platform.
    pub(crate) platform: Option<CommandPlatform>,
    /// Producer-declared limitation. A limitation is a valid product result
    /// but never an executable repair.
    pub(crate) limitation: Option<String>,
    pub(crate) limitation_route: Option<String>,
    /// Primary detail route for inspect-class outcomes.
    pub(crate) detail_route: String,
    /// Producer-owned current-state label for the expected transition.
    pub(crate) transition_from: String,
    /// Producer-named effect of the offered command. Used only when the
    /// decision is [`NextActionClass::RunCommand`].
    pub(crate) transition_to: Option<String>,
    /// Recompute route named when currentness invalidates the action.
    pub(crate) restart_route: String,
    /// The check triage case, bound by the check producer only.
    pub(crate) check_case: Option<NextActionCheckCase>,
    /// The `ripr agent repair` start command for the check's selected finding,
    /// bound by the check producer only when the shared repair-route decision
    /// says the gap can be started. Carried on the non-executable check stop
    /// so JSON agrees with the human `Next` block; never an execution grant.
    pub(crate) check_repair_route: Option<String>,
    /// The `ripr check` rerun that gives a `scope_missing` empty range a
    /// scope (#14423); see [`NextActionStop::CheckTriage::scope_route`].
    pub(crate) check_scope_route: Option<String>,
    /// The precise doctor recovery, bound by the doctor producer only.
    pub(crate) doctor_recovery: Option<NextActionDoctorRecovery>,
    /// The delegated check/repair transaction, bound by pilot only.
    pub(crate) pilot_delegation: Option<NextActionPilotDelegation>,
    /// Producer-supplied subordinate detail refs, bounded by
    /// [`MAX_NEXT_ACTION_ALTERNATIVES`].
    pub(crate) alternatives: Vec<NextActionAlternative>,
    pub(crate) limitations: Vec<String>,
}

/// The one canonical next action for the bound state. Fields are private so
/// the selection law is structural: `select_canonical_next_action` and
/// `Self::new` are the only constructors, and renderers cannot strengthen
/// a non-executable state by rebuilding one.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CanonicalNextActionV1 {
    schema_version: String,
    producer: NextActionProducer,
    subject: NextActionSubject,
    currentness: NextActionCurrentness,
    action_class: NextActionClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<NextActionCommandRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop: Option<NextActionStop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_transition: Option<NextActionTransition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    alternatives: Vec<NextActionAlternative>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    limitations: Vec<String>,
    non_claim: String,
}

impl CanonicalNextActionV1 {
    /// Mint one action, enforcing the selection law. Each refusal names the
    /// exact violated check so removing one check fails its focused negative
    /// (control 10).
    #[allow(
        clippy::too_many_arguments,
        reason = "one mint call carries the full selection-law check surface"
    )]
    pub(crate) fn new(
        producer: NextActionProducer,
        subject: NextActionSubject,
        currentness: NextActionCurrentness,
        action_class: NextActionClass,
        command: Option<NextActionCommandRef>,
        stop: Option<NextActionStop>,
        expected_transition: Option<NextActionTransition>,
        alternatives: Vec<NextActionAlternative>,
        limitations: Vec<String>,
    ) -> Result<Self, String> {
        if subject.root.trim().is_empty() {
            return Err("canonical next action requires a bound root; report this as a ripr bug with the command that produced it".to_string());
        }
        let chooses = matches!(
            action_class,
            NextActionClass::ChooseItem | NextActionClass::ChooseAttempt
        );
        if chooses == subject.item.is_some() {
            return Err(
                "canonical next action binds one item exactly when it is not a selection; report this as a ripr bug with the command that produced it"
                    .to_string(),
            );
        }
        if let Some(item) = &subject.item
            && item.trim().is_empty()
        {
            return Err("canonical next action item must not be blank; report this as a ripr bug with the command that produced it".to_string());
        }
        if action_class.is_executable() != command.is_some() {
            return Err(
                "canonical next action is executable exactly when it references a command; report this as a ripr bug with the command that produced it"
                    .to_string(),
            );
        }
        if action_class.is_executable() == stop.is_some() {
            return Err(
                "canonical next action carries a typed stop exactly when it is not executable; report this as a ripr bug with the command that produced it"
                    .to_string(),
            );
        }
        if action_class.requires_transition() != expected_transition.is_some() {
            return Err(
                "canonical next action names its expected transition exactly when it moves state; report this as a ripr bug with the command that produced it"
                    .to_string(),
            );
        }
        if let Some(command) = &command {
            if command.command_id.as_str().trim().is_empty() {
                return Err("canonical next action command id must not be blank; report this as a ripr bug with the command that produced it".to_string());
            }
            if command.display.trim().is_empty() {
                return Err("canonical next action command display must not be blank; report this as a ripr bug with the command that produced it".to_string());
            }
        }
        if alternatives.len() > MAX_NEXT_ACTION_ALTERNATIVES {
            return Err(format!(
                "canonical next action carries at most {MAX_NEXT_ACTION_ALTERNATIVES} alternatives; report this as a ripr bug with the command that produced it"
            ));
        }
        for alternative in &alternatives {
            if alternative.label.trim().is_empty() || alternative.route.trim().is_empty() {
                return Err(
                    "canonical next action alternatives must name a label and route; report this as a ripr bug with the command that produced it".to_string(),
                );
            }
        }
        Ok(Self {
            schema_version: CANONICAL_NEXT_ACTION_SCHEMA_VERSION.to_string(),
            producer,
            subject,
            currentness,
            action_class,
            command,
            stop,
            expected_transition,
            alternatives,
            limitations,
            non_claim: CANONICAL_NEXT_ACTION_NON_CLAIM.to_string(),
        })
    }

    pub fn producer(&self) -> NextActionProducer {
        self.producer
    }

    pub fn subject(&self) -> &NextActionSubject {
        &self.subject
    }

    pub fn currentness(&self) -> &NextActionCurrentness {
        &self.currentness
    }

    pub fn action_class(&self) -> NextActionClass {
        self.action_class
    }

    pub fn is_executable(&self) -> bool {
        self.action_class.is_executable()
    }

    pub fn command(&self) -> Option<&NextActionCommandRef> {
        self.command.as_ref()
    }

    pub fn stop(&self) -> Option<&NextActionStop> {
        self.stop.as_ref()
    }

    pub fn expected_transition(&self) -> Option<&NextActionTransition> {
        self.expected_transition.as_ref()
    }

    pub fn alternatives(&self) -> &[NextActionAlternative] {
        &self.alternatives
    }

    pub fn limitations(&self) -> &[String] {
        &self.limitations
    }

    pub fn schema_version(&self) -> &str {
        &self.schema_version
    }

    pub fn non_claim(&self) -> &str {
        &self.non_claim
    }
}

/// The host platform commands must render on, observed once per selection.
/// Unknown hosts fail closed: [`select_canonical_next_action`] renders no
/// command against them.
pub(crate) fn current_command_platform() -> Option<CommandPlatform> {
    match std::env::consts::OS {
        "linux" => Some(CommandPlatform::Linux),
        "macos" => Some(CommandPlatform::Macos),
        "windows" => Some(CommandPlatform::Windows),
        _ => None,
    }
}

/// Project the one canonical next action for normalized producer state.
///
/// Gate order is load-bearing and pinned by the control battery below:
/// invention, divergence, disagreement, limitation, attempt fan-out, single
/// attempt obligations, item fan-out, route admission, platform rendering,
/// manual execution, missing prerequisite, then the producer-specific and
/// run/inspect tail. Each gate names its typed stop; removing one gate fails
/// its focused negative (control 10).
///
/// The gate is chosen by `walk_gates`, the single gate owner, as a typed
/// `NextActionDecision` (no label formatting, no candidate collection); this
/// function renders that decision into the minted action at the gate's own
/// return site, so each gate renders only its own stop.
pub(crate) fn select_canonical_next_action(
    input: &NextActionInput<'_>,
) -> Result<CanonicalNextActionV1, String> {
    match walk_gates(input, |decision| render_decision(input, decision)) {
        Ok(rendered) => rendered,
        Err(violation) => Err(violation.to_string()),
    }
}

/// The selector's typed gate decision for one input: which gate fired, with
/// borrowed references to the producer facts its stop renders from.
/// Only [`Self::Run`] is executable; every other variant renders through
/// `stopped`, which never references a command. Choosing the variant needs no
/// label formatting or candidate collection, so the refusal side of the
/// actionability flip can be model-checked apart from its rendering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NextActionDecision<'i> {
    /// Pilot named an action without its delegation handle.
    PilotInvention,
    /// Bound heads differ.
    HeadsDiverge,
    /// Bound configs differ.
    ConfigsDiverge,
    /// Check and card selected different bound items.
    Disagreement {
        check_item: &'i str,
        card_item: &'i str,
    },
    /// The producer declared a limitation.
    Limitation { limitation: &'i str },
    /// More than one visible attempt.
    SeveralAttempts,
    /// The single attempt is terminal and the offer is not a read-only spec.
    TerminalAttempt { attempt: &'i NextActionAttemptView },
    /// The single attempt awaits a focused test edit.
    AwaitingEdit { attempt: &'i NextActionAttemptView },
    /// The single attempt recommends a restart.
    RestartRecommended { attempt: &'i NextActionAttemptView },
    /// More than one unranked item candidate.
    SeveralItems,
    /// The route would refuse the offered command's target.
    RouteRefused { spec: &'i CommandSpec },
    /// The offered command does not render on the (possibly unknown) platform.
    PlatformUnavailable { spec: &'i CommandSpec },
    /// The offered command is a manual step.
    ManualStep { spec: &'i CommandSpec },
    /// No offered command and a named missing prerequisite.
    MissingInput { missing: &'i str },
    /// An offered command whose heads are not bound and fresh.
    HeadNotFresh,
    /// The admitted offered command runs with the producer-named effect.
    Run {
        spec: &'i CommandSpec,
        transition_to: &'i str,
    },
    /// The check triage case decides the class.
    CheckTriage { case: NextActionCheckCase },
    /// The precise doctor recovery.
    DoctorRecovery {
        recovery: &'i NextActionDoctorRecovery,
    },
    /// The pilot delegation handle.
    PilotDelegated {
        delegation: &'i NextActionPilotDelegation,
    },
    /// Nothing more specific: inspect the detail route.
    InspectTarget,
}

impl NextActionDecision<'_> {
    /// Only the run decision references a command.
    #[cfg(any(test, kani))]
    fn is_executable(self) -> bool {
        matches!(self, Self::Run { .. })
    }
}

/// The typed gate decision for normalized producer state, without rendering.
#[cfg(any(test, kani))]
fn decide_next_action<'i>(
    input: &'i NextActionInput<'_>,
) -> Result<NextActionDecision<'i>, &'static str> {
    walk_gates(input, |decision| decision)
}

/// Choose the gate for normalized producer state, in the load-bearing order
/// documented on [`select_canonical_next_action`], and hand the typed
/// decision to `emit` at that gate's own return site. Producer-input
/// violations are returned as their exact static refusal text.
///
/// `emit` is applied where each gate fires rather than after a shared exit:
/// every call site passes a decision whose variant is fixed there, so a
/// bounded model checker following the selector explores only that gate's
/// rendering instead of every rendering arm under a merged symbolic decision.
/// `decide_next_action` passes the identity, `select_canonical_next_action`
/// passes `render_decision`; the gate logic exists only here.
fn walk_gates<'i, R>(
    input: &'i NextActionInput<'_>,
    emit: impl FnOnce(NextActionDecision<'i>) -> R,
) -> Result<R, &'static str> {
    if input.root.trim().is_empty() {
        return Err(
            "next-action producer must bind a root; report this as a ripr bug with the command that produced it",
        );
    }
    if input.transition_from.trim().is_empty() {
        return Err(
            "next-action producer must name the current state; report this as a ripr bug with the command that produced it",
        );
    }
    match input.producer {
        NextActionProducer::CheckTopResult if input.check_case.is_none() => {
            return Err(
                "check producer must bind its triage case; report this as a ripr bug with the command that produced it",
            );
        }
        NextActionProducer::Doctor
            if input.doctor_recovery.is_none() && input.limitation.is_none() =>
        {
            return Err(
                "doctor producer must bind a precise recovery or declare its limitation; report this as a ripr bug with the command that produced it",
            );
        }
        _ => {}
    }
    if !input.item_id.trim().is_empty() && !input.item_candidates.is_empty() {
        return Err(
            "next-action producer must bind one item or name candidates, not both; report this as a ripr bug with the command that produced it",
        );
    }

    // Pilot without a delegation handle invented a route outside its
    // transaction: a typed limitation, never an action.
    if input.producer == NextActionProducer::PilotDelegation && input.pilot_delegation.is_none() {
        return Ok(emit(NextActionDecision::PilotInvention));
    }
    // A stale or moved head invalidates the action and names the restart
    // route (control 5). Unbound axes are explicit unknowns, handled at the
    // tail; only bound divergence refuses here.
    if input.currentness.heads_diverge() {
        return Ok(emit(NextActionDecision::HeadsDiverge));
    }
    if input.currentness.configs_diverge() {
        return Ok(emit(NextActionDecision::ConfigsDiverge));
    }
    // Check and card disagree on the selected item: refuse rather than
    // choosing one silently (control 1).
    if let (Some(check_item), Some(card_item)) = (&input.check_item, &input.card_item)
        && check_item != card_item
    {
        return Ok(emit(NextActionDecision::Disagreement {
            check_item,
            card_item,
        }));
    }
    // A producer-declared limitation is a valid result, never an executable
    // repair.
    if let Some(limitation) = &input.limitation {
        return Ok(emit(NextActionDecision::Limitation { limitation }));
    }
    // Several visible attempts require selection rather than a
    // newest/first/mtime fallback (control 6).
    if input.attempts.len() > 1 {
        return Ok(emit(NextActionDecision::SeveralAttempts));
    }
    if let Some(attempt) = input.attempts.first() {
        // Read-only specs stay available on terminal results: inspection and
        // receipt reads are not continuation. Anything else on a terminal
        // attempt is already-complete status plus details, never another
        // continue command (control 7).
        let read_only_offer = input.offered_command.is_some_and(|spec| {
            matches!(spec.role, CommandRole::Inspection | CommandRole::Receipt)
        });
        if attempt.terminal && !read_only_offer {
            return Ok(emit(NextActionDecision::TerminalAttempt { attempt }));
        }
        if attempt.awaits_edit {
            return Ok(emit(NextActionDecision::AwaitingEdit { attempt }));
        }
        if attempt.restart_recommended {
            return Ok(emit(NextActionDecision::RestartRecommended { attempt }));
        }
    }
    // Several unranked items require selection (control 6 covers attempts;
    // this is the item twin). One candidate normalizes to the bound item.
    if input.item_candidates.len() > 1 {
        return Ok(emit(NextActionDecision::SeveralItems));
    }
    // A command the route would refuse can never be the primary action,
    // however plausible its syntax (control 2).
    if let Some(spec) = input.offered_command
        && !input.route_admitted
    {
        return Ok(emit(NextActionDecision::RouteRefused { spec }));
    }
    // Missing platform rendering stays unavailable with an explicit
    // alternative; it never emits an unqualified string (control 8).
    if let Some(spec) = input.offered_command
        && input
            .platform
            .is_none_or(|platform| !spec.platforms.contains(&platform))
    {
        return Ok(emit(NextActionDecision::PlatformUnavailable { spec }));
    }
    if let Some(spec) = input.offered_command
        && spec.execution_mode == CommandExecutionMode::Manual
    {
        return Ok(emit(NextActionDecision::ManualStep { spec }));
    }
    // No offered command but a named missing prerequisite: satisfy it
    // before anything can run.
    if input.offered_command.is_none()
        && let Some(missing) = &input.missing_input
    {
        return Ok(emit(NextActionDecision::MissingInput { missing }));
    }

    // Tail: an admitted executable command wins; otherwise the most specific
    // producer stop explains what to do instead of running.
    if let Some(spec) = input.offered_command {
        if !input.currentness.heads_bound_and_fresh() {
            return Ok(emit(NextActionDecision::HeadNotFresh));
        }
        let Some(transition_to) = &input.transition_to else {
            return Err(
                "next-action producer must name the offered command's effect; report this as a ripr bug with the command that produced it",
            );
        };
        return Ok(emit(NextActionDecision::Run {
            spec,
            transition_to,
        }));
    }
    if let Some(case) = input.check_case {
        return Ok(emit(NextActionDecision::CheckTriage { case }));
    }
    if let Some(recovery) = &input.doctor_recovery {
        return Ok(emit(NextActionDecision::DoctorRecovery { recovery }));
    }
    if let Some(delegation) = &input.pilot_delegation {
        return Ok(emit(NextActionDecision::PilotDelegated { delegation }));
    }
    Ok(emit(NextActionDecision::InspectTarget))
}

/// The head refresh stop shared by bound divergence and the not-fresh tail.
fn refresh_head_stop(input: &NextActionInput<'_>) -> NextActionStop {
    let observed = input
        .currentness
        .head_observed
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let expected = input
        .currentness
        .head_expected
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    NextActionStop::RefreshCurrentness {
        observed,
        expected,
        restart_route: input.restart_route.clone(),
    }
}

/// Render a typed decision into the minted action: stop labels, candidate
/// lists and selector-added alternatives are built here and only here. Every
/// variant except `NextActionDecision::Run` goes through `stopped`, so
/// rendering can never mint an executable refusal.
fn render_decision(
    input: &NextActionInput<'_>,
    decision: NextActionDecision<'_>,
) -> Result<CanonicalNextActionV1, String> {
    match decision {
        NextActionDecision::PilotInvention => stopped(
            input,
            NextActionClass::UnsupportedOrLimited,
            NextActionStop::Unsupported {
                limitation: PILOT_INVENTION_LIMITATION.to_string(),
                detail_route: input.detail_route.clone(),
            },
            None,
            Vec::new(),
        ),
        NextActionDecision::HeadsDiverge | NextActionDecision::HeadNotFresh => stopped(
            input,
            NextActionClass::RetryCurrentSubject,
            refresh_head_stop(input),
            Some(TRANSITION_EVIDENCE_CURRENT),
            Vec::new(),
        ),
        NextActionDecision::ConfigsDiverge => {
            let observed = input
                .currentness
                .config_observed
                .clone()
                .unwrap_or_else(|| "unknown".to_string());
            let expected = input
                .currentness
                .config_expected
                .clone()
                .unwrap_or_else(|| "unknown".to_string());
            stopped(
                input,
                NextActionClass::RetryCurrentSubject,
                NextActionStop::RefreshConfig {
                    observed,
                    expected,
                    restart_route: input.restart_route.clone(),
                },
                Some(TRANSITION_EVIDENCE_CURRENT),
                Vec::new(),
            )
        }
        NextActionDecision::Disagreement {
            check_item,
            card_item,
        } => stopped(
            input,
            NextActionClass::ChooseItem,
            NextActionStop::ResolveDisagreement {
                check_item: check_item.to_string(),
                card_item: card_item.to_string(),
            },
            None,
            Vec::new(),
        ),
        NextActionDecision::Limitation { limitation } => stopped(
            input,
            NextActionClass::UnsupportedOrLimited,
            NextActionStop::Unsupported {
                limitation: limitation.to_string(),
                detail_route: input
                    .limitation_route
                    .clone()
                    .unwrap_or_else(|| input.detail_route.clone()),
            },
            None,
            Vec::new(),
        ),
        NextActionDecision::SeveralAttempts => {
            let candidates: Vec<String> = input
                .attempts
                .iter()
                .take(MAX_NEXT_ACTION_STOP_CANDIDATES)
                .map(|attempt| attempt.id.clone())
                .collect();
            stopped(
                input,
                NextActionClass::ChooseAttempt,
                NextActionStop::SelectAttempt {
                    candidates,
                    total: input.attempts.len(),
                },
                None,
                Vec::new(),
            )
        }
        NextActionDecision::TerminalAttempt { attempt } => {
            let receipt_ref = attempt
                .receipt_ref
                .clone()
                .unwrap_or_else(|| input.detail_route.clone());
            stopped(
                input,
                NextActionClass::TerminalNoAction,
                NextActionStop::TerminalComplete {
                    receipt_ref: receipt_ref.clone(),
                },
                None,
                vec![NextActionAlternative {
                    label: format!("terminal details for attempt {}", attempt.id),
                    route: receipt_ref,
                }],
            )
        }
        NextActionDecision::AwaitingEdit { attempt } => stopped(
            input,
            NextActionClass::SatisfyPrerequisite,
            NextActionStop::ProvideInput {
                input: format!("focused test edit for attempt {}", attempt.id),
                detail_route: attempt
                    .receipt_ref
                    .clone()
                    .unwrap_or_else(|| input.detail_route.clone()),
            },
            Some(TRANSITION_PREREQUISITE_SATISFIED),
            Vec::new(),
        ),
        NextActionDecision::RestartRecommended { attempt } => stopped(
            input,
            NextActionClass::RetryCurrentSubject,
            NextActionStop::RestartAttempt {
                attempt_id: attempt.id.clone(),
                restart_route: attempt.restart_route.clone(),
            },
            Some(TRANSITION_ATTEMPT_RESTARTED),
            Vec::new(),
        ),
        NextActionDecision::SeveralItems => {
            let candidates: Vec<String> = input
                .item_candidates
                .iter()
                .take(MAX_NEXT_ACTION_STOP_CANDIDATES)
                .cloned()
                .collect();
            let labels: Vec<String> = input
                .item_candidate_labels
                .iter()
                .take(candidates.len())
                .cloned()
                .collect();
            stopped(
                input,
                NextActionClass::ChooseItem,
                NextActionStop::SelectItem {
                    candidates,
                    labels,
                    total: input.item_candidates.len(),
                },
                None,
                Vec::new(),
            )
        }
        NextActionDecision::RouteRefused { spec } => stopped(
            input,
            NextActionClass::SatisfyPrerequisite,
            NextActionStop::RouteRefused {
                command_id: spec.command_id.clone(),
                reason: input
                    .route_refusal
                    .clone()
                    .unwrap_or_else(|| ROUTE_REFUSAL_DETAIL.to_string()),
            },
            Some(TRANSITION_ROUTE_ADMITTED),
            Vec::new(),
        ),
        NextActionDecision::PlatformUnavailable { spec } => stopped(
            input,
            NextActionClass::UnsupportedOrLimited,
            NextActionStop::PlatformUnavailable {
                command_id: spec.command_id.clone(),
                supported_platforms: spec.platforms.clone(),
                alternative_route: input.detail_route.clone(),
            },
            None,
            vec![NextActionAlternative {
                label: format!("alternative to {}", spec.command_id.as_str()),
                route: input.detail_route.clone(),
            }],
        ),
        NextActionDecision::ManualStep { spec } => stopped(
            input,
            NextActionClass::SatisfyPrerequisite,
            NextActionStop::ManualStep {
                command_id: spec.command_id.clone(),
                instruction: spec.display.clone(),
            },
            Some(TRANSITION_MANUAL_STEP_COMPLETE),
            Vec::new(),
        ),
        NextActionDecision::MissingInput { missing } => stopped(
            input,
            NextActionClass::SatisfyPrerequisite,
            NextActionStop::ProvideInput {
                input: missing.to_string(),
                detail_route: input.detail_route.clone(),
            },
            Some(TRANSITION_PREREQUISITE_SATISFIED),
            Vec::new(),
        ),
        NextActionDecision::Run {
            spec,
            transition_to,
        } => running(input, spec, transition_to.to_string()),
        NextActionDecision::CheckTriage { case } => {
            let class = case.action_class();
            let transition = match class {
                NextActionClass::SatisfyPrerequisite => Some(TRANSITION_SCOPE_PROVIDED),
                _ => None,
            };
            stopped(
                input,
                class,
                NextActionStop::CheckTriage {
                    case,
                    detail_route: input.detail_route.clone(),
                    repair_route: input.check_repair_route.clone().unwrap_or_default(),
                    scope_route: input.check_scope_route.clone().unwrap_or_default(),
                },
                transition,
                Vec::new(),
            )
        }
        NextActionDecision::DoctorRecovery { recovery } => stopped(
            input,
            NextActionClass::SatisfyPrerequisite,
            NextActionStop::DoctorRecovery {
                check_name: recovery.check_name.clone(),
                recovery_route: recovery.recovery_route.clone(),
            },
            Some(TRANSITION_RECOVERY_APPLIED),
            Vec::new(),
        ),
        NextActionDecision::PilotDelegated { delegation } => stopped(
            input,
            NextActionClass::InspectDetails,
            NextActionStop::PilotDelegated {
                transaction_ref: delegation.transaction_ref.clone(),
                route: delegation.route.clone(),
            },
            None,
            Vec::new(),
        ),
        NextActionDecision::InspectTarget => stopped(
            input,
            NextActionClass::InspectDetails,
            NextActionStop::InspectTarget {
                detail_route: input.detail_route.clone(),
            },
            None,
            Vec::new(),
        ),
    }
}

/// Mint a non-executable action: the bound subject plus the typed stop.
/// `transition_to` names the canonical outcome label when the class moves
/// state; selector-added alternatives fill room the producer left.
fn stopped(
    input: &NextActionInput<'_>,
    action_class: NextActionClass,
    stop: NextActionStop,
    transition_to: Option<&'static str>,
    added_alternatives: Vec<NextActionAlternative>,
) -> Result<CanonicalNextActionV1, String> {
    debug_assert!(
        !action_class.is_executable(),
        "stopped actions are never executable"
    );
    let subject = NextActionSubject {
        root: input.root.clone(),
        diff_source: input.diff_source.clone(),
        item: bound_item(input, action_class),
    };
    let expected_transition = transition_to.map(|to| NextActionTransition {
        from_state: input.transition_from.clone(),
        to_state: to.to_string(),
    });
    let mut alternatives = input.alternatives.clone();
    for added in added_alternatives {
        if alternatives.len() >= MAX_NEXT_ACTION_ALTERNATIVES {
            break;
        }
        alternatives.push(added);
    }
    CanonicalNextActionV1::new(
        input.producer,
        subject,
        input.currentness.clone(),
        action_class,
        None,
        Some(stop),
        expected_transition,
        alternatives,
        input.limitations.clone(),
    )
}

/// Mint the executable action: the offered spec referenced verbatim, with the
/// producer-named effect as its expected transition.
fn running(
    input: &NextActionInput<'_>,
    spec: &CommandSpec,
    transition_to: String,
) -> Result<CanonicalNextActionV1, String> {
    let subject = NextActionSubject {
        root: input.root.clone(),
        diff_source: input.diff_source.clone(),
        item: bound_item(input, NextActionClass::RunCommand),
    };
    CanonicalNextActionV1::new(
        input.producer,
        subject,
        input.currentness.clone(),
        NextActionClass::RunCommand,
        Some(NextActionCommandRef {
            command_id: spec.command_id.clone(),
            role: spec.role,
            display: spec.display.clone(),
        }),
        None,
        Some(NextActionTransition {
            from_state: input.transition_from.clone(),
            to_state: transition_to,
        }),
        input.alternatives.clone(),
        input.limitations.clone(),
    )
}

/// Resolve the bound subject item. Selections bind none (candidates ride in
/// the stop); one candidate normalizes to the bound item; anything else with
/// no item fails closed at construction.
fn bound_item(input: &NextActionInput<'_>, action_class: NextActionClass) -> Option<String> {
    if matches!(
        action_class,
        NextActionClass::ChooseItem | NextActionClass::ChooseAttempt
    ) {
        return None;
    }
    if !input.item_id.trim().is_empty() {
        return Some(input.item_id.clone());
    }
    if input.item_candidates.len() == 1 {
        return input.item_candidates.first().cloned();
    }
    None
}

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod kani_proofs;
