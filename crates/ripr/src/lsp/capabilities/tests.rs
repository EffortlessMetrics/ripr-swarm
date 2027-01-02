#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::super::client_features::ClientFeatureProfile;
use super::*;
use tower_lsp_server::ls_types::{
    DiagnosticClientCapabilities, DiagnosticWorkspaceClientCapabilities, GeneralClientCapabilities,
    TextDocumentClientCapabilities, WindowClientCapabilities, WorkspaceClientCapabilities,
};

fn params_with_position_encodings(
    encodings: Option<Vec<PositionEncodingKind>>,
) -> InitializeParams {
    let mut params = InitializeParams::default();
    params.capabilities.general = Some(GeneralClientCapabilities {
        position_encodings: encodings,
        ..GeneralClientCapabilities::default()
    });
    params
}

#[test]
fn negotiate_prefers_utf16_when_the_client_supports_it() {
    let params = params_with_position_encodings(Some(vec![
        PositionEncodingKind::UTF8,
        PositionEncodingKind::UTF16,
    ]));
    assert_eq!(
        ClientFeatureProfile::from_initialize_params(&params).selected_position_encoding,
        PositionEncodingKind::UTF16
    );
}

#[test]
fn negotiate_selects_utf8_when_the_client_advertises_only_utf8() {
    let params = params_with_position_encodings(Some(vec![PositionEncodingKind::UTF8]));
    assert_eq!(
        ClientFeatureProfile::from_initialize_params(&params).selected_position_encoding,
        PositionEncodingKind::UTF8
    );
}

#[test]
fn negotiate_defaults_to_utf16_when_the_client_advertises_nothing() {
    for params in [
        params_with_position_encodings(None),
        params_with_position_encodings(Some(vec![])),
        InitializeParams::default(),
    ] {
        assert_eq!(
            ClientFeatureProfile::from_initialize_params(&params).selected_position_encoding,
            PositionEncodingKind::UTF16
        );
    }
}

#[test]
fn initialize_result_advertises_incremental_saved_workspace_sync() -> Result<(), String> {
    let Some(TextDocumentSyncCapability::Options(options)) =
        initialize_result().capabilities.text_document_sync
    else {
        return Err("expected explicit textDocumentSync options".to_string());
    };
    if options.open_close != Some(true)
        || options.change != Some(TextDocumentSyncKind::INCREMENTAL)
        || options.will_save != Some(false)
        || options.will_save_wait_until != Some(false)
    {
        return Err("textDocumentSync options drifted from the saved-workspace contract".into());
    }
    let Some(TextDocumentSyncSaveOptions::SaveOptions(save)) = options.save else {
        return Err("expected explicit save options".to_string());
    };
    if save.include_text != Some(false) {
        return Err("didSave text must remain optional for saved-workspace authority".into());
    }
    Ok(())
}

#[test]
fn initialize_result_echoes_the_negotiated_position_encoding() {
    let result = initialize_result_for_client(
        PullDiagnosticAdvertisement::DocumentAndWorkspace,
        PositionEncodingKind::UTF8,
        false,
    );
    assert_eq!(
        result.capabilities.position_encoding,
        Some(PositionEncodingKind::UTF8)
    );
}

#[test]
fn initialize_result_advertises_the_fail_closed_agent_capability() -> Result<(), String> {
    let result = initialize_result();
    let experimental = result
        .capabilities
        .experimental
        .ok_or_else(|| "expected experimental LSP capabilities".to_string())?;
    if experimental != server_capability(true) {
        return Err("initialize capability drifted from the protocol authority".to_string());
    }
    Ok(())
}

#[test]
fn initialize_result_advertises_pull_diagnostic_provider() -> Result<(), String> {
    let provider = initialize_result()
        .capabilities
        .diagnostic_provider
        .ok_or_else(|| "pull diagnostic provider was not advertised".to_string())?;
    let DiagnosticServerCapabilities::Options(options) = provider else {
        return Err("expected static diagnostic options".to_string());
    };
    if !options.inter_file_dependencies || !options.workspace_diagnostics {
        return Err("diagnostic provider lost workspace dependency support".to_string());
    }
    Ok(())
}

