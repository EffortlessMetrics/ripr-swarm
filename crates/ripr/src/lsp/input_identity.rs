use super::config::LspAnalysisConfig;
use crate::app::Mode;
use crate::domain::LanguageId;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Versioned semantic inputs that identify one LSP analysis session state.
///
/// This is deliberately a pure data model. Computing content identities,
/// resolving a base revision, and deciding which filesystem changes matter are
/// separate concerns owned by the reload and analysis layers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct LspAnalysisInputIdentity {
    /// The selected root remains part of the session identity even when two
    /// repositories contain equivalent source and configuration.
    pub(super) effective_root: PathBuf,
    pub(super) saved_workspace_revision: u64,
    pub(super) repository_config_identity: Option<String>,
    pub(super) session_options_identity: Option<String>,
    pub(super) requested_base: Option<String>,
    pub(super) resolved_base: Option<String>,
    pub(super) mode: Mode,
    pub(super) profile: String,
    pub(super) enabled_languages: Vec<String>,
    pub(super) manifest_identity: Option<String>,
    pub(super) lockfile_identity: Option<String>,
    pub(super) analyzer_version: String,
    pub(super) schema_version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct InputIdentityComponents {
    repository_config_identity: Option<String>,
    session_options_identity: Option<String>,
    requested_base: Option<String>,
    resolved_base: Option<String>,
}

