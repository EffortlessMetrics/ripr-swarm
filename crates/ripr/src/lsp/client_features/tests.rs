#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use tower_lsp_server::ls_types::{
    ClientInfo, CodeActionClientCapabilities, CodeActionKindLiteralSupport,
    CodeActionLiteralSupport, DiagnosticClientCapabilities, GeneralClientCapabilities,
    HoverClientCapabilities, PublishDiagnosticsClientCapabilities,
    StaleRequestSupportClientCapabilities, TextDocumentClientCapabilities,
    WindowClientCapabilities, WorkspaceClientCapabilities,
};

fn params_from_json(value: serde_json::Value) -> Result<InitializeParams, String> {
    serde_json::from_value(value).map_err(|error| format!("fixture params must parse: {error}"))
}

fn minimal_standard_client() -> InitializeParams {
    InitializeParams::default()
}

fn full_modern_standard_client() -> InitializeParams {
    let mut params = InitializeParams::default();
    params.capabilities.general = Some(GeneralClientCapabilities {
        position_encodings: Some(vec![
            PositionEncodingKind::UTF8,
            PositionEncodingKind::UTF16,
        ]),
        stale_request_support: Some(StaleRequestSupportClientCapabilities {
            cancel: true,
            retry_on_content_modified: Vec::new(),
        }),
        ..GeneralClientCapabilities::default()
    });
    params.capabilities.text_document = Some(TextDocumentClientCapabilities {
        publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
            related_information: Some(true),
            version_support: Some(true),
            code_description_support: Some(true),
            data_support: Some(true),
            ..PublishDiagnosticsClientCapabilities::default()
        }),
        diagnostic: Some(DiagnosticClientCapabilities {
            related_document_support: Some(true),
            ..DiagnosticClientCapabilities::default()
        }),
        hover: Some(HoverClientCapabilities {
            content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
            ..HoverClientCapabilities::default()
        }),
        code_action: Some(CodeActionClientCapabilities {
            code_action_literal_support: Some(CodeActionLiteralSupport {
                code_action_kind: CodeActionKindLiteralSupport {
                    value_set: vec!["quickfix.ripr".to_string()],
                },
            }),
            is_preferred_support: Some(true),
            disabled_support: Some(true),
            data_support: Some(true),
            resolve_support: Some(
                tower_lsp_server::ls_types::CodeActionCapabilityResolveSupport {
                    properties: vec!["edit".to_string()],
                },
            ),
            honors_change_annotations: Some(true),
            ..CodeActionClientCapabilities::default()
        }),
        ..TextDocumentClientCapabilities::default()
    });
    params.capabilities.window = Some(WindowClientCapabilities {
        work_done_progress: Some(true),
        show_document: Some(tower_lsp_server::ls_types::ShowDocumentClientCapabilities {
            support: true,
        }),
        ..WindowClientCapabilities::default()
    });
    params.capabilities.workspace = Some(WorkspaceClientCapabilities {
        workspace_folders: Some(true),
        configuration: Some(true),
        ..WorkspaceClientCapabilities::default()
    });
    params
}

fn vscode_enhanced_client() -> Result<InitializeParams, String> {
    params_from_json(serde_json::json!({
        "processId": 4242,
        "clientInfo": {"name": "Visual Studio Code", "version": "1.90.0"},
        "rootUri": "file:///workspace/demo",
        "capabilities": {
            "general": {"positionEncodings": ["utf-16"]},
            "textDocument": {
                "publishDiagnostics": {
                    "relatedInformation": true,
                    "versionSupport": false,
                    "codeDescriptionSupport": true,
                    "dataSupport": true
                },
                "diagnostic": {"dynamicRegistration": true, "relatedDocumentSupport": false},
                "hover": {"contentFormat": ["markdown", "plaintext"]},
                "codeAction": {
                    "codeActionLiteralSupport": {
                        "codeActionKind": {"valueSet": ["quickfix.ripr", "quickfix.ripr.inspect"]}
                    },
                    "isPreferredSupport": true,
                    "disabledSupport": true,
                    "dataSupport": true,
                    "resolveSupport": {"properties": ["edit"]}
                }
            },
            "window": {"workDoneProgress": true, "showDocument": {"support": true}},
            "workspace": {
                "workspaceFolders": true,
                "configuration": true,
                "workspaceEdit": {"documentChanges": true}
            },
            "experimental": {
                "riprEditor": {
                    "version": "0.10.0",
                    "commands": ["ripr.refresh", "ripr.collectWorkspaceStatus"],
                    "guardedTestEdit": false,
                    "futureUnknownKey": {"anything": true}
                }
            }
        }
    }))
}

