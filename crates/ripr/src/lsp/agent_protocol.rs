use super::{
    COLLECT_CONTEXT_COMMAND, COLLECT_EVIDENCE_CONTEXT_COMMAND, COLLECT_RECEIPT_STATUS_COMMAND,
    COLLECT_REPAIR_PACKET_COMMAND, COLLECT_TOP_LIMITATION_COMMAND,
    COLLECT_WORKSPACE_STATUS_COMMAND, REFRESH_COMMAND,
};
use crate::domain::{CommandExecutionMode, CommandRole, CommandSpec};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use std::fmt;
use tower_lsp_server::ls_types::LSPAny;

pub(super) const RIPR_AGENT_PROTOCOL_VERSION: &str = "0.1";
/// Additive schema minor bump (#1617 slice 4, RIPR-SPEC-0131): the success
/// envelope gains route-readiness and typed-command-spec fields under schema
/// 0.2. The major stays 0, so the major-gated parse contract keeps
/// 0.1-versioned clients parsing the version identity; only readers that
/// enforce the closed DTO field set must adopt the 0.2 shape. The protocol
/// version stays 0.1: the wire vocabulary and compatibility rules did not
/// change, only the serialized DTO shape did.
pub(crate) const RIPR_AGENT_SCHEMA_VERSION: &str = "0.2";
const RIPR_AGENT_SUPPORTED_PROTOCOL_MAJOR: u16 = 0;
const RIPR_AGENT_SUPPORTED_SCHEMA_MAJOR: u16 = 0;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub(super) struct RiprAgentProtocolVersion(String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RiprAgentProtocolVersionError {
    InvalidFormat(String),
    UnsupportedMajor { received: u16, supported: u16 },
}

impl fmt::Display for RiprAgentProtocolVersionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat(value) => write!(formatter, "invalid protocol version `{value}`"),
            Self::UnsupportedMajor {
                received,
                supported,
            } => write!(
                formatter,
                "unsupported protocol major `{received}`; supported major is `{supported}`"
            ),
        }
    }
}

impl RiprAgentProtocolVersion {
    fn current() -> Self {
        Self(RIPR_AGENT_PROTOCOL_VERSION.to_string())
    }

    /// The wire string for this version, for bounded status projections
    /// (#1987, RIPR-SPEC-0143).
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }

    pub(super) fn parse(value: &str) -> Result<Self, RiprAgentProtocolVersionError> {
        let Some((major, minor)) = value.split_once('.') else {
            return Err(RiprAgentProtocolVersionError::InvalidFormat(
                value.to_string(),
            ));
        };
        if major.is_empty()
            || minor.is_empty()
            || !major.chars().all(|character| character.is_ascii_digit())
            || !minor.chars().all(|character| character.is_ascii_digit())
        {
            return Err(RiprAgentProtocolVersionError::InvalidFormat(
                value.to_string(),
            ));
        }
        let major = major
            .parse::<u16>()
            .map_err(|_error| RiprAgentProtocolVersionError::InvalidFormat(value.to_string()))?;
        if major != RIPR_AGENT_SUPPORTED_PROTOCOL_MAJOR {
            return Err(RiprAgentProtocolVersionError::UnsupportedMajor {
                received: major,
                supported: RIPR_AGENT_SUPPORTED_PROTOCOL_MAJOR,
            });
        }
        Ok(Self(value.to_string()))
    }
}

impl<'de> Deserialize<'de> for RiprAgentProtocolVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub(super) struct RiprAgentSchemaVersion(String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RiprAgentSchemaVersionError {
    InvalidFormat(String),
    UnsupportedMajor { received: u16, supported: u16 },
}

impl fmt::Display for RiprAgentSchemaVersionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat(value) => write!(formatter, "invalid schema version `{value}`"),
            Self::UnsupportedMajor {
                received,
                supported,
            } => write!(
                formatter,
                "unsupported schema major `{received}`; supported major is `{supported}`"
            ),
        }
    }
}

impl RiprAgentSchemaVersion {
    fn current() -> Self {
        Self(RIPR_AGENT_SCHEMA_VERSION.to_string())
    }

    fn parse(value: &str) -> Result<Self, RiprAgentSchemaVersionError> {
        let Some((major, minor)) = value.split_once('.') else {
            return Err(RiprAgentSchemaVersionError::InvalidFormat(
                value.to_string(),
            ));
        };
        if major.is_empty()
            || minor.is_empty()
            || !major.chars().all(|character| character.is_ascii_digit())
            || !minor.chars().all(|character| character.is_ascii_digit())
        {
            return Err(RiprAgentSchemaVersionError::InvalidFormat(
                value.to_string(),
            ));
        }
        let major = major
            .parse::<u16>()
            .map_err(|_error| RiprAgentSchemaVersionError::InvalidFormat(value.to_string()))?;
        if major != RIPR_AGENT_SUPPORTED_SCHEMA_MAJOR {
            return Err(RiprAgentSchemaVersionError::UnsupportedMajor {
                received: major,
                supported: RIPR_AGENT_SUPPORTED_SCHEMA_MAJOR,
            });
        }
        Ok(Self(value.to_string()))
    }
}

