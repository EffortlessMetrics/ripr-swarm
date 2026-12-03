use crate::app::{CheckInput, Mode, OutputFormat};
use crate::config::{
    CheckInputExplicit, DEFAULT_LSP_SEAM_DIAGNOSTICS, LspDiagnosticProfile, RiprConfig,
    apply_to_check_input,
};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tower_lsp_server::ls_types::{InitializeParams, PositionEncodingKind};

use super::client_features::ClientFeatureProfile;

/// Default cooperative deadline for each git invocation in the LSP refresh
/// path (#2303), in milliseconds. Mirrors the `[perl] timeout_ms` 30s
/// precedent (`config.rs`): generous enough for cold caches on large
/// repositories, bounded enough that a hung git cannot pin a refresh worker
/// forever. Overridable per session via the `gitTimeoutMs` option.
pub(super) const DEFAULT_LSP_GIT_TIMEOUT_MS: u64 = 30_000;

/// Default physical deadline for one LSP refresh analysis run (#1972), in
/// milliseconds. The git timeout bounds one invocation; this bounds the whole
/// analysis attempt so a pathological diff load or classify loop cannot pin a
/// refresh worker past the point where a dropped result is still actionable.
/// An exceeded deadline is a fail-closed drop with the named
/// `DeadlineExceeded` outcome, never a committed limited snapshot.
/// Overridable per session via the `refreshDeadlineMs` option.
pub(super) const DEFAULT_LSP_REFRESH_DEADLINE_MS: u64 = 600_000;

/// Floor for `refreshDeadlineMs` (#5093). A zero or sub-100ms value arms
/// `tokio::time::sleep(ZERO)` (or near-zero) and cancels every refresh
/// before the first analysis checkpoint, silently publishing no diagnostics.
pub(super) const MIN_LSP_REFRESH_DEADLINE_MS: u64 = 100;

/// Actionable rejection for a `refreshDeadlineMs` below
/// [`MIN_LSP_REFRESH_DEADLINE_MS`]. Shared by `apply_session_options` and
/// `validate_pulled_value` so both ingresses name the same recovery route.
pub(super) const REFRESH_DEADLINE_MS_TOO_SMALL: &str =
    "refreshDeadlineMs must be at least 100ms; pass a positive deadline or omit to use the default";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LspAnalysisConfig {
    pub(super) base_ref: Option<String>,
    pub(super) mode: Mode,
    pub(super) include_unchanged_tests: bool,
    pub(super) repo_config: RiprConfig,
    /// Session overrides are retained so a repository configuration reload
    /// preserves the initialization precedence contract. This is a bounded
    /// projection of the four supported LSP options, not an authority for
    /// arbitrary client settings.
    pub(super) session_options: Option<Value>,
    /// Validated settings pulled from the client via `workspace/configuration`
    /// (#2031, RIPR-SPEC-0136). Retained as a distinct layer — like
    /// `session_options` — so a repository configuration reload re-applies the
    /// pull precedence contract: pulled values win over initialization options
    /// for the keys the pull returned; initialization options remain the
    /// compatibility fallback for keys the pull did not return.
    pub(super) pulled_options: Option<Value>,
    /// Enable repo seam evidence diagnostics. The default is bounded to
    /// saved-workspace, draft-mode analysis so the installed editor surface is
    /// useful with no `ripr.toml` and without running `ripr init`.
    pub(super) enable_seam_diagnostics: bool,
    /// Defaults to `actionable`; valid initialization options override the
    /// repository setting, while unknown options retain that resolved value.
    pub(super) diagnostic_profile: LspDiagnosticProfile,
    /// Cooperative per-invocation git deadline for the refresh path (#2303):
    /// the scheduler's Git-input probe and the diff load inside analysis
    /// both run under this bound, and an exceeded deadline produces the
    /// named `git_invocation_timeout` error / a fail-closed probe record.
    /// Defaults to [`DEFAULT_LSP_GIT_TIMEOUT_MS`]; the `gitTimeoutMs`
    /// session option overrides it.
    pub(super) git_timeout: Duration,
    /// Physical deadline for one refresh analysis attempt (#1972). The
    /// scheduler arms a timer when an attempt starts; on expiry the attempt's
    /// cancellation token is cancelled with `DeadlineExceeded` and the
    /// refresh is dropped fail-closed (no committed limited snapshot).
    /// Defaults to [`DEFAULT_LSP_REFRESH_DEADLINE_MS`]; the
    /// `refreshDeadlineMs` session option overrides it.
    pub(super) refresh_deadline: Duration,
    /// The position encoding negotiated at `initialize` from the client's
    /// `general.positionEncodings` (#1626 PR B / #1749). Defaults to UTF-16 and
    /// is preserved across repository-config and session-option reloads.
    pub(super) position_encoding: PositionEncodingKind,
}