fn headless_agent_client() -> Result<InitializeParams, String> {
    params_from_json(serde_json::json!({
        "processId": null,
        "capabilities": {
            "general": {"positionEncodings": ["utf-8", "utf-16"]},
            "experimental": {
                "riprAgent": {
                    "protocol": "0.1",
                    "profiles": ["actionable", "full"],
                    "delivery": ["status_notifications", "pull_diagnostics"]
                }
            }
        }
    }))
}

#[test]
fn minimal_standard_client_gets_only_protocol_defaults() {
    let profile = ClientFeatureProfile::from_initialize_params(&minimal_standard_client());
    assert_eq!(profile, ClientFeatureProfile::unsupported());
    assert_eq!(
        profile.selected_position_encoding,
        PositionEncodingKind::UTF16
    );
    assert_eq!(
        profile.configuration_mode,
        ConfigurationMode::InitializationOnly
    );
    assert!(profile.ripr_editor.is_none() && profile.ripr_agent.is_none());
}

#[test]
fn full_modern_standard_client_enables_every_standard_feature() -> Result<(), String> {
    let profile = ClientFeatureProfile::from_initialize_params(&full_modern_standard_client());
    let expected_true = [
        (
            "stale_request_cancellation",
            profile.stale_request_cancellation,
        ),
        ("push_diagnostics", profile.push_diagnostics),
        ("pull_diagnostics", profile.pull_diagnostics),
        (
            "pull_diagnostic_related_documents",
            profile.pull_diagnostic_related_documents,
        ),
        (
            "publish_related_information",
            profile.publish_related_information,
        ),
        ("publish_version", profile.publish_version),
        ("publish_code_description", profile.publish_code_description),
        ("publish_data", profile.publish_data),
        ("code_action_literal", profile.code_action_literal),
        ("code_action_data", profile.code_action_data),
        ("code_action_disabled", profile.code_action_disabled),
        ("code_action_is_preferred", profile.code_action_is_preferred),
        (
            "code_action_honors_change_annotations",
            profile.code_action_honors_change_annotations,
        ),
        ("show_document", profile.show_document),
        ("work_done_progress", profile.work_done_progress),
        ("workspace_folders", profile.workspace_folders),
    ];
    for (field, value) in expected_true {
        if !value {
            return Err(format!("full modern client must advertise {field}"));
        }
    }
    assert_eq!(
        profile.selected_position_encoding,
        PositionEncodingKind::UTF16
    );
    assert_eq!(
        profile.hover_content_formats,
        vec![MarkupKind::Markdown, MarkupKind::PlainText]
    );
    assert_eq!(
        profile.code_action_kind_value_set,
        vec!["quickfix.ripr".to_string()]
    );
    assert_eq!(
        profile.code_action_resolve_properties,
        vec!["edit".to_string()]
    );
    assert_eq!(profile.configuration_mode, ConfigurationMode::Pull);
    if profile.publish_tags || profile.diagnostic_refresh || profile.code_lens_refresh {
        return Err("unadvertised optional features must stay unsupported".to_string());
    }
    Ok(())
}