#[test]
fn initialize_result_advertises_code_action_resolve_provider() -> Result<(), String> {
    // #1751, RIPR-SPEC-0129: resolve is advertised as revalidation.
    let result = initialize_result();
    let Some(CodeActionProviderCapability::Options(options)) =
        result.capabilities.code_action_provider
    else {
        return Err("expected static code action options".to_string());
    };
    if options.resolve_provider != Some(true) {
        return Err("codeAction/resolve support was not advertised".to_string());
    }
    Ok(())
}

#[test]
fn push_only_client_does_not_receive_pull_provider_advertisement() -> Result<(), String> {
    if initialize_result_for_client(
        PullDiagnosticAdvertisement::None,
        PositionEncodingKind::UTF16,
        false,
    )
    .capabilities
    .diagnostic_provider
    .is_some()
    {
        return Err("push-only client received a pull provider".to_string());
    }
    if initialize_result_for_client(
        PullDiagnosticAdvertisement::DocumentOnly,
        PositionEncodingKind::UTF16,
        false,
    )
    .capabilities
    .diagnostic_provider
    .is_none()
    {
        return Err("pull-capable client lost pull provider".to_string());
    }
    Ok(())
}

fn advertised_workspace_diagnostics(
    pull_diagnostics: PullDiagnosticAdvertisement,
) -> Result<bool, String> {
    match initialize_result_for_client(pull_diagnostics, PositionEncodingKind::UTF16, false)
        .capabilities
        .diagnostic_provider
    {
        Some(DiagnosticServerCapabilities::Options(options)) => Ok(options.workspace_diagnostics),
        other => Err(format!("expected static diagnostic options, got {other:?}")),
    }
}

#[test]
fn generic_pull_client_gets_document_pull_without_workspace_pull() -> Result<(), String> {
    // #1630: Neovim 0.12 answers `workspace/diagnostic/refresh` with a
    // workspace pull only when the server advertises it, and ignores
    // that report for buffers it pulls by document, so the open file
    // never refreshes. A generic client is offered document pull only.
    let generic = PullDiagnosticAdvertisement::for_client(true, false);
    assert_eq!(generic, PullDiagnosticAdvertisement::DocumentOnly);
    if advertised_workspace_diagnostics(generic)? {
        return Err("generic pull client was offered workspace pull".to_string());
    }
    let enhanced = PullDiagnosticAdvertisement::for_client(true, true);
    assert_eq!(enhanced, PullDiagnosticAdvertisement::DocumentAndWorkspace);
    if !advertised_workspace_diagnostics(enhanced)? {
        return Err("the ripr editor client lost workspace pull".to_string());
    }
    assert_eq!(
        PullDiagnosticAdvertisement::for_client(false, true),
        PullDiagnosticAdvertisement::None
    );
    Ok(())
}

#[test]
fn work_done_progress_requires_window_capability() -> Result<(), String> {
    let mut capable = InitializeParams::default();
    capable.capabilities.window = Some(WindowClientCapabilities {
        work_done_progress: Some(true),
        ..WindowClientCapabilities::default()
    });
    if !ClientFeatureProfile::from_initialize_params(&capable).work_done_progress {
        return Err("window.workDoneProgress=true must enable progress".to_string());
    }

    let mut declined = InitializeParams::default();
    declined.capabilities.window = Some(WindowClientCapabilities {
        work_done_progress: Some(false),
        ..WindowClientCapabilities::default()
    });
    if ClientFeatureProfile::from_initialize_params(&declined).work_done_progress
        || ClientFeatureProfile::from_initialize_params(&InitializeParams::default())
            .work_done_progress
    {
        return Err("missing or declined window.workDoneProgress must disable progress".into());
    }
    Ok(())
}