impl Default for LspAnalysisConfig {
    fn default() -> Self {
        let defaults = CheckInput::default();
        Self {
            base_ref: defaults.base,
            mode: defaults.mode,
            include_unchanged_tests: defaults.include_unchanged_tests,
            repo_config: RiprConfig::default(),
            session_options: None,
            pulled_options: None,
            enable_seam_diagnostics: DEFAULT_LSP_SEAM_DIAGNOSTICS,
            diagnostic_profile: LspDiagnosticProfile::default(),
            git_timeout: Duration::from_millis(DEFAULT_LSP_GIT_TIMEOUT_MS),
            refresh_deadline: Duration::from_millis(DEFAULT_LSP_REFRESH_DEADLINE_MS),
            position_encoding: PositionEncodingKind::UTF16,
        }
    }
}

impl LspAnalysisConfig {
    /// Build the session config from initialization options plus the typed
    /// client-feature profile (#1987, RIPR-SPEC-0143). The profile is parsed
    /// once at `initialize`; the position encoding is read from it rather
    /// than re-negotiated here.
    pub(super) fn from_initialize_params(
        params: &InitializeParams,
        repo_config: RiprConfig,
        profile: &ClientFeatureProfile,
    ) -> Self {
        let mut config =
            Self::from_repo_config_and_options(repo_config, params.initialization_options.as_ref());
        config.position_encoding = profile.selected_position_encoding.clone();
        config
    }

    pub(super) fn from_repo_config_and_options(
        repo_config: RiprConfig,
        options: Option<&Value>,
    ) -> Self {
        Self::from_repo_config_and_layers(repo_config, options, None)
    }

    /// Resolve the effective config from the three retained layers
    /// (RIPR-SPEC-0136): repository config defaults, then initialization
    /// options for the keys the pull did not return, then validated pulled
    /// settings for the keys the pull returned.
    fn from_repo_config_and_layers(
        repo_config: RiprConfig,
        options: Option<&Value>,
        pulled: Option<&Value>,
    ) -> Self {
        let mut config = Self::from_repo_config(repo_config);
        let session = options
            .and_then(session_options_object)
            .map(supported_session_options)
            .filter(|options| !options.is_empty());
        let pulled = pulled
            .and_then(Value::as_object)
            .map(supported_session_options)
            .filter(|options| !options.is_empty());
        if session.is_none() && pulled.is_none() {
            return config;
        }
        let mut effective_session = session.clone().unwrap_or_default();
        if let Some(pulled) = &pulled {
            for key in pulled.keys() {
                effective_session.remove(key);
            }
        }
        config.session_options = session.map(Value::Object);
        config.pulled_options = pulled.clone().map(Value::Object);
        // A below-floor `refreshDeadlineMs` is not applied (#5093). The
        // initialization/push path keeps the session up (#5092) and names
        // the rejection through `ignored_initialization_option_warnings`;
        // the pull path fails closed in `validate_pulled_value` before a
        // degenerate value can become the pulled layer.
        let _ = apply_session_options(&mut config, &effective_session);
        if let Some(pulled) = &pulled {
            let _ = apply_session_options(&mut config, pulled);
        }
        config
    }