/// #9604 batch G finding 30: an advertised-but-rejected `riprAgent` block
/// is a distinct session state from "never advertised" — the typed
/// rejection rides the status projection, and only a rejection (never an
/// absence, never an acceptance) can carry one.
#[test]
fn rejected_ripr_agent_blocks_surface_a_typed_rejection() -> Result<(), String> {
    let kind_at = |profile: &ClientFeatureProfile, pointer: &str| -> Result<String, String> {
        profile
            .status_projection()
            .pointer(pointer)
            .and_then(|value| value.as_str().map(str::to_string))
            .ok_or_else(|| format!("projection lost {pointer}: {}", profile.status_projection()))
    };

    let version_mismatch = params_from_json(serde_json::json!({
        "capabilities": {"experimental": {"riprAgent": {"protocol": "1.0"}}}
    }))?;
    let profile = ClientFeatureProfile::from_initialize_params(&version_mismatch);
    if profile.ripr_agent.is_some() {
        return Err("a rejected block must still fail closed to None".to_string());
    }
    if profile.ripr_agent_rejection.is_none() {
        return Err("a version mismatch must surface a typed rejection".to_string());
    }
    assert_eq!(
        kind_at(&profile, "/ripr_agent_rejection/kind")?,
        "unsupported_protocol_version",
        "version mismatch must name its reserved kind on the wire"
    );
    if kind_at(&profile, "/ripr_agent_rejection/detail")?.is_empty() {
        return Err("the rejection must carry a bounded detail".to_string());
    }
    if profile.status_projection().pointer("/ripr_agent") != Some(&serde_json::Value::Null) {
        return Err("the accepted-block projection shape must not change".to_string());
    }

    let unknown_profile = params_from_json(serde_json::json!({
        "capabilities": {"experimental": {"riprAgent": {"protocol": "0.1", "profiles": ["loud"]}}}
    }))?;
    let profile = ClientFeatureProfile::from_initialize_params(&unknown_profile);
    assert_eq!(
        kind_at(&profile, "/ripr_agent_rejection/kind")?,
        "unsupported_profile",
        "unknown profile vocabulary must name its reserved kind"
    );

    // Never advertised: no rejection, silent as before.
    let standard = params_from_json(serde_json::json!({
        "capabilities": {"textDocument": {"diagnostic": {}}}
    }))?;
    let profile = ClientFeatureProfile::from_initialize_params(&standard);
    if profile.ripr_agent_rejection.is_some() {
        return Err("an absent block must not manufacture a rejection".to_string());
    }
    if profile.status_projection().pointer("/ripr_agent_rejection")
        != Some(&serde_json::Value::Null)
    {
        return Err("an absent block must project a null rejection".to_string());
    }

    // Accepted: preferences parse and no rejection exists.
    let accepted = ClientFeatureProfile::from_initialize_params(&headless_agent_client()?);
    if accepted.ripr_agent.is_none() || accepted.ripr_agent_rejection.is_some() {
        return Err("an accepted block must surface preferences without a rejection".to_string());
    }
    Ok(())
}

#[test]
fn watched_files_relative_pattern_support_is_parsed_and_fails_closed() -> Result<(), String> {
    // #4896: root-anchored watchers are only sent as RelativePattern when
    // the client says it resolves them.
    let advertised = params_from_json(serde_json::json!({
        "capabilities": {"workspace": {"didChangeWatchedFiles": {
            "dynamicRegistration": true,
            "relativePatternSupport": true
        }}}
    }))?;
    let profile = ClientFeatureProfile::from_initialize_params(&advertised);
    assert!(profile.watched_files_dynamic_registration);
    assert!(profile.watched_files_relative_pattern_support);

    let dynamic_only = params_from_json(serde_json::json!({
        "capabilities": {"workspace": {"didChangeWatchedFiles": {
            "dynamicRegistration": true
        }}}
    }))?;
    let profile = ClientFeatureProfile::from_initialize_params(&dynamic_only);
    assert!(profile.watched_files_dynamic_registration);
    assert!(!profile.watched_files_relative_pattern_support);
    Ok(())
}