impl LspAnalysisInputIdentity {
    #[expect(
        clippy::too_many_arguments,
        reason = "identity construction keeps the versioned input fields explicit"
    )]
    fn new(
        effective_root: PathBuf,
        saved_workspace_revision: u64,
        components: InputIdentityComponents,
        mode: Mode,
        profile: impl Into<String>,
        enabled_languages: impl IntoIterator<Item = LanguageId>,
        manifest_identity: Option<String>,
        lockfile_identity: Option<String>,
        analyzer_version: impl Into<String>,
        schema_version: impl Into<String>,
    ) -> Self {
        let mut enabled_languages = enabled_languages
            .into_iter()
            .map(|language| language.as_str().to_string())
            .collect::<Vec<_>>();
        enabled_languages.sort_unstable();
        enabled_languages.dedup();

        Self {
            effective_root,
            saved_workspace_revision,
            repository_config_identity: components.repository_config_identity,
            session_options_identity: components.session_options_identity,
            requested_base: components.requested_base,
            resolved_base: components.resolved_base,
            mode,
            profile: profile.into(),
            enabled_languages,
            manifest_identity,
            lockfile_identity,
            analyzer_version: analyzer_version.into(),
            schema_version: schema_version.into(),
        }
    }

    /// Compatibility constructor for test fixtures that do not own a
    /// scheduler-resolved record. Production refresh construction goes
    /// through [`Self::from_refresh_inputs_with_git`] with the scheduler's
    /// one record.
    #[cfg(test)]
    pub(super) fn from_refresh_inputs(
        effective_root: PathBuf,
        saved_workspace_revision: u64,
        config: &LspAnalysisConfig,
    ) -> Self {
        // Resolve the Git inputs once and delegate to the record-consuming
        // constructor (#2000, RIPR-SPEC-0142) so this compatibility path and
        // the scheduler path produce byte-identical identities.
        let git_inputs = super::git_inputs::ResolvedGitInputs::resolve(
            &effective_root,
            config.base_ref.as_deref(),
            None,
        );
        Self::from_refresh_inputs_with_git(
            effective_root,
            saved_workspace_revision,
            config,
            &git_inputs,
        )
    }

    /// Build the identity from the one typed Git-input record resolved for
    /// the refresh request (#2000, RIPR-SPEC-0142). The record's resolved
    /// base is consumed verbatim — this constructor never re-resolves — so
    /// the identity, the scheduler dedup decision, and the committed
    /// snapshot all share exactly one resolution per accepted refresh.
    pub(super) fn from_refresh_inputs_with_git(
        effective_root: PathBuf,
        saved_workspace_revision: u64,
        config: &LspAnalysisConfig,
        git_inputs: &super::git_inputs::ResolvedGitInputs,
    ) -> Self {
        let enabled_languages = config.repo_config().languages().enabled();
        let (manifest_identity, lockfile_identity) =
            crate::analysis::seam_cache::workspace_named_file_identities(&effective_root);
        // The session-settings fingerprint hashes the RESOLVED effective
        // values, and it is present whenever any layer supplied session
        // settings: the workspace/configuration pull rewrites which layer
        // retains them (the initialization layer can shrink to empty when
        // the pull covers every key), and that bookkeeping is not an
        // analysis input — hashing it made every request after the pull
        // supersede the just-committed snapshot, withdrawing full-seam
        // evidence the explicit refresh had published (#7408 matrix).
        let session_options_identity =
            (config.session_options.is_some() || config.pulled_options.is_some()).then(|| {
                crate::config::config_fingerprint(&format!(
                    "base_ref={:?};mode={};include_unchanged_tests={};seam_diagnostics={}",
                    config.base_ref,
                    config.mode.as_str(),
                    config.include_unchanged_tests,
                    config.enable_seam_diagnostics
                ))
            });
        Self::new(
            effective_root.clone(),
            saved_workspace_revision,
            InputIdentityComponents {
                repository_config_identity: config
                    .repo_config()
                    .source_text()
                    .map(crate::config::config_text_identity),
                session_options_identity,
                requested_base: config.base_ref.clone(),
                resolved_base: git_inputs.resolved_base().map(str::to_string),
            },
            config.mode.clone(),
            config.diagnostic_profile.as_str(),
            enabled_languages.iter().copied(),
            manifest_identity,
            lockfile_identity,
            env!("CARGO_PKG_VERSION"),
            "lsp-analysis-input-v1",
        )
    }

    /// Stable opaque identity for status, snapshot provenance, and client
    /// comparisons. The individual fields remain internal authority; the
    /// published value is deliberately bounded and does not expose config
    /// contents or absolute paths.
    pub(super) fn stable_id(&self) -> String {
        format!(
            "input:{}",
            crate::config::config_fingerprint(&self.canonical_identity_text())
        )
    }

    fn canonical_root_spelling(root: &Path) -> String {
        crate::output::path::path_identity_key_on(root, cfg!(windows), false)
    }

    /// Semantic identity text. Deadlines, position encoding, PID, client
    /// name, and wall-clock time are not inputs.
    fn canonical_identity_text(&self) -> String {
        format!(
            "root={};saved_revision={};repo_config={:?};session_options={:?};requested_base={:?};resolved_base={:?};mode={};profile={};languages={};manifest={:?};lockfile={:?};analyzer={};schema={}",
            Self::canonical_root_spelling(&self.effective_root),
            self.saved_workspace_revision,
            self.repository_config_identity,
            self.session_options_identity,
            self.requested_base,
            self.resolved_base,
            self.mode.as_str(),
            self.profile,
            self.enabled_languages.join(","),
            self.manifest_identity,
            self.lockfile_identity,
            self.analyzer_version,
            self.schema_version,
        )
    }

    /// The Git input resolution state derived from the identity's own
    /// requested/resolved base pair (#2000, RIPR-SPEC-0142). Pure projection
    /// of existing identity fields — no additional resolution state is
    /// stored on the identity.
    fn git_input_resolution(&self) -> &'static str {
        match (
            self.requested_base.as_deref(),
            self.resolved_base.as_deref(),
        ) {
            (None, _) => "loader_default",
            (Some(_), Some(_)) => "resolved",
            (Some(_), None) => "unresolved",
        }
    }

    /// Produce the bounded, producer-owned input view used by workspace
    /// status. This is metadata for lifecycle recovery, not a replacement for
    /// the opaque stable identity used by semantic consumers.
    pub(super) fn status_payload(&self) -> Value {
        let root = Self::canonical_root_spelling(&self.effective_root);
        serde_json::json!({
            "input_identity": self.stable_id(),
            "root_identity": format!("root:{}", crate::config::config_fingerprint(&root)),
            "effective_root": self.effective_root,
            "saved_workspace_revision": self.saved_workspace_revision,
            "repository_config_identity": self.repository_config_identity,
            "session_options_identity": self.session_options_identity,
            "requested_base": self.requested_base,
            "resolved_base": self.resolved_base,
            "git_input_resolution": self.git_input_resolution(),
            "mode": self.mode.as_str(),
            "profile": self.profile,
            "enabled_languages": self.enabled_languages,
            "manifest_identity": self.manifest_identity,
            "lockfile_identity": self.lockfile_identity,
            "analyzer_version": self.analyzer_version,
            "schema_version": self.schema_version,
        })
    }
}

#[cfg(test)]
mod tests;