    /// Rebuild with a new validated pulled layer (#2031). The pulled layer
    /// replaces the retained one wholesale: a key absent from the latest pull
    /// falls back to initialization options or repository defaults.
    pub(super) fn with_pulled_options(&self, pulled: Option<&Value>) -> Self {
        let mut next = Self::from_repo_config_and_layers(
            self.repo_config.clone(),
            self.session_options.as_ref(),
            pulled,
        );
        next.position_encoding = self.position_encoding.clone();
        next
    }

    /// Whether two configs agree on the effective analysis settings. Used by
    /// the pull-apply no-op guard so a re-pull whose validated values do not
    /// change the effective settings does not reschedule analysis (#2031).
    pub(super) fn effective_settings_eq(&self, other: &Self) -> bool {
        self.base_ref == other.base_ref
            && self.mode == other.mode
            && self.include_unchanged_tests == other.include_unchanged_tests
            && self.enable_seam_diagnostics == other.enable_seam_diagnostics
            && self.diagnostic_profile == other.diagnostic_profile
            && self.git_timeout == other.git_timeout
            && self.refresh_deadline == other.refresh_deadline
    }

    /// Per-field source disclosure for the seven governed session keys
    /// (`pulled` | `initialization` | `repo` | `default`), surfaced in the
    /// analysis status payload so defaults never masquerade as accepted
    /// requested settings (#2031, #5092).
    ///
    /// `initialization` is reported only when the key is present in the
    /// retained initialization/push layer *and* the value was successfully
    /// applied. A recognized key with the wrong JSON type or an unknown
    /// literal is ignored (the session stays up); the disclosed source is
    /// the effective fallback (`repo` or `default`).
    ///
    /// Known limitation: `seam_diagnostics` is attributed `repo` whenever a
    /// `ripr.toml` was loaded, because the repository default and the
    /// built-in default coincide and cannot be distinguished after parsing.
    /// `git_timeout_ms` and `refresh_deadline_ms` have no `ripr.toml` slot
    /// (#2303, #1972), so they can only be `pulled`, `initialization`, or
    /// `default`.
    pub(super) fn session_value_sources(&self) -> serde_json::Map<String, Value> {
        let session = self.session_options.as_ref().and_then(Value::as_object);
        let pulled = self.pulled_options.as_ref().and_then(Value::as_object);
        let mut sources = serde_json::Map::new();
        for (payload_key, option_key, repo_explicit) in self.session_source_entries() {
            let source = if pulled.is_some_and(|options| options.contains_key(option_key)) {
                "pulled"
            } else if session.is_some_and(|options| {
                options
                    .get(option_key)
                    .is_some_and(|value| session_option_value_is_valid(option_key, value))
            }) {
                "initialization"
            } else if repo_explicit {
                "repo"
            } else {
                "default"
            };
            sources.insert(payload_key.to_string(), Value::String(source.to_string()));
        }
        sources
    }

    /// One bounded `window/logMessage` warning per recognized initialization
    /// or pushed key that was present but ignored (#5092). Callers emit these
    /// strings; this owner only names the rejected key, the reason, and the
    /// effective fallback source. The session is not aborted.
    pub(super) fn ignored_initialization_option_warnings(&self) -> Vec<String> {
        let Some(session) = self.session_options.as_ref().and_then(Value::as_object) else {
            return Vec::new();
        };
        let sources = self.session_value_sources();
        let mut warnings = Vec::new();
        for (payload_key, option_key, _) in self.session_source_entries() {
            let Some(value) = session.get(option_key) else {
                continue;
            };
            if option_key == "refreshDeadlineMs"
                && value
                    .as_u64()
                    .is_some_and(|ms| ms < MIN_LSP_REFRESH_DEADLINE_MS)
            {
                warnings.push(REFRESH_DEADLINE_MS_TOO_SMALL.to_string());
                continue;
            }
            if session_option_value_is_valid(option_key, value) {
                continue;
            }
            let fallback = sources
                .get(payload_key)
                .and_then(Value::as_str)
                .unwrap_or("default");
            warnings.push(ignored_initialization_option_warning(option_key, fallback));
        }
        warnings
    }

