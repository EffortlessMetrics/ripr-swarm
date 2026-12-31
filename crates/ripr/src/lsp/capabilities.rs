use super::agent_protocol::server_capability;
use super::state::WorkspaceFolderSet;
use super::uri::path_from_file_uri;
use super::{
    COLLECT_CONTEXT_COMMAND, COLLECT_EVIDENCE_CONTEXT_COMMAND, COLLECT_RECEIPT_STATUS_COMMAND,
    COLLECT_REPAIR_PACKET_COMMAND, COLLECT_TOP_LIMITATION_COMMAND,
    COLLECT_WORKSPACE_STATUS_COMMAND, REFRESH_COMMAND, SHOW_RELATED_TEST_COMMAND,
};
use std::path::PathBuf;
use tower_lsp_server::ls_types::{
    CodeActionKind, CodeActionOptions, CodeActionProviderCapability, CodeLensOptions,
    DiagnosticOptions, DiagnosticServerCapabilities, ExecuteCommandOptions,
    HoverProviderCapability, InitializeParams, InitializeResult, OneOf, PositionEncodingKind,
    SaveOptions, ServerCapabilities, ServerInfo, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncOptions, TextDocumentSyncSaveOptions, WorkspaceFoldersServerCapabilities,
    WorkspaceServerCapabilities,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum WorkspaceRootResolution {
    Selected(PathBuf),
    Ambiguous(Vec<PathBuf>),
    Unavailable(String),
}

/// The closed `CodeActionOptions.code_action_kinds` hierarchy (#1829,
/// RIPR-SPEC-0129, #7773). This is the single source of truth for the
/// advertised set, and it contains exactly the kinds the emitters in
/// `lsp/actions.rs` produce: `quickfix.ripr.inspect` /
/// `quickfix.ripr.navigate` for per-diagnostic actions and
/// `source.ripr.refresh` for the workspace-level refresh. The code-action
/// parity tests in `lsp/tests.rs` assert the set both ways — every emitted
/// kind is advertised, and every advertised kind is emitted — so the
/// advertisement and the emitters cannot drift in either direction.
/// `quickfix.ripr` and `quickfix.ripr.verify` are deliberately NOT
/// advertised: no emitter produces them, and advertising a kind the server
/// never emits leaves clients that filter or keybind on the advertised set
/// with permanent silence (#7773). The closed set can grow later — adding a
/// kind once its emitter lands does not break clients. Per-diagnostic
/// actions sit under `quickfix` because VS Code's lightbulb / Quick Fix
/// menu never lists `source.*` actions (they appear only under "Source
/// Action..."); refresh is not a fix for one diagnostic, so it stays a
/// source action.
pub(super) const ADVERTISED_CODE_ACTION_KINDS: [&str; 3] = [
    "quickfix.ripr.inspect",
    "quickfix.ripr.navigate",
    "source.ripr.refresh",
];

/// Which pull-diagnostic provider the server advertises to one client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PullDiagnosticAdvertisement {
    /// The client did not advertise `textDocument.diagnostic`: push only.
    None,
    /// Document pull without `workspaceDiagnostics`. A generic pull client
    /// that sees `workspaceDiagnostics` may answer
    /// `workspace/diagnostic/refresh` with a workspace pull alone and ignore
    /// that report for every buffer it already pulls by document, so a save
    /// or `ripr.refresh` never reaches the open file (Neovim 0.12, #1630).
    /// Without the workspace provider the same client re-pulls each open
    /// document on refresh.
    DocumentOnly,
    /// Document and workspace pull, for the ripr VS Code extension, whose
    /// client re-pulls both on refresh and uses the workspace report for
    /// changed files that are not open.
    DocumentAndWorkspace,
}

impl PullDiagnosticAdvertisement {
    /// Workspace pull is advertised only to the enhanced ripr editor client
    /// (`experimental.riprEditor`), never inferred from the client name.
    pub(super) fn for_client(pull_diagnostics: bool, ripr_editor_client: bool) -> Self {
        match (pull_diagnostics, ripr_editor_client) {
            (false, _) => Self::None,
            (true, false) => Self::DocumentOnly,
            (true, true) => Self::DocumentAndWorkspace,
        }
    }
}