impl<'de> Deserialize<'de> for RiprAgentSchemaVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

/// A nullable wire field that must be present, even when its value is `null`.
///
/// `Option<T>` alone cannot distinguish an omitted field from an explicit
/// `null`, so protocol envelopes use this wrapper where the schema requires a
/// field to be present for forward-compatible validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RiprAgentRequiredNullable<T> {
    Null,
    Value(T),
}

impl<T: Serialize> Serialize for RiprAgentRequiredNullable<T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Null => serializer.serialize_none(),
            Self::Value(value) => serializer.serialize_some(value),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for RiprAgentRequiredNullable<T> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Option::<T>::deserialize(deserializer).map(|value| match value {
            Some(value) => Self::Value(value),
            None => Self::Null,
        })
    }
}

fn require_nullable<T: DeserializeOwned>(
    value: serde_json::Value,
    field: &'static str,
) -> Result<RiprAgentRequiredNullable<T>, String> {
    if value.is_null() {
        Ok(RiprAgentRequiredNullable::Null)
    } else {
        serde_json::from_value(value)
            .map(RiprAgentRequiredNullable::Value)
            .map_err(|error| format!("{field}: {error}"))
    }
}

fn require_nullable_nonempty_string(
    value: serde_json::Value,
    field: &'static str,
) -> Result<RiprAgentRequiredNullable<String>, String> {
    match require_nullable::<String>(value, field)? {
        RiprAgentRequiredNullable::Null => Ok(RiprAgentRequiredNullable::Null),
        RiprAgentRequiredNullable::Value(text) if text.is_empty() => Err(format!(
            "{field}: identity strings must be non-empty; send the payload exactly as ripr returned it, without hand edits"
        )),
        RiprAgentRequiredNullable::Value(text) => Ok(RiprAgentRequiredNullable::Value(text)),
    }
}

fn require_nullable_analysis_attempt_id(
    value: serde_json::Value,
    field: &'static str,
) -> Result<RiprAgentRequiredNullable<String>, String> {
    match require_nullable_nonempty_string(value, field)? {
        RiprAgentRequiredNullable::Null => Ok(RiprAgentRequiredNullable::Null),
        RiprAgentRequiredNullable::Value(text) => {
            crate::domain::AnalysisAttemptId::parse_agent_snapshot_id(&text)
                .map(|id| RiprAgentRequiredNullable::Value(id.as_str().to_string()))
                .map_err(|error| format!("{field}: {error}"))
        }
    }
}

fn require_nullable_continuation_id(
    value: serde_json::Value,
    field: &'static str,
) -> Result<RiprAgentRequiredNullable<String>, String> {
    match require_nullable_nonempty_string(value, field)? {
        RiprAgentRequiredNullable::Null => Ok(RiprAgentRequiredNullable::Null),
        RiprAgentRequiredNullable::Value(text) => {
            crate::domain::ContinuationId::parse_request(&text)
                .map(|id| RiprAgentRequiredNullable::Value(id.as_str().to_string()))
                .map_err(|error| format!("{field}: {error}"))
        }
    }
}

fn require_nullable_continuation_success_alias(
    value: serde_json::Value,
    field: &'static str,
) -> Result<RiprAgentRequiredNullable<String>, String> {
    match require_nullable_nonempty_string(value, field)? {
        RiprAgentRequiredNullable::Null => Ok(RiprAgentRequiredNullable::Null),
        RiprAgentRequiredNullable::Value(text) => {
            crate::domain::ContinuationId::parse_success_alias(&text)
                .map(|id| RiprAgentRequiredNullable::Value(id.as_str().to_string()))
                .map_err(|error| format!("{field}: {error}"))
        }
    }
}

fn readiness_from_execution_mode(mode: CommandExecutionMode) -> RiprAgentRouteReadiness {
    match mode {
        CommandExecutionMode::Direct => RiprAgentRouteReadiness::TypedDirect,
        CommandExecutionMode::ShellRequired => RiprAgentRouteReadiness::TypedShellRequired,
        CommandExecutionMode::Manual => RiprAgentRouteReadiness::Manual,
    }
}

/// What the payload declares for one readiness field.
///
/// Omission (`Absent`) is distinct from an explicit `null`
/// (`ExplicitNull`): omission is tolerated only for schema-0.1 payloads,
/// while an explicit `null` is a committed claim that the route is `null`.
enum DeclaredReadiness {
    Absent,
    ExplicitNull,
    Value(RiprAgentRouteReadiness),
}