#[test]
fn vscode_enhanced_client_parses_editor_block_and_ignores_unknown_keys() -> Result<(), String> {
    let profile = ClientFeatureProfile::from_initialize_params(&vscode_enhanced_client()?);
    let editor = profile
        .ripr_editor
        .as_ref()
        .ok_or_else(|| "VS Code client must surface the riprEditor block".to_string())?;
    assert_eq!(editor.version, "0.10.0");
    assert_eq!(
        editor.commands,
        vec![
            "ripr.refresh".to_string(),
            "ripr.collectWorkspaceStatus".to_string()
        ]
    );
    assert!(!editor.guarded_test_edit);
    assert_eq!(
        profile.selected_position_encoding,
        PositionEncodingKind::UTF16
    );
    assert!(profile.pull_diagnostics && profile.work_done_progress && profile.show_document);
    assert!(profile.workspace_edit_document_changes);
    if !profile.code_action_literal || !profile.code_action_data {
        return Err("VS Code code-action support must be captured".to_string());
    }
    Ok(())
}

#[test]
fn supports_client_command_tracks_only_the_advertised_editor_commands() -> Result<(), String> {
    // An unenhanced client (no riprEditor block) supports no
    // client-executed command (#1776, RIPR-SPEC-0129).
    let unenhanced = ClientFeatureProfile::from_initialize_params(&minimal_standard_client());
    for command in [
        "ripr.copyContext",
        "ripr.openRelatedTest",
        "ripr.copyAgentVerifyCommand",
    ] {
        if unenhanced.supports_client_command(command) {
            return Err(format!("unenhanced client must not support {command}"));
        }
    }
    // An enhanced client supports exactly the advertised set.
    let enhanced = ClientFeatureProfile::from_initialize_params(&vscode_enhanced_client()?);
    for command in ["ripr.refresh", "ripr.collectWorkspaceStatus"] {
        if !enhanced.supports_client_command(command) {
            return Err(format!("advertised command {command} must be supported"));
        }
    }
    if enhanced.supports_client_command("ripr.copyContext") {
        return Err("an unadvertised command must stay unsupported".to_string());
    }
    Ok(())
}

#[test]
fn headless_agent_client_parses_agent_preferences() -> Result<(), String> {
    let profile = ClientFeatureProfile::from_initialize_params(&headless_agent_client()?);
    let agent = profile
        .ripr_agent
        .as_ref()
        .ok_or_else(|| "headless client must surface the riprAgent block".to_string())?;
    assert_eq!(agent.protocol_version.as_str(), "0.1");
    assert_eq!(
        agent.profiles,
        vec![RiprAgentProfile::Actionable, RiprAgentProfile::Full]
    );
    assert_eq!(
        agent.delivery,
        vec![
            RiprAgentDeliveryPreference::StatusNotifications,
            RiprAgentDeliveryPreference::PullDiagnostics
        ]
    );
    if profile.ripr_editor.is_some() {
        return Err("headless client advertised no riprEditor block".to_string());
    }
    Ok(())
}