#[test]
fn code_lens_refresh_follows_workspace_capability() -> Result<(), String> {
    let mut supported = InitializeParams::default();
    supported.capabilities.workspace = Some(WorkspaceClientCapabilities {
        code_lens: Some(
            tower_lsp_server::ls_types::CodeLensWorkspaceClientCapabilities {
                refresh_support: Some(true),
            },
        ),
        ..WorkspaceClientCapabilities::default()
    });
    if !ClientFeatureProfile::from_initialize_params(&supported).code_lens_refresh {
        return Err("workspace.codeLens.refreshSupport=true must enable refresh".to_string());
    }

    let mut declined = InitializeParams::default();
    declined.capabilities.workspace = Some(WorkspaceClientCapabilities {
        code_lens: Some(
            tower_lsp_server::ls_types::CodeLensWorkspaceClientCapabilities {
                refresh_support: Some(false),
            },
        ),
        ..WorkspaceClientCapabilities::default()
    });
    if ClientFeatureProfile::from_initialize_params(&declined).code_lens_refresh {
        return Err("workspace.codeLens.refreshSupport=false must disable refresh".to_string());
    }

    let mut present_without_flag = InitializeParams::default();
    present_without_flag.capabilities.workspace = Some(WorkspaceClientCapabilities {
        code_lens: Some(
            tower_lsp_server::ls_types::CodeLensWorkspaceClientCapabilities {
                refresh_support: None,
            },
        ),
        ..WorkspaceClientCapabilities::default()
    });
    if ClientFeatureProfile::from_initialize_params(&present_without_flag).code_lens_refresh
        || ClientFeatureProfile::from_initialize_params(&InitializeParams::default())
            .code_lens_refresh
    {
        return Err("absent workspace.codeLens.refreshSupport must disable refresh".to_string());
    }
    Ok(())
}

#[test]
fn configuration_mode_follows_workspace_capabilities() -> Result<(), String> {
    let mut pull = InitializeParams::default();
    pull.capabilities.workspace = Some(WorkspaceClientCapabilities {
        configuration: Some(true),
        ..WorkspaceClientCapabilities::default()
    });
    if ClientFeatureProfile::from_initialize_params(&pull).configuration_mode
        != ConfigurationMode::Pull
    {
        return Err("workspace.configuration=true must negotiate pull mode".to_string());
    }

    let mut declined = InitializeParams::default();
    declined.capabilities.workspace = Some(WorkspaceClientCapabilities {
        configuration: Some(false),
        ..WorkspaceClientCapabilities::default()
    });
    if ClientFeatureProfile::from_initialize_params(&declined).configuration_mode
        != ConfigurationMode::InitializationOnly
    {
        return Err("workspace.configuration=false must not negotiate pull mode".to_string());
    }

    let mut push = InitializeParams::default();
    push.capabilities.workspace = Some(WorkspaceClientCapabilities {
        did_change_configuration: Some(
            tower_lsp_server::ls_types::DidChangeConfigurationClientCapabilities {
                dynamic_registration: Some(true),
            },
        ),
        ..WorkspaceClientCapabilities::default()
    });
    if ClientFeatureProfile::from_initialize_params(&push).configuration_mode
        != ConfigurationMode::PushFallback
    {
        return Err(
            "didChangeConfiguration support without pull must negotiate push fallback".to_string(),
        );
    }

    if ClientFeatureProfile::from_initialize_params(&InitializeParams::default()).configuration_mode
        != ConfigurationMode::InitializationOnly
    {
        return Err("empty capabilities must negotiate initialization-only mode".to_string());
    }
    Ok(())
}

#[test]
fn pull_mode_requires_text_document_diagnostic_capability() -> Result<(), String> {
    let mut pull = InitializeParams::default();
    pull.capabilities.text_document = Some(TextDocumentClientCapabilities {
        diagnostic: Some(DiagnosticClientCapabilities::default()),
        ..TextDocumentClientCapabilities::default()
    });
    let profile = ClientFeatureProfile::from_initialize_params(&pull);
    if !profile.pull_diagnostics || profile.diagnostic_refresh {
        return Err("pull-only capability was classified incorrectly".to_string());
    }

    let mut push = InitializeParams::default();
    push.capabilities.workspace = Some(WorkspaceClientCapabilities {
        diagnostics: Some(DiagnosticWorkspaceClientCapabilities {
            refresh_support: Some(true),
        }),
        ..WorkspaceClientCapabilities::default()
    });
    let profile = ClientFeatureProfile::from_initialize_params(&push);
    if profile.pull_diagnostics || !profile.diagnostic_refresh {
        return Err("push refresh capability was classified incorrectly".to_string());
    }

    let neither = ClientFeatureProfile::from_initialize_params(&InitializeParams::default());
    if neither.pull_diagnostics || neither.diagnostic_refresh {
        return Err("empty capabilities were classified as pull-capable".to_string());
    }
    Ok(())
}