#[cfg(test)]
pub(super) fn initialize_result() -> InitializeResult {
    initialize_result_for_client(
        PullDiagnosticAdvertisement::DocumentAndWorkspace,
        PositionEncodingKind::UTF16,
        true,
    )
}

pub(super) fn initialize_result_for_client(
    pull_diagnostics: PullDiagnosticAdvertisement,
    position_encoding: PositionEncodingKind,
    client_sent_ripr_agent: bool,
) -> InitializeResult {
    InitializeResult {
        capabilities: ServerCapabilities {
            // Options form, not the bare `Kind`: under the LSP spec only
            // `save` opts a client into `textDocument/didSave`, and saved
            // content is what ripr analyzes. `include_text: false` keeps
            // that opt-in without the client resending the whole document:
            // the server compares its retained buffer, and a buffer whose
            // synchronization authority is unknown (#1746) never supplies
            // the save identity.
            text_document_sync: Some(TextDocumentSyncCapability::Options(
                TextDocumentSyncOptions {
                    open_close: Some(true),
                    change: Some(TextDocumentSyncKind::INCREMENTAL),
                    will_save: Some(false),
                    will_save_wait_until: Some(false),
                    save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                        include_text: Some(false),
                    })),
                },
            )),
            position_encoding: Some(position_encoding),
            diagnostic_provider: (pull_diagnostics != PullDiagnosticAdvertisement::None).then_some(
                DiagnosticServerCapabilities::Options(DiagnosticOptions {
                    inter_file_dependencies: true,
                    workspace_diagnostics: pull_diagnostics
                        == PullDiagnosticAdvertisement::DocumentAndWorkspace,
                    ..DiagnosticOptions::default()
                }),
            ),
            hover_provider: Some(HoverProviderCapability::Simple(true)),
            code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
                code_action_kinds: Some(
                    ADVERTISED_CODE_ACTION_KINDS
                        .into_iter()
                        .map(CodeActionKind::new)
                        .collect(),
                ),
                // codeAction/resolve is revalidation, not command stripping
                // (#1751, RIPR-SPEC-0129): actions are emitted fully resolved,
                // so clients without resolve support keep working; a
                // resolve-capable client re-checks the versioned payload, the
                // current snapshot, and the negotiated capability before
                // executing.
                resolve_provider: Some(true),
                ..CodeActionOptions::default()
            })),
            // Advisory codeLens: resolved lenses offer registered saved-workspace
            // refresh with the cached related-test count. No resolve
            // round-trip is needed (RIPR-SPEC-0100).
            code_lens_provider: Some(CodeLensOptions {
                resolve_provider: Some(false),
            }),
            execute_command_provider: Some(ExecuteCommandOptions {
                commands: vec![
                    REFRESH_COMMAND.to_string(),
                    COLLECT_CONTEXT_COMMAND.to_string(),
                    COLLECT_EVIDENCE_CONTEXT_COMMAND.to_string(),
                    COLLECT_WORKSPACE_STATUS_COMMAND.to_string(),
                    COLLECT_REPAIR_PACKET_COMMAND.to_string(),
                    COLLECT_TOP_LIMITATION_COMMAND.to_string(),
                    COLLECT_RECEIPT_STATUS_COMMAND.to_string(),
                    SHOW_RELATED_TEST_COMMAND.to_string(),
                ],
                ..ExecuteCommandOptions::default()
            }),
            experimental: Some(server_capability(client_sent_ripr_agent)),
            workspace: Some(WorkspaceServerCapabilities {
                workspace_folders: Some(WorkspaceFoldersServerCapabilities {
                    supported: Some(true),
                    change_notifications: Some(OneOf::Left(true)),
                }),
                ..WorkspaceServerCapabilities::default()
            }),
            ..ServerCapabilities::default()
        },
        server_info: Some(ServerInfo {
            name: "ripr".to_string(),
            version: Some(env!("CARGO_PKG_VERSION").to_string()),
        }),
        offset_encoding: None,
    }
}