#[test]
fn malformed_or_unknown_experimental_fields_fail_closed_without_breaking_the_session()
-> Result<(), String> {
    let malformed_blocks = [
        (
            "non-object riprEditor",
            serde_json::json!({"riprEditor": "yes"}),
        ),
        (
            "missing riprEditor version",
            serde_json::json!({"riprEditor": {"commands": []}}),
        ),
        (
            "wrong guardedTestEdit type",
            serde_json::json!({"riprEditor": {"version": "0.10.0", "guardedTestEdit": "yes"}}),
        ),
        (
            "unsupported riprAgent major",
            serde_json::json!({"riprAgent": {"protocol": "1.0"}}),
        ),
        (
            "unknown riprAgent profile",
            serde_json::json!({"riprAgent": {"protocol": "0.1", "profiles": ["loud"]}}),
        ),
        (
            "unknown riprAgent delivery channel",
            serde_json::json!({"riprAgent": {"protocol": "0.1", "delivery": ["pigeon"]}}),
        ),
        (
            "oversized command list",
            serde_json::json!({"riprEditor": {"version": "0.10.0", "commands": vec!["ripr.refresh"; 65]}}),
        ),
    ];
    for (label, experimental) in malformed_blocks {
        let params = params_from_json(serde_json::json!({
            "capabilities": {
                "textDocument": {"diagnostic": {}},
                "experimental": experimental,
            }
        }))?;
        let profile = ClientFeatureProfile::from_initialize_params(&params);
        if profile.ripr_editor.is_some() || profile.ripr_agent.is_some() {
            return Err(format!("{label} must fail closed to unsupported"));
        }
        if !profile.pull_diagnostics {
            return Err(format!(
                "{label} must not break the standard session negotiation"
            ));
        }
    }
    // Unknown experimental keys are not captured; a session advertising
    // only unknown blocks is indistinguishable from one advertising none.
    let unknown_only = params_from_json(serde_json::json!({
        "capabilities": {"experimental": {"riprFuture": {"anything": true}}}
    }))?;
    assert_eq!(
        ClientFeatureProfile::from_initialize_params(&unknown_only),
        ClientFeatureProfile::unsupported()
    );
    Ok(())
}

#[test]
fn absent_and_explicitly_false_capabilities_are_indistinguishable() -> Result<(), String> {
    let absent = params_from_json(serde_json::json!({
        "capabilities": {"window": {}}
    }))?;
    let explicit_false = params_from_json(serde_json::json!({
        "capabilities": {"window": {"workDoneProgress": false}}
    }))?;
    assert_eq!(
        ClientFeatureProfile::from_initialize_params(&absent),
        ClientFeatureProfile::from_initialize_params(&explicit_false)
    );
    Ok(())
}

#[test]
fn equivalent_capability_maps_with_different_key_order_select_equal_profiles() -> Result<(), String>
{
    let forward = params_from_json(serde_json::json!({
        "capabilities": {
            "general": {"positionEncodings": ["utf-8", "utf-16"]},
            "textDocument": {"diagnostic": {}, "hover": {"contentFormat": ["markdown"]}},
            "experimental": {"riprAgent": {"protocol": "0.1", "profiles": ["actionable"]}}
        }
    }))?;
    let reversed = params_from_json(serde_json::json!({
        "capabilities": {
            "experimental": {"riprAgent": {"profiles": ["actionable"], "protocol": "0.1"}},
            "textDocument": {"hover": {"contentFormat": ["markdown"]}, "diagnostic": {}},
            "general": {"positionEncodings": ["utf-8", "utf-16"]}
        }
    }))?;
    assert_eq!(
        ClientFeatureProfile::from_initialize_params(&forward),
        ClientFeatureProfile::from_initialize_params(&reversed)
    );
    Ok(())
}

#[test]
fn session_capability_identity_changes_only_when_selected_behavior_changes() -> Result<(), String> {
    let base = vscode_enhanced_client()?;

    // Client name, version, PID, and initialization options are not
    // semantic: the selected behavior is unchanged.
    let mut renamed = base.clone();
    renamed.process_id = Some(9999);
    renamed.client_info = Some(ClientInfo {
        name: "A Completely Different Client".to_string(),
        version: Some("0.0.1".to_string()),
    });
    renamed.initialization_options = Some(serde_json::json!({"checkMode": "deep"}));
    assert_eq!(
        ClientFeatureProfile::from_initialize_params(&base),
        ClientFeatureProfile::from_initialize_params(&renamed)
    );

    // A captured capability change is semantic and must change the
    // identity.
    let mut weaker = base.clone();
    weaker.capabilities.window = weaker.capabilities.window.take().map(|mut window| {
        window.work_done_progress = Some(false);
        window
    });
    if ClientFeatureProfile::from_initialize_params(&base)
        == ClientFeatureProfile::from_initialize_params(&weaker)
    {
        return Err(
            "a behavior-changing capability difference must change the profile".to_string(),
        );
    }
    Ok(())
}