    fn session_source_entries(&self) -> [(&str, &str, bool); 7] {
        let repo_config = self.repo_config();
        [
            ("base_ref", "baseRef", false),
            (
                "check_mode",
                "checkMode",
                repo_config.analysis().mode().is_some(),
            ),
            (
                "include_unchanged_tests",
                "includeUnchangedTests",
                repo_config.analysis().include_unchanged_tests().is_some(),
            ),
            (
                "seam_diagnostics",
                "seamDiagnostics",
                repo_config.source_path().is_some()
                    && repo_config.lsp().seam_diagnostics().is_some(),
            ),
            (
                "diagnostic_profile",
                "diagnosticProfile",
                repo_config.lsp().diagnostic_profile().is_some(),
            ),
            ("git_timeout_ms", "gitTimeoutMs", false),
            ("refresh_deadline_ms", "refreshDeadlineMs", false),
        ]
    }

    pub(super) fn with_changed_session_options(&self, settings: &Value) -> Option<Self> {
        let changed = session_options_object(settings)?;
        let mut merged = self
            .session_options
            .as_ref()
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (key, value) in changed {
            if !is_supported_session_option(key) {
                continue;
            }
            if value.is_null() {
                merged.remove(key);
            } else {
                merged.insert(key.clone(), value.clone());
            }
        }
        let mut next = Self::from_repo_config_and_layers(
            self.repo_config.clone(),
            Some(&Value::Object(merged)),
            self.pulled_options.as_ref(),
        );
        next.position_encoding = self.position_encoding.clone();
        Some(next)
    }

    pub(super) fn reload_repo_config(&self, repo_config: RiprConfig) -> Self {
        let mut next = Self::from_repo_config_and_layers(
            repo_config,
            self.session_options.as_ref(),
            self.pulled_options.as_ref(),
        );
        next.position_encoding = self.position_encoding.clone();
        next
    }

    pub(super) fn has_session_option_changes(settings: &Value) -> bool {
        session_options_object(settings)
            .is_some_and(|options| options.keys().any(|key| is_supported_session_option(key)))
    }

    fn from_repo_config(repo_config: RiprConfig) -> Self {
        let mut input = CheckInput::default();
        apply_to_check_input(&mut input, &repo_config, CheckInputExplicit::default());
        Self {
            base_ref: input.base,
            mode: input.mode,
            include_unchanged_tests: input.include_unchanged_tests,
            enable_seam_diagnostics: repo_config
                .lsp()
                .seam_diagnostics()
                .unwrap_or(DEFAULT_LSP_SEAM_DIAGNOSTICS),
            diagnostic_profile: repo_config.lsp().diagnostic_profile().unwrap_or_default(),
            git_timeout: Duration::from_millis(DEFAULT_LSP_GIT_TIMEOUT_MS),
            refresh_deadline: Duration::from_millis(DEFAULT_LSP_REFRESH_DEADLINE_MS),
            repo_config,
            session_options: None,
            pulled_options: None,
            position_encoding: PositionEncodingKind::UTF16,
        }
    }

    pub(super) fn check_input(&self, root: &Path) -> CheckInput {
        CheckInput {
            root: root.to_path_buf(),
            base: self.base_ref.clone(),
            mode: self.mode.clone(),
            format: OutputFormat::Json,
            include_unchanged_tests: self.include_unchanged_tests,
            git_timeout: Some(self.git_timeout),
            ..CheckInput::default()
        }
    }

    pub(super) fn repo_config(&self) -> &RiprConfig {
        &self.repo_config
    }
}

fn session_options_object(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    let object = value.as_object()?;
    object
        .get("ripr")
        .and_then(Value::as_object)
        .or(Some(object))
}