/// Resolve one route slot's readiness from what the envelope actually carries
/// (#1617 slice 4, RIPR-SPEC-0131 schema 0.2).
///
/// Fail-closed rules:
///
/// - readiness is `null` exactly when the legacy route string is `null`;
/// - a present command spec must carry the slot's role, must pass
///   [`CommandSpec::validate`], and its readiness is derived from its
///   execution mode — a declared readiness that disagrees is rejected;
/// - a route string without a command spec is `legacy_string_only`;
/// - an absent declared readiness is tolerated only for schema-0.1 payloads
///   (gated by the caller) and means the value is derived truthfully from the
///   route and spec that are present; an explicit `null` readiness is a
///   committed claim and must pair with a `null` route.
///
/// A spec is only credited when the producer owns it; this resolver never
/// synthesizes one from the legacy display string.
fn resolve_route_readiness(
    route: &RiprAgentRequiredNullable<String>,
    declared: DeclaredReadiness,
    command_spec: Option<&CommandSpec>,
    slot_role: CommandRole,
    slot: &'static str,
) -> Result<RiprAgentRequiredNullable<RiprAgentRouteReadiness>, String> {
    let derived = match (route, command_spec) {
        (RiprAgentRequiredNullable::Null, None) => RiprAgentRequiredNullable::Null,
        (RiprAgentRequiredNullable::Null, Some(_)) => {
            return Err(format!(
                "{slot}: a command spec requires a non-null route; send the payload exactly as ripr returned it, without hand edits"
            ));
        }
        (RiprAgentRequiredNullable::Value(_), None) => {
            RiprAgentRequiredNullable::Value(RiprAgentRouteReadiness::LegacyStringOnly)
        }
        (RiprAgentRequiredNullable::Value(_), Some(command_spec)) => {
            if command_spec.role != slot_role {
                return Err(format!(
                    "{slot}: command spec role does not match the slot role; send the payload exactly as ripr returned it, without hand edits"
                ));
            }
            command_spec
                .validate()
                .map_err(|error| format!("{slot}: {error}"))?;
            RiprAgentRequiredNullable::Value(readiness_from_execution_mode(
                command_spec.execution_mode,
            ))
        }
    };
    let declared_matches = match (&derived, &declared) {
        // Absent and explicit-null both agree with a null route.
        (RiprAgentRequiredNullable::Null, DeclaredReadiness::Absent)
        | (RiprAgentRequiredNullable::Null, DeclaredReadiness::ExplicitNull) => true,
        // A declared readiness next to a null route claims readiness for a
        // route that does not exist.
        (RiprAgentRequiredNullable::Null, DeclaredReadiness::Value(_)) => false,
        // Omission derives from what the payload carries.
        (RiprAgentRequiredNullable::Value(_), DeclaredReadiness::Absent) => true,
        // An explicit null beside a non-null route claims that a live route
        // carries no readiness — a contract violation, not a derivation hint.
        (RiprAgentRequiredNullable::Value(_), DeclaredReadiness::ExplicitNull) => false,
        (
            RiprAgentRequiredNullable::Value(derived_value),
            DeclaredReadiness::Value(declared_value),
        ) => derived_value == declared_value,
    };
    if !declared_matches {
        return Err(format!(
            "{slot}: declared readiness does not match the route and command spec; send the payload exactly as ripr returned it, without hand edits"
        ));
    }
    Ok(derived)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RiprAgentVersionIdentity {
    pub(super) protocol_version: RiprAgentProtocolVersion,
    pub(super) schema_version: RiprAgentSchemaVersion,
}

impl RiprAgentVersionIdentity {
    fn current() -> Self {
        Self {
            protocol_version: RiprAgentProtocolVersion::current(),
            schema_version: RiprAgentSchemaVersion::current(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub(super) enum RiprAgentRequest {
    #[serde(rename = "ripr/workspaceStatus")]
    WorkspaceStatus,
    #[serde(rename = "ripr/refreshAnalysis")]
    RefreshAnalysis,
    #[serde(rename = "ripr/listActionableItems")]
    ListActionableItems,
    #[serde(rename = "ripr/getRepairPacket")]
    GetRepairPacket,
    #[serde(rename = "ripr/getEvidenceContext")]
    GetEvidenceContext,
    #[serde(rename = "ripr/getTopLimitation")]
    GetTopLimitation,
    #[serde(rename = "ripr/getReceiptStatus")]
    GetReceiptStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentRequestMode {
    ReadOnly,
    Refresh,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentProfile {
    Actionable,
    Full,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentErrorKind {
    NoSnapshot,
    AnalysisInFlight,
    StaleSnapshot,
    StaleContinuation,
    WorkspaceAmbiguous,
    ConfigInvalid,
    ItemNotFound,
    RouteStaticLimitation,
    UnsupportedProtocolVersion,
    UnsupportedSchemaVersion,
    UnsupportedProfile,
    Cancelled,
    Superseded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentResponseKind {
    WorkspaceStatus,
    AnalysisRefreshed,
    ActionableItems,
    RepairPacket,
    EvidenceContext,
    TopLimitation,
    ReceiptStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentRecoveryRoute {
    Refresh,
    SelectWorkspace,
    FixConfiguration,
    RequestSupportedVersion,
    Retry,
    InspectLimitation,
    DiscardStaleRequest,
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RiprAgentImplementationState {
    CapabilityOnly,
    /// At least one `ripr/*` request handler is registered and served.
    /// The `supported_requests` list in the capability MUST match the
    /// actually-registered handlers.
    Implemented,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RiprAgentDiagnosticMode {
    Push,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentSourceEditCapability {
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentAllowedEditSurface {
    ReadOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentMustNotChange {
    SourceEdits,
    WorkspaceEdit,
    AutonomousRepair,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RiprAgentFreshness {
    Fresh,
    Stale,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RiprAgentRunStatus {
    Ready,
    AnalysisInFlight,
    Stale,
    Unknown,
}

/// Closed readiness vocabulary for the `verify_route`/`receipt_route` slots
/// (#1617 slice 4, RIPR-SPEC-0131 schema 0.2).
///
/// Readiness describes what the producer actually owns for a route slot; it
/// never claims execution happened or that a route is useful. A slot's
/// readiness is `null` exactly when its legacy route string is `null`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RiprAgentRouteReadiness {
    /// A producer-owned typed CommandSpec with `execution_mode: direct`.
    TypedDirect,
    /// A producer-owned typed CommandSpec with `execution_mode: shell_required`.
    TypedShellRequired,
    /// The route can be described but no executable form is producer-owned.
    /// Declared for the closed vocabulary; no producer emits it today.
    Manual,
    /// Only the legacy display string exists; no typed CommandSpec.
    LegacyStringOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RiprAgentSuccessStatus {
    #[serde(rename = "ok")]
    Ok,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RiprAgentErrorStatus {
    #[serde(rename = "error")]
    Error,
}

pub(super) const RESERVED_REQUESTS: &[RiprAgentRequest] = &[
    RiprAgentRequest::WorkspaceStatus,
    RiprAgentRequest::RefreshAnalysis,
    RiprAgentRequest::ListActionableItems,
    RiprAgentRequest::GetRepairPacket,
    RiprAgentRequest::GetEvidenceContext,
    RiprAgentRequest::GetTopLimitation,
    RiprAgentRequest::GetReceiptStatus,
];

pub(super) const RESERVED_ERROR_KINDS: &[RiprAgentErrorKind] = &[
    RiprAgentErrorKind::NoSnapshot,
    RiprAgentErrorKind::AnalysisInFlight,
    RiprAgentErrorKind::StaleSnapshot,
    RiprAgentErrorKind::StaleContinuation,
    RiprAgentErrorKind::WorkspaceAmbiguous,
    RiprAgentErrorKind::ConfigInvalid,
    RiprAgentErrorKind::ItemNotFound,
    RiprAgentErrorKind::RouteStaticLimitation,
    RiprAgentErrorKind::UnsupportedProtocolVersion,
    RiprAgentErrorKind::UnsupportedSchemaVersion,
    RiprAgentErrorKind::UnsupportedProfile,
    RiprAgentErrorKind::Cancelled,
    RiprAgentErrorKind::Superseded,
];

pub(super) const RESERVED_PROFILES: &[RiprAgentProfile] =
    &[RiprAgentProfile::Actionable, RiprAgentProfile::Full];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RiprAgentCapability {
    #[serde(flatten)]
    pub(super) versions: RiprAgentVersionIdentity,
    implementation_state: RiprAgentImplementationState,
    pub(super) supported_requests: Vec<RiprAgentRequest>,
    reserved_requests: Vec<RiprAgentRequest>,
    pub(super) supported_profiles: Vec<RiprAgentProfile>,
    reserved_profiles: Vec<RiprAgentProfile>,
    diagnostic_modes: Vec<RiprAgentDiagnosticMode>,
    snapshot_handles: bool,
    continuations: bool,
    work_done_progress: bool,
    cancellation: bool,
    pub(super) source_edit_capability: RiprAgentSourceEditCapability,
    analysis_status_notification: String,
    compatibility_commands: Vec<String>,
    error_kinds: Vec<RiprAgentErrorKind>,
    claim_boundary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "RiprAgentRequestEnvelopeWire")]
pub(super) struct RiprAgentRequestEnvelope {
    #[serde(flatten)]
    pub(super) versions: RiprAgentVersionIdentity,
    pub(super) request: RiprAgentRequest,
    pub(super) mode: RiprAgentRequestMode,
    pub(super) profile: RiprAgentRequiredNullable<RiprAgentProfile>,
    pub(super) snapshot_id: RiprAgentRequiredNullable<String>,
    pub(super) continuation_id: RiprAgentRequiredNullable<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RiprAgentRequestEnvelopeWire {
    #[serde(flatten)]
    versions: RiprAgentVersionIdentity,
    request: RiprAgentRequest,
    mode: RiprAgentRequestMode,
    profile: serde_json::Value,
    snapshot_id: serde_json::Value,
    continuation_id: serde_json::Value,
}

impl TryFrom<RiprAgentRequestEnvelopeWire> for RiprAgentRequestEnvelope {
    type Error = String;

    fn try_from(value: RiprAgentRequestEnvelopeWire) -> Result<Self, Self::Error> {
        Ok(Self {
            versions: value.versions,
            request: value.request,
            mode: value.mode,
            profile: require_nullable(value.profile, "profile")?,
            snapshot_id: require_nullable_analysis_attempt_id(value.snapshot_id, "snapshot_id")?,
            continuation_id: require_nullable_continuation_id(
                value.continuation_id,
                "continuation_id",
            )?,
        })
    }
}

impl RiprAgentCapability {
    fn v0_1() -> Self {
        Self {
            versions: RiprAgentVersionIdentity::current(),
            implementation_state: RiprAgentImplementationState::CapabilityOnly,
            supported_requests: Vec::new(),
            reserved_requests: RESERVED_REQUESTS.to_vec(),
            supported_profiles: Vec::new(),
            reserved_profiles: RESERVED_PROFILES.to_vec(),
            diagnostic_modes: vec![RiprAgentDiagnosticMode::Push],
            snapshot_handles: false,
            continuations: false,
            work_done_progress: false,
            cancellation: false,
            source_edit_capability: RiprAgentSourceEditCapability::None,
            analysis_status_notification: "ripr/analysisStatus".to_string(),
            compatibility_commands: compatibility_commands()
                .into_iter()
                .map(str::to_string)
                .collect(),
            error_kinds: RESERVED_ERROR_KINDS.to_vec(),
            claim_boundary: concat!(
                "Capability negotiation only; ",
                "no riprAgent requests are implemented by this slice."
            )
            .to_string(),
        }
    }

    /// Capability with at least one handler implemented (#1603).
    /// `snapshot_id` is echoed in responses as the existing refresh
    /// generation identity: an interim compatibility state for this first
    /// slice, NOT #1602's immutable snapshot-handle contract. The
    /// `snapshot_handles` capability therefore stays `false`; advertising
    /// `true` would claim the immutable handle contract before #1602
    /// implements it. It must not be represented as that contract in
    /// responses or docs; the immutable handle binding lands with #1602.
    pub(crate) fn v0_1_implemented() -> Self {
        Self {
            implementation_state: RiprAgentImplementationState::Implemented,
            supported_requests: vec![RiprAgentRequest::ListActionableItems],
            supported_profiles: vec![RiprAgentProfile::Actionable],
            // The interim `snapshot_id` echo above is not the #1602
            // immutable snapshot-handle contract, so the capability must not
            // advertise one until #1602 lands it.
            snapshot_handles: false,
            cancellation: true,
            claim_boundary: concat!(
                "ripr/listActionableItems is implemented for the VS Code private adapter; ",
                "all other riprAgent requests remain reserved; ",
                "not generic third-party LSP client support."
            )
            .to_string(),
            ..Self::v0_1()
        }
    }

    /// Capability for a client that sent no valid `riprAgent` block (#1928):
    /// version discovery only. It neither advertises nor names the private
    /// `ripr/listActionableItems` request; the handler stays registered.
    fn undisclosed() -> Self {
        Self {
            reserved_requests: RESERVED_REQUESTS
                .iter()
                .copied()
                .filter(|request| *request != RiprAgentRequest::ListActionableItems)
                .collect(),
            claim_boundary: concat!(
                "Capability negotiation only; ",
                "no riprAgent requests are advertised without a valid client riprAgent block."
            )
            .to_string(),
            ..Self::v0_1()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RiprAgentServerCapability {
    #[serde(rename = "riprAgent")]
    ripr_agent: RiprAgentCapability,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "RiprAgentSuccessEnvelopeWire")]
pub(super) struct RiprAgentSuccessEnvelope {
    #[serde(flatten)]
    pub(super) versions: RiprAgentVersionIdentity,
    pub(super) request: RiprAgentRequest,
    pub(super) kind: RiprAgentResponseKind,
    status: RiprAgentSuccessStatus,
    pub(super) snapshot_id: RiprAgentRequiredNullable<String>,
    pub(super) input_identity: RiprAgentRequiredNullable<String>,
    pub(super) root_identity: RiprAgentRequiredNullable<String>,
    pub(super) config_identity: RiprAgentRequiredNullable<String>,
    pub(super) base_identity: RiprAgentRequiredNullable<String>,
    freshness: RiprAgentFreshness,
    run_status: RiprAgentRunStatus,
    pub(super) profile: RiprAgentRequiredNullable<RiprAgentProfile>,
    pub(super) budget_identity: RiprAgentRequiredNullable<String>,
    selected_count: u64,
    omitted_count: u64,
    total_count: u64,
    complete_evidence_identity: RiprAgentRequiredNullable<String>,
    continuation_identity: RiprAgentRequiredNullable<String>,
    pub(super) allowed_edit_surface: RiprAgentAllowedEditSurface,
    pub(super) must_not_change: Vec<RiprAgentMustNotChange>,
    verify_route: RiprAgentRequiredNullable<String>,
    receipt_route: RiprAgentRequiredNullable<String>,
    /// Readiness of `verify_route`; `null` exactly when the route is `null`
    /// (#1617 slice 4). Legacy `verify_route` strings remain display/compat
    /// fields and carry `legacy_string_only` unless a producer-owned typed
    /// CommandSpec is present.
    verify_route_readiness: RiprAgentRequiredNullable<RiprAgentRouteReadiness>,
    /// Readiness of `receipt_route`; `null` exactly when the route is `null`.
    receipt_route_readiness: RiprAgentRequiredNullable<RiprAgentRouteReadiness>,
    /// Producer-owned typed verify route, if one exists. Never synthesized
    /// from the legacy display string.
    verify_command_spec: RiprAgentRequiredNullable<CommandSpec>,
    /// Producer-owned typed receipt route, if one exists.
    receipt_command_spec: RiprAgentRequiredNullable<CommandSpec>,
    limitations: Vec<String>,
    non_claims: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RiprAgentSuccessEnvelopeWire {
    #[serde(flatten)]
    versions: RiprAgentVersionIdentity,
    request: RiprAgentRequest,
    kind: RiprAgentResponseKind,
    status: RiprAgentSuccessStatus,
    snapshot_id: serde_json::Value,
    input_identity: serde_json::Value,
    root_identity: serde_json::Value,
    config_identity: serde_json::Value,
    base_identity: serde_json::Value,
    freshness: RiprAgentFreshness,
    run_status: RiprAgentRunStatus,
    profile: serde_json::Value,
    budget_identity: serde_json::Value,
    selected_count: u64,
    omitted_count: u64,
    total_count: u64,
    complete_evidence_identity: serde_json::Value,
    continuation_identity: serde_json::Value,
    allowed_edit_surface: RiprAgentAllowedEditSurface,
    must_not_change: Vec<RiprAgentMustNotChange>,
    verify_route: serde_json::Value,
    receipt_route: serde_json::Value,
    // #1617 slice 4 (round-1 review): `PresenceTracked` keeps omission
    // distinct from an explicit `null`. A payload that declares schema 0.2
    // or later must carry all four keys explicitly; omission is tolerated
    // only for schema-0.1 payloads, whose readiness is then derived
    // truthfully from the route and spec the payload carries.
    #[serde(default)]
    verify_route_readiness: PresenceTracked,
    #[serde(default)]
    receipt_route_readiness: PresenceTracked,
    #[serde(default)]
    verify_command_spec: PresenceTracked,
    #[serde(default)]
    receipt_command_spec: PresenceTracked,
    limitations: Vec<String>,
    non_claims: Vec<String>,
}

/// A wire field tracked for presence: `None` means the key was omitted,
/// `Some(Value::Null)` an explicit `null`, `Some(value)` a present value.
///
/// A plain `Option<serde_json::Value>` cannot make this distinction: serde
/// routes Option fields through `deserialize_option`, which collapses an
/// explicit `null` into `None` exactly like an omitted key. Deserializing the
/// whole `serde_json::Value` instead keeps `null` observable.
#[derive(Debug, Default)]
struct PresenceTracked(Option<serde_json::Value>);

impl PresenceTracked {
    fn is_present(&self) -> bool {
        self.0.is_some()
    }

    fn into_inner(self) -> Option<serde_json::Value> {
        self.0
    }
}

impl<'de> Deserialize<'de> for PresenceTracked {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        serde_json::Value::deserialize(deserializer).map(|value| PresenceTracked(Some(value)))
    }
}

/// True when a payload declaring this schema version must carry the route
/// readiness and command-spec fields explicitly. Schema 0.1 predates the
/// fields (#1617 slice 4), so only it may omit them.
fn schema_version_requires_route_fields(version: &str) -> bool {
    match version.split_once('.') {
        Some(("0", minor)) => minor
            .parse::<u16>()
            .map(|minor| minor >= 2)
            .unwrap_or(false),
        _ => false,
    }
}

/// Reject a schema-0.2+ payload that omits one of the additive route fields.
fn require_route_field_presence(
    wire: &PresenceTracked,
    schema_version: &RiprAgentSchemaVersion,
    field: &'static str,
) -> Result<(), String> {
    if !wire.is_present() && schema_version_requires_route_fields(&schema_version.0) {
        return Err(format!(
            "schema {} response omits {field}",
            schema_version.0
        ));
    }
    Ok(())
}

/// Decode a readiness wire field into its declared state: omission is
/// `Absent`, an explicit `null` is `ExplicitNull`, and any other value must
/// decode as the closed readiness vocabulary.
fn decode_declared_readiness(
    wire: PresenceTracked,
    field: &'static str,
) -> Result<DeclaredReadiness, String> {
    match wire.into_inner() {
        None => Ok(DeclaredReadiness::Absent),
        Some(serde_json::Value::Null) => Ok(DeclaredReadiness::ExplicitNull),
        Some(value) => serde_json::from_value(value)
            .map(DeclaredReadiness::Value)
            .map_err(|error| format!("{field}: {error}")),
    }
}

/// The published CommandSpec property set
/// (`schemas/ripr/repair-assurance.schema.json` `$defs.command_spec`). The
/// riprAgent envelope accepts exactly these keys: unknown fields and the
/// serde legacy aliases (`cwd`, `environment_policy`, `network_policy`,
/// `display`) never enter the protocol, so the Rust decode cannot accept a
/// shape the published schema rejects.
const COMMAND_SPEC_WIRE_FIELDS: &[&str] = &[
    "schema_version",
    "command_id",
    "role",
    "execution_mode",
    "program",
    "args",
    "working_directory",
    "env_set",
    "env_passthrough",
    "environment",
    "stdin",
    "timeout_ms",
    "cancellation",
    "network",
    "expected_result_parser",
    "expected_exit_codes",
    "expected_writes",
    "cost_class",
    "platforms",
    "human_display",
    "authority_boundary",
];

/// Decode a command-spec wire field: omission and explicit `null` both mean
/// "no producer-owned spec", any other value must be an object whose keys are
/// exactly the published field set, and must decode as a [`CommandSpec`].
fn decode_command_spec(
    wire: PresenceTracked,
    field: &'static str,
) -> Result<Option<CommandSpec>, String> {
    match wire.into_inner() {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => {
            let object = value
                .as_object()
                .ok_or_else(|| format!("{field}: command spec must be an object; send the payload exactly as ripr returned it, without hand edits"))?;
            for key in object.keys() {
                if !COMMAND_SPEC_WIRE_FIELDS.contains(&key.as_str()) {
                    return Err(format!(
                        "{field}: command spec field `{key}` is not part of the published schema; send the payload exactly as ripr returned it, without hand edits"
                    ));
                }
            }
            serde_json::from_value(value)
                .map(Some)
                .map_err(|error| format!("{field}: {error}"))
        }
    }
}

impl TryFrom<RiprAgentSuccessEnvelopeWire> for RiprAgentSuccessEnvelope {
    type Error = String;

    fn try_from(value: RiprAgentSuccessEnvelopeWire) -> Result<Self, Self::Error> {
        let verify_route = require_nullable_nonempty_string(value.verify_route, "verify_route")?;
        let receipt_route = require_nullable_nonempty_string(value.receipt_route, "receipt_route")?;
        require_route_field_presence(
            &value.verify_route_readiness,
            &value.versions.schema_version,
            "verify_route_readiness",
        )?;
        require_route_field_presence(
            &value.receipt_route_readiness,
            &value.versions.schema_version,
            "receipt_route_readiness",
        )?;
        require_route_field_presence(
            &value.verify_command_spec,
            &value.versions.schema_version,
            "verify_command_spec",
        )?;
        require_route_field_presence(
            &value.receipt_command_spec,
            &value.versions.schema_version,
            "receipt_command_spec",
        )?;
        let declared_verify_readiness =
            decode_declared_readiness(value.verify_route_readiness, "verify_route_readiness")?;
        let declared_receipt_readiness =
            decode_declared_readiness(value.receipt_route_readiness, "receipt_route_readiness")?;
        let verify_command_spec =
            decode_command_spec(value.verify_command_spec, "verify_command_spec")?;
        let receipt_command_spec =
            decode_command_spec(value.receipt_command_spec, "receipt_command_spec")?;
        Ok(Self {
            versions: value.versions,
            request: value.request,
            kind: value.kind,
            status: value.status,
            snapshot_id: require_nullable_analysis_attempt_id(value.snapshot_id, "snapshot_id")?,
            input_identity: require_nullable_nonempty_string(
                value.input_identity,
                "input_identity",
            )?,
            root_identity: require_nullable_nonempty_string(value.root_identity, "root_identity")?,
            config_identity: require_nullable_nonempty_string(
                value.config_identity,
                "config_identity",
            )?,
            base_identity: require_nullable_nonempty_string(value.base_identity, "base_identity")?,
            freshness: value.freshness,
            run_status: value.run_status,
            profile: require_nullable(value.profile, "profile")?,
            budget_identity: require_nullable_nonempty_string(
                value.budget_identity,
                "budget_identity",
            )?,
            selected_count: value.selected_count,
            omitted_count: value.omitted_count,
            total_count: value.total_count,
            complete_evidence_identity: require_nullable_nonempty_string(
                value.complete_evidence_identity,
                "complete_evidence_identity",
            )?,
            continuation_identity: require_nullable_continuation_success_alias(
                value.continuation_identity,
                "continuation_identity",
            )?,
            allowed_edit_surface: value.allowed_edit_surface,
            must_not_change: value.must_not_change,
            verify_route_readiness: resolve_route_readiness(
                &verify_route,
                declared_verify_readiness,
                verify_command_spec.as_ref(),
                CommandRole::Verify,
                "verify_route",
            )?,
            receipt_route_readiness: resolve_route_readiness(
                &receipt_route,
                declared_receipt_readiness,
                receipt_command_spec.as_ref(),
                CommandRole::Receipt,
                "receipt_route",
            )?,
            verify_command_spec: match verify_command_spec {
                Some(spec) => RiprAgentRequiredNullable::Value(spec),
                None => RiprAgentRequiredNullable::Null,
            },
            receipt_command_spec: match receipt_command_spec {
                Some(spec) => RiprAgentRequiredNullable::Value(spec),
                None => RiprAgentRequiredNullable::Null,
            },
            verify_route,
            receipt_route,
            limitations: value.limitations,
            non_claims: value.non_claims,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "RiprAgentErrorWire")]
pub(super) struct RiprAgentError {
    pub(super) kind: RiprAgentErrorKind,
    retryable: bool,
    recovery_route: RiprAgentRequiredNullable<RiprAgentRecoveryRoute>,
    snapshot_id: RiprAgentRequiredNullable<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RiprAgentErrorWire {
    kind: RiprAgentErrorKind,
    retryable: bool,
    recovery_route: serde_json::Value,
    snapshot_id: serde_json::Value,
}

impl TryFrom<RiprAgentErrorWire> for RiprAgentError {
    type Error = String;

    fn try_from(value: RiprAgentErrorWire) -> Result<Self, Self::Error> {
        Ok(Self {
            kind: value.kind,
            retryable: value.retryable,
            recovery_route: require_nullable(value.recovery_route, "recovery_route")?,
            snapshot_id: require_nullable_analysis_attempt_id(value.snapshot_id, "snapshot_id")?,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RiprAgentErrorEnvelope {
    #[serde(flatten)]
    pub(super) versions: RiprAgentVersionIdentity,
    pub(super) request: RiprAgentRequest,
    status: RiprAgentErrorStatus,
    pub(super) error: RiprAgentError,
    pub(super) allowed_edit_surface: RiprAgentAllowedEditSurface,
    pub(super) must_not_change: Vec<RiprAgentMustNotChange>,
}

fn compatibility_commands() -> [&'static str; 7] {
    [
        REFRESH_COMMAND,
        COLLECT_CONTEXT_COMMAND,
        COLLECT_EVIDENCE_CONTEXT_COMMAND,
        COLLECT_WORKSPACE_STATUS_COMMAND,
        COLLECT_REPAIR_PACKET_COMMAND,
        COLLECT_TOP_LIMITATION_COMMAND,
        COLLECT_RECEIPT_STATUS_COMMAND,
    ]
}

fn reserved_dto_layout() -> usize {
    std::mem::size_of::<RiprAgentRequestEnvelope>()
        + std::mem::size_of::<RiprAgentSuccessEnvelope>()
        + std::mem::size_of::<RiprAgentErrorEnvelope>()
}

/// The `experimental` server capability. `client_sent_ripr_agent` is true
/// only for a client whose `riprAgent` block parsed (#1928).
pub(super) fn server_capability(client_sent_ripr_agent: bool) -> LSPAny {
    let _ = reserved_dto_layout();
    let capability = RiprAgentServerCapability {
        ripr_agent: if client_sent_ripr_agent {
            RiprAgentCapability::v0_1_implemented()
        } else {
            RiprAgentCapability::undisclosed()
        },
    };
    serde_json::to_value(capability).unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
mod tests;