/// How session configuration reaches the server for the five governed
/// session keys (#2031, RIPR-SPEC-0136). Negotiated once at `initialize`
/// from client capabilities only — never inferred from the client name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ConfigurationMode {
    /// The client answers `workspace/configuration`; the server pulls the
    /// bounded `ripr` section and re-pulls on `workspace/didChangeConfiguration`.
    Pull,
    /// The client cannot answer `workspace/configuration` but advertises
    /// `workspace/didChangeConfiguration`; pushed values keep applying.
    PushFallback,
    /// The client neither pulls nor advertises push support; initialization
    /// options are the only client-supplied settings.
    InitializationOnly,
}

impl ConfigurationMode {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Pull => "pull",
            Self::PushFallback => "push_fallback",
            Self::InitializationOnly => "initialization_only",
        }
    }
}

#[expect(
    deprecated,
    reason = "rootUri remains the LSP compatibility fallback when workspaceFolders is absent"
)]
pub(super) fn root_from_initialize_params(params: &InitializeParams) -> WorkspaceRootResolution {
    if let Some(folders) = params.workspace_folders.as_ref() {
        if folders.is_empty() {
            return WorkspaceRootResolution::Unavailable(
                "the client explicitly reported no workspace folders".to_string(),
            );
        }
        if folders.len() > 1 {
            let mut candidates = Vec::with_capacity(folders.len());
            for folder in folders {
                let Some(path) = path_from_file_uri(&folder.uri) else {
                    return WorkspaceRootResolution::Unavailable(
                        "workspace folder URI is not a valid file URI".to_string(),
                    );
                };
                candidates.push(path);
            }
            return WorkspaceRootResolution::Ambiguous(candidates);
        }
        if let Some(folder) = folders.first() {
            return path_from_workspace_folder(folder);
        }
    }

    params.root_uri.as_ref().map_or_else(
        || {
            WorkspaceRootResolution::Unavailable(
                "the client did not provide a workspace folder or root URI".to_string(),
            )
        },
        |uri| {
            path_from_file_uri(uri).map_or_else(
                || {
                    WorkspaceRootResolution::Unavailable(
                        "root URI is not a valid file URI".to_string(),
                    )
                },
                WorkspaceRootResolution::Selected,
            )
        },
    )
}

fn path_from_workspace_folder(
    folder: &tower_lsp_server::ls_types::WorkspaceFolder,
) -> WorkspaceRootResolution {
    path_from_file_uri(&folder.uri).map_or_else(
        || {
            WorkspaceRootResolution::Unavailable(
                "workspace folder URI is not a valid file URI".to_string(),
            )
        },
        WorkspaceRootResolution::Selected,
    )
}

/// Retain the canonical workspace-folder set at `initialize` (#2036,
/// RIPR-SPEC-0139) from the same inputs `root_from_initialize_params`
/// resolves: `workspaceFolders` when present, otherwise the documented
/// `rootUri` fallback. Entries canonicalize (dedup + path order) so later
/// deltas and reconciliations compare order-insensitively. An unparseable
/// list yields an empty set; the root resolution above stays the authority
/// that reports the typed unavailable state for it.
#[expect(
    deprecated,
    reason = "rootUri remains the LSP compatibility fallback when workspaceFolders is absent"
)]
pub(super) fn workspace_folder_set_from_initialize_params(
    params: &InitializeParams,
) -> (
    WorkspaceFolderSet,
    Option<super::state::WorkspaceFolderEventRejection>,
) {
    let parsed = if let Some(folders) = params.workspace_folders.as_ref() {
        super::state::WorkspaceFolderSet::from_folder_list(folders)
    } else {
        params.root_uri.as_ref().map_or_else(
            || Ok(super::state::WorkspaceFolderSet::default()),
            |uri| {
                super::state::WorkspaceFolderSet::from_folder_list(&[
                    tower_lsp_server::ls_types::WorkspaceFolder {
                        uri: uri.clone(),
                        name: "root".to_string(),
                    },
                ])
            },
        )
    };
    match parsed {
        Ok(set) => (set, None),
        Err(rejection) => (super::state::WorkspaceFolderSet::default(), Some(rejection)),
    }
}

#[cfg(test)]
mod tests;