pub(super) fn apply_session_options(
    config: &mut LspAnalysisConfig,
    options: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    if let Some(base_ref) = options
        .get("baseRef")
        .and_then(|value| value.as_str())
        .map(str::trim)
    {
        config.base_ref = if base_ref.is_empty() {
            None
        } else {
            Some(base_ref.to_string())
        };
    }

    if let Some(mode) = options
        .get("checkMode")
        .and_then(|value| value.as_str())
        .and_then(parse_mode)
    {
        config.mode = mode;
    }

    if let Some(include_unchanged_tests) = options
        .get("includeUnchangedTests")
        .and_then(|value| value.as_bool())
    {
        config.include_unchanged_tests = include_unchanged_tests;
    }

    if let Some(enable_seam_diagnostics) = options
        .get("seamDiagnostics")
        .and_then(|value| value.as_bool())
    {
        config.enable_seam_diagnostics = enable_seam_diagnostics;
    }

    if let Some(profile) = options
        .get("diagnosticProfile")
        .and_then(|value| value.as_str())
        .and_then(|value| LspDiagnosticProfile::parse(value).ok())
    {
        config.diagnostic_profile = profile;
    }

    // Lenient (#2303, #5092): a malformed initialization/pushed value is
    // ignored and the current deadline (30s default) stays in effect. The
    // pull path validates the same key fail-closed in `validate_pulled_value`.
    // Source disclosure and `ignored_initialization_option_warnings` name
    // the ignore so a default cannot masquerade as an accepted setting.
    if let Some(git_timeout_ms) = options.get("gitTimeoutMs").and_then(Value::as_u64) {
        config.git_timeout = Duration::from_millis(git_timeout_ms);
    }

    // Lenient (#1972, #5092): a malformed (wrong-typed) initialization/pushed
    // value is ignored and the current physical deadline (600s default) stays
    // in effect. A well-typed value below the 100ms floor is rejected with
    // an actionable error (#5093) and is not applied; the pull path uses the
    // same message in `validate_pulled_value`.
    if let Some(refresh_deadline_ms) = options.get("refreshDeadlineMs").and_then(Value::as_u64) {
        if refresh_deadline_ms < MIN_LSP_REFRESH_DEADLINE_MS {
            return Err(REFRESH_DEADLINE_MS_TOO_SMALL.to_string());
        }
        config.refresh_deadline = Duration::from_millis(refresh_deadline_ms);
    }
    Ok(())
}

/// Type/literal check shared by the lenient initialization path and the
/// fail-closed pull path. Presence of a supported key is not an accepted
/// requested setting (#5092, #2031).
fn session_option_value_is_valid(key: &str, value: &Value) -> bool {
    match key {
        "baseRef" => value.as_str().is_some(),
        "checkMode" => value
            .as_str()
            .is_some_and(|literal| parse_mode(literal).is_some()),
        "includeUnchangedTests" | "seamDiagnostics" => value.as_bool().is_some(),
        "diagnosticProfile" => value
            .as_str()
            .is_some_and(|literal| LspDiagnosticProfile::parse(literal).is_ok()),
        "gitTimeoutMs" => value.as_u64().is_some(),
        "refreshDeadlineMs" => value
            .as_u64()
            .is_some_and(|ms| ms >= MIN_LSP_REFRESH_DEADLINE_MS),
        _ => true,
    }
}

fn ignored_initialization_option_warning(key: &str, source: &str) -> String {
    format!(
        "ripr: ignoring malformed initializationOption '{key}' (invalid type or literal; accepted: {}); using {source} value instead",
        session_option_accepted_values(key)
    )
}