#[test]
fn guarded_test_edit_requires_explicit_opt_in() -> Result<(), String> {
    for (label, experimental, expected) in [
        (
            "absent",
            serde_json::json!({"riprEditor": {"version": "0.10.0"}}),
            false,
        ),
        (
            "explicit true",
            serde_json::json!({"riprEditor": {"version": "0.10.0", "guardedTestEdit": true}}),
            true,
        ),
        (
            "explicit false",
            serde_json::json!({"riprEditor": {"version": "0.10.0", "guardedTestEdit": false}}),
            false,
        ),
    ] {
        let params = params_from_json(serde_json::json!({
            "capabilities": {"experimental": experimental}
        }))?;
        let profile = ClientFeatureProfile::from_initialize_params(&params);
        let editor = profile
            .ripr_editor
            .as_ref()
            .ok_or_else(|| format!("{label} must still parse the riprEditor block"))?;
        if editor.guarded_test_edit != expected {
            return Err(format!("{label} guarded_test_edit mismatch"));
        }
    }
    Ok(())
}

#[test]
fn status_projection_is_bounded_and_never_includes_client_identity() -> Result<(), String> {
    let mut params = full_modern_standard_client();
    params.client_info = Some(ClientInfo {
        name: "identity-must-not-leak".to_string(),
        version: Some("9.9.9".to_string()),
    });
    params.process_id = Some(31337);
    let kinds = (0..40)
        .map(|index| format!("kind.{index}"))
        .collect::<Vec<_>>();
    if let Some(code_action) = params
        .capabilities
        .text_document
        .as_mut()
        .and_then(|text_document| text_document.code_action.as_mut())
    {
        code_action.code_action_literal_support = Some(CodeActionLiteralSupport {
            code_action_kind: CodeActionKindLiteralSupport { value_set: kinds },
        });
    }
    let projection = ClientFeatureProfile::from_initialize_params(&params).status_projection();
    let rendered = projection.to_string();
    for forbidden in ["identity-must-not-leak", "9.9.9", "31337"] {
        if rendered.contains(forbidden) {
            return Err(format!(
                "status projection leaked client identity `{forbidden}`"
            ));
        }
    }
    let kinds = projection
        .get("code_action")
        .and_then(|code_action| code_action.get("kinds"))
        .ok_or_else(|| "projection must carry code-action kinds".to_string())?;
    if kinds
        .get("values")
        .and_then(|values| values.as_array())
        .is_none_or(|values| values.len() > MAX_PROJECTED_LIST_ITEMS)
    {
        return Err("status projection must cap client-advertised lists".to_string());
    }
    assert_eq!(
        kinds.get("omitted_count").and_then(|count| count.as_u64()),
        Some(24)
    );
    if projection.get("ripr_editor") != Some(&serde_json::Value::Null)
        || projection.get("ripr_agent") != Some(&serde_json::Value::Null)
    {
        return Err("absent experimental blocks must project as null".to_string());
    }
    Ok(())
}

#[test]
fn ripr_agent_entries_fail_closed_beyond_the_string_byte_bound() -> Result<(), String> {
    let overlong = "a".repeat(MAX_EXPERIMENTAL_STRING_BYTES + 1);
    for (label, block) in [
        (
            "profile",
            serde_json::json!({"protocol": "0.1", "profiles": [overlong]}),
        ),
        (
            "delivery",
            serde_json::json!({"protocol": "0.1", "delivery": [overlong]}),
        ),
    ] {
        let params = params_from_json(
            serde_json::json!({"capabilities": {"experimental": {"riprAgent": block}}}),
        )?;
        if ClientFeatureProfile::from_initialize_params(&params)
            .ripr_agent
            .is_some()
        {
            return Err(format!("over-long {label} string must fail closed"));
        }
    }
    // At the bound the string is accepted: a padded valid literal trims
    // to the closed-vocabulary entry and the block parses.
    let padded = format!("{:>width$}", "full", width = MAX_EXPERIMENTAL_STRING_BYTES);
    let params = params_from_json(
        serde_json::json!({"capabilities": {"experimental": {"riprAgent": {"protocol": "0.1", "profiles": [padded]}}}}),
    )?;
    let agent = ClientFeatureProfile::from_initialize_params(&params)
        .ripr_agent
        .ok_or_else(|| "an at-bound string must be accepted".to_string())?;
    assert_eq!(agent.profiles, vec![RiprAgentProfile::Full]);
    Ok(())
}

#[test]
fn status_projection_caps_every_projected_list() -> Result<(), String> {
    let encodings = (0..20)
        .map(|index| format!("enc-{index}"))
        .collect::<Vec<_>>();
    let formats = (0..20)
        .map(|index| {
            if index % 2 == 0 {
                "markdown"
            } else {
                "plaintext"
            }
        })
        .collect::<Vec<_>>();
    let params = params_from_json(serde_json::json!({
        "capabilities": {
            "general": {"positionEncodings": encodings},
            "textDocument": {"hover": {"contentFormat": formats}}
        }
    }))?;
    let projection = ClientFeatureProfile::from_initialize_params(&params).status_projection();
    for key in ["advertised_position_encodings", "hover_content_formats"] {
        let list = projection
            .get(key)
            .ok_or_else(|| format!("projection must carry `{key}`"))?;
        let values = list
            .get("values")
            .and_then(|values| values.as_array())
            .ok_or_else(|| format!("`{key}` must project a capped values list"))?;
        if values.len() != MAX_PROJECTED_LIST_ITEMS {
            return Err(format!(
                "`{key}` must be capped at {MAX_PROJECTED_LIST_ITEMS} entries, got {}",
                values.len()
            ));
        }
        assert_eq!(
            list.get("omitted_count").and_then(|count| count.as_u64()),
            Some(4),
            "`{key}` must disclose the omission count"
        );
    }

    // A short list projects unchanged with a zero omission count.
    let short = params_from_json(serde_json::json!({
        "capabilities": {
            "general": {"positionEncodings": ["utf-16"]},
            "textDocument": {"hover": {"contentFormat": ["markdown"]}}
        }
    }))?;
    let projection = ClientFeatureProfile::from_initialize_params(&short).status_projection();
    assert_eq!(
        projection.get("advertised_position_encodings"),
        Some(&serde_json::json!({"values": ["utf-16"], "omitted_count": 0}))
    );
    assert_eq!(
        projection.get("hover_content_formats"),
        Some(&serde_json::json!({"values": ["markdown"], "omitted_count": 0}))
    );
    Ok(())
}

#[test]
fn position_encoding_selection_matches_the_documented_preference() {
    let cases: [(&[PositionEncodingKind], PositionEncodingKind); 4] = [
        (&[], PositionEncodingKind::UTF16),
        (
            &[PositionEncodingKind::UTF8, PositionEncodingKind::UTF16],
            PositionEncodingKind::UTF16,
        ),
        (&[PositionEncodingKind::UTF8], PositionEncodingKind::UTF8),
        (
            &[PositionEncodingKind::UTF32, PositionEncodingKind::UTF8],
            PositionEncodingKind::UTF32,
        ),
    ];
    for (advertised, expected) in cases {
        assert_eq!(select_position_encoding(advertised), expected);
    }
}