fn supported_session_options(
    options: &serde_json::Map<String, Value>,
) -> serde_json::Map<String, Value> {
    options
        .iter()
        .filter(|(key, _)| is_supported_session_option(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn is_supported_session_option(key: &str) -> bool {
    matches!(
        key,
        "baseRef"
            | "checkMode"
            | "includeUnchangedTests"
            | "seamDiagnostics"
            | "diagnosticProfile"
            | "gitTimeoutMs"
            | "refreshDeadlineMs"
    )
}

/// [`pulled_options_or_rejections`] with the rejections joined into one
/// message, as the unit tests read them.
#[cfg(test)]
pub(super) fn validated_pulled_options(values: &[Value]) -> Result<Option<Value>, String> {
    pulled_options_or_rejections(values).map_err(|rejections| {
        rejections
            .into_iter()
            .map(|rejection| rejection.detail)
            .collect::<Vec<_>>()
            .join("; ")
    })
}

/// One rejected part of a pulled `ripr` section (#15312): the rejected key
/// (`None` for a malformed response shape) and the repair detail.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PulledOptionRejection {
    pub(super) key: Option<String>,
    pub(super) detail: String,
}

impl PulledOptionRejection {
    fn shape(detail: String) -> Self {
        Self { key: None, detail }
    }
}

/// The status-payload summary of a rejected pull: the rejected key names
/// first, then the details, so a bounded rendering always keeps every key
/// name (#15312).
pub(super) fn pulled_rejection_summary(rejections: &[PulledOptionRejection]) -> String {
    let keys = rejections
        .iter()
        .filter_map(|rejection| rejection.key.as_deref())
        .map(|key| format!("`{key}`"))
        .collect::<Vec<_>>();
    let details = rejections
        .iter()
        .map(|rejection| rejection.detail.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    if keys.is_empty() {
        details
    } else {
        format!("rejected ripr settings {}: {details}", keys.join(", "))
    }
}

/// Echoed rejected values are clipped (#15312) so a long bad value cannot
/// push the key's accepted values past the client-visible message bound.
const MAX_ECHOED_PULLED_VALUE_CHARS: usize = 60;

fn clipped_value_echo(value: &Value) -> String {
    let rendered = value.to_string();
    if rendered.chars().count() <= MAX_ECHOED_PULLED_VALUE_CHARS {
        return rendered;
    }
    let mut clipped = rendered
        .chars()
        .take(MAX_ECHOED_PULLED_VALUE_CHARS)
        .collect::<String>();
    clipped.push('…');
    clipped
}

/// Validate one `workspace/configuration` response for the bounded `ripr`
/// section before anything is applied (#2031, RIPR-SPEC-0136).
///
/// The response must be an array of exactly one item matching the single
/// requested `ConfigurationItem`. A `null` item means the client holds no
/// `ripr` settings and yields no pulled layer. An object item is checked
/// key by key: supported keys with the wrong JSON type or an unknown enum
/// literal fail the whole pull (fail-closed — a silently ignored requested
/// setting would masquerade as accepted), while unsupported keys are outside
/// the governed section and ignored.
///
/// Every rejection is kept separate (#15312): one entry per rejected key (or
/// one for a malformed response shape), so a caller can bound each entry on
/// its own and no rejected key is hidden behind another one's text.
pub(super) fn pulled_options_or_rejections(
    values: &[Value],
) -> Result<Option<Value>, Vec<PulledOptionRejection>> {
    if values.len() != 1 {
        return Err(vec![PulledOptionRejection::shape(format!(
            "workspace/configuration returned {} items for one requested `ripr` section",
            values.len()
        ))]);
    }
    let Some(item) = values.first() else {
        return Err(vec![PulledOptionRejection::shape("workspace/configuration returned no items; send one item for the `ripr` section (or null)".to_string())]);
    };
    if item.is_null() {
        return Ok(None);
    }
    let Some(object) = item.as_object() else {
        return Err(vec![PulledOptionRejection::shape(format!(
            "workspace/configuration item for the `ripr` section must be an object or null, got {}; send an object of ripr settings or null",
            clipped_value_echo(item)
        ))]);
    };
    // Every rejected key is named (#15312): stopping at the first one would
    // hide the other rejected settings until the user fixed them one by one.
    let rejections = object
        .iter()
        .filter(|(key, _)| is_supported_session_option(key))
        .filter_map(|(key, value)| {
            validate_pulled_value(key, value)
                .err()
                .map(|detail| PulledOptionRejection {
                    key: Some(key.clone()),
                    detail,
                })
        })
        .collect::<Vec<_>>();
    if !rejections.is_empty() {
        return Err(rejections);
    }
    Ok(Some(Value::Object(supported_session_options(object))))
}

/// Pulled settings arrive outside the initialization-options ingress bound
/// (#2034), so each value is bounded here: a transport-sized string must
/// fail validation instead of being stored and re-rendered (#2211 review).
const MAX_PULLED_VALUE_BYTES: usize = 4096;

fn validate_pulled_value(key: &str, value: &Value) -> Result<(), String> {
    if value
        .as_str()
        .is_some_and(|text| text.len() > MAX_PULLED_VALUE_BYTES)
    {
        return Err(format!(
            "workspace/configuration value for `{key}` exceeds the {MAX_PULLED_VALUE_BYTES}-byte pulled-value bound; use a shorter value in the editor settings"
        ));
    }
    if key == "refreshDeadlineMs"
        && value
            .as_u64()
            .is_some_and(|ms| ms < MIN_LSP_REFRESH_DEADLINE_MS)
    {
        return Err(REFRESH_DEADLINE_MS_TOO_SMALL.to_string());
    }
    if session_option_value_is_valid(key, value) {
        return Ok(());
    }
    Err(format!(
        "workspace/configuration value for `{key}` has an invalid type or literal (accepted: {}); got {}; fix the value in the editor settings",
        session_option_accepted_values(key),
        clipped_value_echo(value)
    ))
}

/// What a `workspace/didChangeConfiguration` payload asked for that the push
/// path ignores (#15312): one repair line per ignored part, each naming the
/// key, its accepted values and the value received. The push path stays
/// lenient (an ignored key falls back to its repository or default value), so
/// without these lines a typo in a pushed setting looked accepted.
///
/// `null` settings carry no request. A payload that is not an object cannot
/// carry a `ripr` section at all and is reported as one shape line. A `ripr`
/// key that is neither an object nor null is reported as ignored, and the
/// flat settings beside it are still checked, because the push path applies
/// them (`session_options_object`).
#[cfg(test)]
pub(super) fn pushed_setting_rejections(settings: &Value) -> Vec<String> {
    pushed_setting_rejection_parts(settings)
        .into_iter()
        .map(|part| part.line)
        .collect()
}

/// One ignored part of a pushed payload: the display line, and the exact
/// rejected subject (key and raw value, or the malformed payload or section)
/// it came from. Display lines are clipped and normalized for the client, so
/// repeat detection compares subjects, not lines.
pub(super) struct PushedSettingRejection {
    pub(super) subject: Value,
    pub(super) line: String,
    /// The governed key for a rejected value. The push path retains the raw
    /// value in the session layer; a malformed payload or section is not
    /// retained and has no key.
    retained_key: Option<String>,
}

impl PushedSettingRejection {
    /// A malformed payload or section: nothing of it is retained, so only
    /// consecutive notifications can identify a repeat.
    pub(super) fn is_shape(&self) -> bool {
        self.retained_key.is_none()
    }
}

/// The rejected values of this push that are not already held, unrepaired,
/// in the retained session layer of `current` (#15312). The push path
/// merges partial pushes into that layer, so an invalid value stays in force
/// through pushes of other keys, unrelated settings or `null`; it was named
/// when it entered the layer and is not named again until a push repairs or
/// clears it. A changed but still invalid value is a new mistake. Malformed
/// payloads and sections are always returned; the caller decides repeats for
/// them.
pub(super) fn unannounced_pushed_rejections(
    settings: &Value,
    current: Option<&LspAnalysisConfig>,
) -> Vec<PushedSettingRejection> {
    let retained = current
        .and_then(|config| config.session_options.as_ref())
        .and_then(Value::as_object);
    pushed_setting_rejection_parts(settings)
        .into_iter()
        .filter(|part| {
            let Some(key) = part.retained_key.as_deref() else {
                return true;
            };
            let pushed = session_options_object(settings).and_then(|options| options.get(key));
            retained
                .and_then(|layer| layer.get(key))
                .is_none_or(|held| Some(held) != pushed)
        })
        .collect()
}

pub(super) fn pushed_setting_rejection_parts(settings: &Value) -> Vec<PushedSettingRejection> {
    if settings.is_null() {
        return Vec::new();
    }
    let Some(object) = settings.as_object() else {
        return vec![PushedSettingRejection {
            subject: serde_json::json!(["payload", settings]),
            line: format!(
                "workspace/didChangeConfiguration settings must be an object of ripr settings (optionally under a `ripr` key), got {}; that notification was ignored and the settings already in effect are unchanged",
                clipped_value_echo(settings)
            ),
            retained_key: None,
        }];
    };
    let mut parts = Vec::new();
    // A `ripr` key that is neither an object nor null is a malformed
    // section, not a request addressed to another server. The flat settings
    // beside it are still applied, so they are still checked below.
    if let Some(section) = object.get("ripr")
        && !section.is_object()
        && !section.is_null()
    {
        parts.push(PushedSettingRejection {
            subject: serde_json::json!(["ripr", section]),
            line: format!(
                "the pushed `ripr` section must be an object of ripr settings, got {}; that section was ignored and changed no setting",
                clipped_value_echo(section)
            ),
            retained_key: None,
        });
    }
    let Some(options) = session_options_object(settings) else {
        return parts;
    };
    parts.extend(
        options
            .iter()
            .filter(|(key, value)| is_supported_session_option(key) && !value.is_null())
            .filter_map(|(key, value)| {
                pushed_value_rejection(key, value).map(|line| PushedSettingRejection {
                    subject: serde_json::json!([key, value]),
                    line: format!("{line}; `{key}` keeps its repository or default value"),
                    retained_key: Some(key.clone()),
                })
            }),
    );
    parts
}

fn pushed_value_rejection(key: &str, value: &Value) -> Option<String> {
    if key == "refreshDeadlineMs"
        && value
            .as_u64()
            .is_some_and(|ms| ms < MIN_LSP_REFRESH_DEADLINE_MS)
    {
        return Some(format!(
            "{REFRESH_DEADLINE_MS_TOO_SMALL}; got {}",
            clipped_value_echo(value)
        ));
    }
    if session_option_value_is_valid(key, value) {
        return None;
    }
    Some(format!(
        "pushed value for `{key}` has an invalid type or literal (accepted: {}); got {}; fix the value in the editor settings",
        session_option_accepted_values(key),
        clipped_value_echo(value)
    ))
}

/// The accepted values of one supported session option, named in every
/// rejection so a user can repair the setting without reading the docs
/// (#15312). Mirrors `session_option_value_is_valid`.
fn session_option_accepted_values(key: &str) -> &'static str {
    match key {
        "baseRef" => "a Git ref string (empty for the default base)",
        "checkMode" => "\"instant\", \"draft\", \"fast\", \"deep\" or \"ready\"",
        "includeUnchangedTests" | "seamDiagnostics" => "true or false",
        "diagnosticProfile" => "\"actionable\" or \"full\"",
        "gitTimeoutMs" => "a non-negative whole number of milliseconds",
        "refreshDeadlineMs" => "a whole number of milliseconds, at least 100",
        _ => "no value (the key is not a ripr setting)",
    }
}

fn parse_mode(value: &str) -> Option<Mode> {
    match value {
        "instant" => Some(Mode::Instant),
        "draft" => Some(Mode::Draft),
        "fast" => Some(Mode::Fast),
        "deep" => Some(Mode::Deep),
        "ready" => Some(Mode::Ready),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
