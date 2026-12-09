#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use serde_json::json;
use tower_lsp_server::ls_types::ClientCapabilities;

fn params_with(options: serde_json::Value) -> InitializeParams {
    InitializeParams {
        initialization_options: Some(options),
        capabilities: ClientCapabilities::default(),
        ..InitializeParams::default()
    }
}

/// Test helper mirroring the production flow: the profile is parsed once
/// from the params and passed into the config build.
fn config_from_params(params: &InitializeParams, repo_config: RiprConfig) -> LspAnalysisConfig {
    LspAnalysisConfig::from_initialize_params(
        params,
        repo_config,
        &ClientFeatureProfile::from_initialize_params(params),
    )
}

#[test]
fn seam_diagnostics_defaults_to_true_when_option_is_missing() {
    let params = params_with(json!({}));
    let config = config_from_params(&params, RiprConfig::default());
    assert!(config.enable_seam_diagnostics);
    assert_eq!(config.diagnostic_profile, LspDiagnosticProfile::Actionable);
}

#[test]
fn diagnostic_profile_init_option_selects_full_visibility() {
    let params = params_with(json!({"diagnosticProfile": "full"}));
    let config = config_from_params(&params, RiprConfig::default());
    assert_eq!(config.diagnostic_profile, LspDiagnosticProfile::Full);
}

#[test]
fn position_encoding_survives_repo_reload_and_session_option_changes() -> Result<(), String> {
    let config = LspAnalysisConfig {
        position_encoding: PositionEncodingKind::UTF8,
        ..LspAnalysisConfig::default()
    };

    let reloaded = config.reload_repo_config(RiprConfig::default());
    if reloaded.position_encoding != PositionEncodingKind::UTF8 {
        return Err("reload_repo_config dropped the negotiated position encoding".to_string());
    }

    let with_options = config
        .with_changed_session_options(&json!({ "diagnosticProfile": "full" }))
        .ok_or_else(|| "session option change should rebuild the config".to_string())?;
    if with_options.position_encoding != PositionEncodingKind::UTF8 {
        return Err(
            "with_changed_session_options dropped the negotiated position encoding".to_string(),
        );
    }
    Ok(())
}

#[test]
fn unknown_diagnostic_profile_init_option_keeps_the_default() {
    let params = params_with(json!({"diagnosticProfile": "unknown"}));
    let config = config_from_params(&params, RiprConfig::default());
    assert_eq!(config.diagnostic_profile, LspDiagnosticProfile::Actionable);
    assert_eq!(
        config
            .session_value_sources()
            .get("diagnostic_profile")
            .and_then(Value::as_str),
        Some("default")
    );
}

#[test]
fn invalid_repo_diagnostic_profile_is_rejected() {
    let error = match crate::config::tests_only_parse(
        r#"
[lsp]
diagnostic_profile = "quiet"
"#,
    ) {
        Ok(_) => "invalid diagnostic profile was accepted".to_owned(),
        Err(error) => error,
    };
    assert!(error.contains("diagnostic_profile"));
}

#[test]
fn seam_diagnostics_true_in_init_options_enables_flag() {
    let params = params_with(json!({"seamDiagnostics": true}));
    let config = config_from_params(&params, RiprConfig::default());
    assert!(config.enable_seam_diagnostics);
}

#[test]
fn seam_diagnostics_false_in_init_options_disables_default() {
    let params = params_with(json!({"seamDiagnostics": false}));
    let config = config_from_params(&params, RiprConfig::default());
    assert!(!config.enable_seam_diagnostics);
}

#[test]
fn non_boolean_seam_diagnostics_value_is_ignored() {
    let params = params_with(json!({"seamDiagnostics": "yes"}));
    let config = config_from_params(&params, RiprConfig::default());
    // Falls back to the default rather than misinterpreting a
    // string as truthy.
    assert!(config.enable_seam_diagnostics);
    assert_eq!(
        config
            .session_value_sources()
            .get("seam_diagnostics")
            .and_then(Value::as_str),
        Some("default")
    );
}

#[test]
fn parse_mode_accepts_only_known_literals() {
    let known_modes = [
        ("instant", Mode::Instant),
        ("draft", Mode::Draft),
        ("fast", Mode::Fast),
        ("deep", Mode::Deep),
        ("ready", Mode::Ready),
    ];

    for (literal, expected_mode) in known_modes {
        assert_eq!(parse_mode(literal), Some(expected_mode));
    }

    for unknown in [
        "",
        " Instant",
        "Instant",
        "INSTANT",
        "ready ",
        "deep-mode",
        "0",
        "yes",
    ] {
        assert_eq!(
            parse_mode(unknown),
            None,
            "unexpected parse for {unknown:?}"
        );
    }
}

#[test]
fn lsp_options_property_boolean_fields_match_json_booleans() {
    for include_unchanged_tests in [false, true] {
        for seam_diagnostics in [false, true] {
            let params = params_with(json!({
                "includeUnchangedTests": include_unchanged_tests,
                "seamDiagnostics": seam_diagnostics,
            }));
            let config = config_from_params(&params, RiprConfig::default());
            assert_eq!(config.include_unchanged_tests, include_unchanged_tests);
            assert_eq!(config.enable_seam_diagnostics, seam_diagnostics);
        }
    }
}

#[test]
fn repo_config_sets_defaults_when_initialization_options_are_missing() -> Result<(), String> {
    let repo_config = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "deep"
include_unchanged_tests = false

[lsp]
seam_diagnostics = true
diagnostic_profile = "full"
"#,
    )?;
    let params = params_with(json!({}));
    let config = config_from_params(&params, repo_config);

    assert_eq!(config.mode, Mode::Deep);
    assert!(!config.include_unchanged_tests);
    assert!(config.enable_seam_diagnostics);
    assert_eq!(config.diagnostic_profile, LspDiagnosticProfile::Full);
    Ok(())
}

#[test]
fn initialization_options_override_repo_config_defaults() -> Result<(), String> {
    let repo_config = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "deep"
include_unchanged_tests = false

[lsp]
seam_diagnostics = true
"#,
    )?;
    let params = params_with(json!({
        "checkMode": "instant",
        "includeUnchangedTests": true,
        "seamDiagnostics": false
    }));
    let config = config_from_params(&params, repo_config);

    assert_eq!(config.mode, Mode::Instant);
    assert!(config.include_unchanged_tests);
    assert!(!config.enable_seam_diagnostics);
    Ok(())
}

#[test]
fn repository_reload_preserves_initialization_overrides() -> Result<(), String> {
    let initial_repo = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "deep"
include_unchanged_tests = false
"#,
    )?;
    let config = LspAnalysisConfig::from_repo_config_and_options(
        initial_repo,
        Some(&json!({
            "baseRef": "origin/release",
            "checkMode": "fast",
            "includeUnchangedTests": true,
        })),
    );

    let reloaded_repo = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "ready"
include_unchanged_tests = false
"#,
    )?;
    let reloaded = config.reload_repo_config(reloaded_repo);

    assert_eq!(reloaded.base_ref.as_deref(), Some("origin/release"));
    assert_eq!(reloaded.mode, Mode::Fast);
    assert!(reloaded.include_unchanged_tests);
    Ok(())
}

#[test]
fn configuration_settings_merge_with_existing_session_options() -> Result<(), String> {
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"baseRef": "origin/main", "checkMode": "deep"})),
    );
    let Some(changed) =
        config.with_changed_session_options(&json!({"ripr": {"checkMode": "fast"}}))
    else {
        return Err("object settings should produce a config".to_string());
    };

    assert_eq!(changed.base_ref.as_deref(), Some("origin/main"));
    assert_eq!(changed.mode, Mode::Fast);
    Ok(())
}

/// #15312: the push path names each ignored value with its accepted
/// values, treats a second bad value of the same key as its own
/// rejection, and stays silent for requests it accepts or does not own.
#[test]
fn pushed_setting_rejections_name_each_ignored_part_and_nothing_else() -> Result<(), String> {
    let rejections = pushed_setting_rejections(&json!({"ripr": {
        "checkMode": "depe",
        "seamDiagnostics": "yes",
        "baseRef": "main",
        "diagnosticProfile": null,
        "unrelatedKey": 7
    }}));
    if rejections.len() != 2 {
        return Err(format!("expected two rejections: {rejections:?}"));
    }
    let joined = rejections.join(" | ");
    for needle in [
        "`checkMode`",
        "\"instant\", \"draft\", \"fast\", \"deep\" or \"ready\"",
        "got \"depe\"",
        "`seamDiagnostics`",
        "true or false",
        "got \"yes\"",
    ] {
        if !joined.contains(needle) {
            return Err(format!("rejections must contain {needle}: {joined}"));
        }
    }
    for absent in ["baseRef", "diagnosticProfile", "unrelatedKey"] {
        if joined.contains(absent) {
            return Err(format!("{absent} is not a rejection: {joined}"));
        }
    }
    // A different bad value of the same key reads differently, so a
    // caller that compares texts cannot swallow the second mistake.
    let second = pushed_setting_rejections(&json!({"checkMode": "deeep"}));
    if second.len() != 1 || !second[0].contains("got \"deeep\"") || rejections.contains(&second[0])
    {
        return Err(format!("second typo must be its own rejection: {second:?}"));
    }
    // Shapes that cannot carry a ripr section.
    for payload in [json!("instant"), json!(["a"]), json!({"ripr": "instant"})] {
        let shape = pushed_setting_rejections(&payload);
        if shape.len() != 1 || !shape[0].contains("must be an object of ripr settings") {
            return Err(format!("{payload} must be one shape rejection: {shape:?}"));
        }
    }
    // Accepted or unowned requests are silent.
    for payload in [
        json!(null),
        json!({}),
        json!({"ripr": null}),
        json!({"ripr": {"checkMode": "fast"}}),
        json!({"editor": {"formatOnSave": true}}),
        json!({"refreshDeadlineMs": 100}),
    ] {
        let none = pushed_setting_rejections(&payload);
        if !none.is_empty() {
            return Err(format!("{payload} must not be rejected: {none:?}"));
        }
    }
    // A non-object `ripr` key is reported as an ignored section; the flat
    // settings beside it are still applied, so they are still checked.
    let mixed = pushed_setting_rejections(&json!({
        "ripr": false,
        "checkMode": "fast",
        "seamDiagnostics": "yes"
    }));
    if mixed.len() != 2
        || !mixed[0].contains("`ripr` section must be an object")
        || !mixed[0].contains("that section was ignored and changed no setting")
        || mixed[0].contains("already in effect")
        || !mixed[1].contains("`seamDiagnostics`")
        || mixed
            .iter()
            .any(|line| line.contains("notification was ignored") || line.contains("checkMode"))
    {
        return Err(format!(
            "malformed section must not hide flat siblings: {mixed:?}"
        ));
    }
    // The deadline floor names the value received, so two different
    // below-floor values are two different mistakes.
    let too_small = pushed_setting_rejections(&json!({"refreshDeadlineMs": 5}));
    let also_small = pushed_setting_rejections(&json!({"refreshDeadlineMs": 50}));
    if too_small.len() != 1
        || !too_small[0].starts_with(REFRESH_DEADLINE_MS_TOO_SMALL)
        || !too_small[0].contains("; got 5;")
        || also_small.len() != 1
        || !also_small[0].contains("; got 50;")
    {
        return Err(format!(
            "deadline floor must be named with the value: {too_small:?} {also_small:?}"
        ));
    }
    // Repeat detection compares exact subjects, not clipped display
    // lines: two long values that share the clipped prefix differ.
    let long_a = format!("{}a", "x".repeat(80));
    let long_b = format!("{}b", "x".repeat(80));
    let parts_a = pushed_setting_rejection_parts(&json!({"checkMode": long_a}));
    let parts_b = pushed_setting_rejection_parts(&json!({"checkMode": long_b}));
    match (parts_a.as_slice(), parts_b.as_slice()) {
        ([a], [b]) if a.line == b.line && a.subject != b.subject => {}
        _ => {
            return Err("long values must clip to one line but keep distinct subjects".to_string());
        }
    }
    Ok(())
}

/// #15312: an invalid pushed value retained in the session layer is not
/// named again through pushes of other keys, unrelated settings or
/// `null`; a repair, a removal or a different invalid value makes the
/// same key warn again. Malformed shapes are never retained.
#[test]
fn unannounced_pushed_rejections_follow_the_retained_session_layer() -> Result<(), String> {
    let push = |config: &LspAnalysisConfig, settings: Value| {
        let named = unannounced_pushed_rejections(&settings, Some(config))
            .into_iter()
            .map(|part| part.line)
            .collect::<Vec<_>>();
        let next = config
            .with_changed_session_options(&settings)
            .unwrap_or_else(|| config.clone());
        (named, next)
    };
    let names = |named: &[String], needle: &str| named.iter().any(|line| line.contains(needle));
    let config = LspAnalysisConfig::default();
    let (named, config) = push(&config, json!({"ripr": {"checkMode": "depe"}}));
    if !names(&named, "got \"depe\"") {
        return Err(format!("first mistake must be named: {named:?}"));
    }
    // Other keys, unrelated settings and null leave the mistake in force.
    let (named, config) = push(&config, json!({"ripr": {"seamDiagnostics": true}}));
    let (named_editor, config) = push(&config, json!({"editor": {"formatOnSave": true}}));
    let (named_null, config) = push(&config, json!(null));
    if !named.is_empty() || !named_editor.is_empty() || !named_null.is_empty() {
        return Err(format!(
            "clean pushes must be silent: {named:?} {named_editor:?} {named_null:?}"
        ));
    }
    // The retained mistake re-pushed verbatim is not named again; a
    // new invalid key beside it is.
    let (named, config) = push(
        &config,
        json!({"ripr": {"checkMode": "depe", "diagnosticProfile": "loud"}}),
    );
    if named.len() != 1 || !names(&named, "`diagnosticProfile`") {
        return Err(format!("only the new mistake must be named: {named:?}"));
    }
    // A different invalid value is a new mistake.
    let (named, config) = push(&config, json!({"checkMode": "deeep"}));
    if !names(&named, "got \"deeep\"") {
        return Err(format!("a changed invalid value must be named: {named:?}"));
    }
    // A repair, then the same mistake again, names it again.
    let (_, config) = push(&config, json!({"checkMode": "fast"}));
    let (named, config) = push(&config, json!({"checkMode": "deeep"}));
    if !names(&named, "got \"deeep\"") {
        return Err(format!(
            "a repaired mistake made again must be named: {named:?}"
        ));
    }
    // Removing the key with null, then the same mistake, names it again.
    let (_, config) = push(&config, json!({"checkMode": null}));
    let (named, config) = push(&config, json!({"checkMode": "deeep"}));
    if !names(&named, "got \"deeep\"") {
        return Err(format!(
            "a cleared mistake made again must be named: {named:?}"
        ));
    }
    // Shapes are not retained: each one is returned for the caller.
    let (named, _) = push(&config, json!("instant"));
    if named.len() != 1 || !names(&named, "settings already in effect are unchanged") {
        return Err(format!("a shape is always returned: {named:?}"));
    }
    Ok(())
}

#[test]
fn unrelated_configuration_settings_do_not_trigger_session_reload() {
    assert!(!LspAnalysisConfig::has_session_option_changes(
        &json!({"editor": {"formatOnSave": true}})
    ));
}

#[test]
fn validated_pulled_options_rejects_wrong_item_count() -> Result<(), String> {
    for values in [vec![], vec![json!({}), json!({})]] {
        if validated_pulled_options(&values).is_ok() {
            return Err(format!("wrong item count must fail closed: {values:?}"));
        }
    }
    Ok(())
}

#[test]
fn validated_pulled_options_rejects_oversized_string_value() -> Result<(), String> {
    let oversized = "x".repeat(MAX_PULLED_VALUE_BYTES + 1);
    let values = vec![json!({ "baseRef": oversized })];
    if validated_pulled_options(&values).is_ok() {
        return Err("an oversized pulled string must fail closed".to_string());
    }
    Ok(())
}

#[test]
fn validated_pulled_options_accepts_null_item_as_no_settings() -> Result<(), String> {
    if validated_pulled_options(&[Value::Null])?.is_some() {
        return Err("a null item must yield no pulled layer".to_string());
    }
    Ok(())
}

#[test]
fn validated_pulled_options_rejects_non_object_item_and_bad_values() -> Result<(), String> {
    for values in [
        vec![json!("ripr")],
        vec![json!({"checkMode": "turbo"})],
        vec![json!({"checkMode": 42})],
        vec![json!({"seamDiagnostics": "yes"})],
        vec![json!({"includeUnchangedTests": 1})],
        vec![json!({"baseRef": null})],
        vec![json!({"diagnosticProfile": "quiet"})],
    ] {
        if validated_pulled_options(&values).is_ok() {
            return Err(format!("malformed pull must fail closed: {values:?}"));
        }
    }
    Ok(())
}

/// #15312: every rejected key is named with its accepted values, not
/// only the first one in map order.
#[test]
fn validated_pulled_options_names_every_rejected_key_with_accepted_values() -> Result<(), String> {
    let err = match validated_pulled_options(&[json!({
        "baseRef": 5,
        "checkMode": "bogus",
        "diagnosticProfile": "loud",
        "seamDiagnostics": "yes",
    })]) {
        Err(err) => err,
        Ok(pulled) => return Err(format!("invalid values must fail the pull: {pulled:?}")),
    };
    for needle in [
        "`baseRef`",
        "a Git ref string",
        "`checkMode`",
        "\"instant\", \"draft\", \"fast\", \"deep\" or \"ready\"",
        "`diagnosticProfile`",
        "\"actionable\" or \"full\"",
        "`seamDiagnostics`",
        "true or false",
    ] {
        if !err.contains(needle) {
            return Err(format!("the rejection must name {needle}: {err}"));
        }
    }
    // A valid sibling key is not reported as rejected.
    let err = match validated_pulled_options(&[json!({
        "checkMode": "fast",
        "diagnosticProfile": "loud",
    })]) {
        Err(err) => err,
        Ok(pulled) => return Err(format!("invalid profile must fail: {pulled:?}")),
    };
    if err.contains("`checkMode`") {
        return Err(format!("a valid key must not be named: {err}"));
    }

    // A long bad value cannot push the key's accepted values past the
    // client-visible bound: the echo is clipped and comes last.
    let long = "x".repeat(1000);
    let rejections = match pulled_options_or_rejections(&[json!({
        "diagnosticProfile": long,
        "seamDiagnostics": "yes",
        "baseRef": 5,
    })]) {
        Err(rejections) => rejections,
        Ok(pulled) => return Err(format!("invalid values must fail: {pulled:?}")),
    };
    let profile = rejections
        .iter()
        .find(|rejection| rejection.key.as_deref() == Some("diagnosticProfile"))
        .ok_or("the long value's key must be rejected")?;
    let bounded = crate::lsp::component_outcome::bounded_message(&profile.detail);
    if !bounded.contains("`diagnosticProfile`")
        || !bounded.contains("\"actionable\" or \"full\"")
        || bounded.contains(&"x".repeat(61))
    {
        return Err(format!(
            "key and accepted values must survive the bound: {bounded}"
        ));
    }
    // The status summary names every rejected key before any detail.
    let summary =
        crate::lsp::component_outcome::bounded_message(&pulled_rejection_summary(&rejections));
    for key in ["`diagnosticProfile`", "`seamDiagnostics`", "`baseRef`"] {
        if !summary.contains(key) {
            return Err(format!("the bounded summary must name {key}: {summary}"));
        }
    }
    Ok(())
}

#[test]
fn validated_pulled_options_keeps_supported_keys_and_ignores_extras() -> Result<(), String> {
    let pulled = validated_pulled_options(&[json!({
        "checkMode": "fast",
        "seamDiagnostics": false,
        "editor": {"formatOnSave": true}
    })])?
    .ok_or_else(|| "expected a pulled layer".to_string())?;
    assert_eq!(
        pulled,
        json!({"checkMode": "fast", "seamDiagnostics": false})
    );
    Ok(())
}

#[test]
fn pulled_settings_override_initialization_options_for_returned_keys() -> Result<(), String> {
    let repo_config = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "deep"
include_unchanged_tests = false
"#,
    )?;
    let config = LspAnalysisConfig::from_repo_config_and_options(
        repo_config,
        Some(&json!({"checkMode": "instant", "baseRef": "origin/init"})),
    )
    .with_pulled_options(Some(&json!({"checkMode": "ready"})));

    // The pulled key wins over the initialization option...
    assert_eq!(config.mode, Mode::Ready);
    // ...while keys the pull did not return fall back to initialization
    // options, then repository defaults.
    assert_eq!(config.base_ref.as_deref(), Some("origin/init"));
    assert!(!config.include_unchanged_tests);
    assert!(config.enable_seam_diagnostics);
    Ok(())
}

#[test]
fn empty_pull_layer_restores_initialization_and_repo_precedence() -> Result<(), String> {
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"checkMode": "fast"})),
    )
    .with_pulled_options(Some(&json!({"checkMode": "deep"})));
    assert_eq!(config.mode, Mode::Deep);

    let cleared = config.with_pulled_options(None);
    assert_eq!(cleared.mode, Mode::Fast);
    if cleared.pulled_options.is_some() {
        return Err("an empty pull must clear the retained pulled layer".to_string());
    }
    Ok(())
}

#[test]
fn repository_reload_preserves_pulled_overrides() -> Result<(), String> {
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"checkMode": "instant", "baseRef": "origin/init"})),
    )
    .with_pulled_options(Some(&json!({"checkMode": "ready"})));

    let reloaded_repo = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "draft"
include_unchanged_tests = false
"#,
    )?;
    let reloaded = config.reload_repo_config(reloaded_repo);

    assert_eq!(reloaded.mode, Mode::Ready);
    assert_eq!(reloaded.base_ref.as_deref(), Some("origin/init"));
    assert!(!reloaded.include_unchanged_tests);
    Ok(())
}

#[test]
fn session_option_change_preserves_pulled_layer() -> Result<(), String> {
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"checkMode": "instant"})),
    )
    .with_pulled_options(Some(&json!({"checkMode": "deep"})));
    let Some(changed) = config.with_changed_session_options(&json!({"checkMode": "fast"})) else {
        return Err("session option change should rebuild the config".to_string());
    };
    // The pulled layer still wins for checkMode even though the pushed
    // session option changed.
    assert_eq!(changed.mode, Mode::Deep);
    Ok(())
}

#[test]
fn effective_settings_eq_ignores_layer_representation() -> Result<(), String> {
    let from_repo = LspAnalysisConfig::from_repo_config_and_options(
        crate::config::tests_only_parse("[analysis]\nmode = \"fast\"\n")?,
        None,
    );
    let from_pull = LspAnalysisConfig::from_repo_config_and_options(RiprConfig::default(), None)
        .with_pulled_options(Some(&json!({"checkMode": "fast"})));
    if from_repo == from_pull {
        return Err("distinct retained layers must remain distinguishable".to_string());
    }
    if !from_repo.effective_settings_eq(&from_pull) {
        return Err("same effective settings must compare equal".to_string());
    }
    let different = from_pull.with_pulled_options(Some(&json!({"checkMode": "deep"})));
    if from_pull.effective_settings_eq(&different) {
        return Err("different effective settings must compare unequal".to_string());
    }
    Ok(())
}

#[test]
fn session_value_sources_disclose_per_field_origin() -> Result<(), String> {
    let repo_config = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "deep"

[lsp]
diagnostic_profile = "full"
"#,
    )?;
    let config = LspAnalysisConfig::from_repo_config_and_options(
        repo_config,
        Some(&json!({"baseRef": "origin/init"})),
    )
    .with_pulled_options(Some(&json!({"seamDiagnostics": false})));
    let sources = config.session_value_sources();
    assert_eq!(
        sources.get("base_ref").and_then(Value::as_str),
        Some("initialization")
    );
    assert_eq!(
        sources.get("check_mode").and_then(Value::as_str),
        Some("repo")
    );
    assert_eq!(
        sources.get("seam_diagnostics").and_then(Value::as_str),
        Some("pulled")
    );
    assert_eq!(
        sources.get("diagnostic_profile").and_then(Value::as_str),
        Some("repo")
    );
    assert_eq!(
        sources
            .get("include_unchanged_tests")
            .and_then(Value::as_str),
        Some("default")
    );
    Ok(())
}

#[test]
fn malformed_initialization_option_does_not_claim_initialization_source() -> Result<(), String> {
    // #5092: map membership is not an accepted requested setting. A
    // wrong-cased `checkMode` stays the default and must disclose the
    // fallback source, not `initialization`.
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"checkMode": "Deep"})),
    );
    if config.mode != Mode::Draft {
        return Err(format!(
            "malformed checkMode must keep the draft default, got {:?}",
            config.mode
        ));
    }
    let sources = config.session_value_sources();
    match sources.get("check_mode").and_then(Value::as_str) {
        Some("initialization") => {
            return Err(
                "a silently ignored checkMode must not disclose source initialization".to_string(),
            );
        }
        Some("default") => {}
        other => {
            return Err(format!(
                "ignored checkMode must disclose the default fallback, got {other:?}"
            ));
        }
    }
    let warnings = config.ignored_initialization_option_warnings();
    let expected = ignored_initialization_option_warning("checkMode", "default");
    if warnings != [expected.clone()] {
        return Err(format!(
            "expected one bounded warning {expected:?}, got {warnings:?}"
        ));
    }
    if warnings.iter().any(|warning| warning.contains("Deep")) {
        return Err(
            "the bounded warning must name the key and reason without echoing the rejected value"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn valid_initialization_check_mode_still_claims_initialization_source() -> Result<(), String> {
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"checkMode": "deep"})),
    );
    if config.mode != Mode::Deep {
        return Err(format!(
            "valid checkMode deep must apply, got {:?}",
            config.mode
        ));
    }
    let sources = config.session_value_sources();
    if sources.get("check_mode").and_then(Value::as_str) != Some("initialization") {
        return Err(format!(
            "applied checkMode must disclose initialization, got {:?}",
            sources.get("check_mode")
        ));
    }
    if !config.ignored_initialization_option_warnings().is_empty() {
        return Err(format!(
            "an applied checkMode must not emit an ignore warning, got {:?}",
            config.ignored_initialization_option_warnings()
        ));
    }
    Ok(())
}

#[test]
fn malformed_initialization_option_discloses_repo_fallback_source() -> Result<(), String> {
    let repo_config = crate::config::tests_only_parse(
        r#"
[analysis]
mode = "fast"
"#,
    )?;
    let config = LspAnalysisConfig::from_repo_config_and_options(
        repo_config,
        Some(&json!({"checkMode": "Deep"})),
    );
    if config.mode != Mode::Fast {
        return Err(format!(
            "ignored checkMode must keep the repository mode, got {:?}",
            config.mode
        ));
    }
    let sources = config.session_value_sources();
    if sources.get("check_mode").and_then(Value::as_str) != Some("repo") {
        return Err(format!(
            "ignored checkMode with a repository value must disclose repo, got {:?}",
            sources.get("check_mode")
        ));
    }
    let warnings = config.ignored_initialization_option_warnings();
    let expected = ignored_initialization_option_warning("checkMode", "repo");
    if warnings != [expected.clone()] {
        return Err(format!(
            "expected repo-fallback warning {expected:?}, got {warnings:?}"
        ));
    }
    Ok(())
}

#[test]
fn git_timeout_ms_applies_from_initialization_options() -> Result<(), String> {
    // #2303: a valid `gitTimeoutMs` session value sets the cooperative
    // per-invocation git deadline, and `check_input` is the one place
    // that threads it into the analysis input.
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"gitTimeoutMs": 45_000})),
    );
    if config.git_timeout != Duration::from_secs(45) {
        return Err(format!(
            "expected a 45s deadline, got {:?}",
            config.git_timeout
        ));
    }
    let input = config.check_input(Path::new("/workspace"));
    if input.git_timeout != Some(Duration::from_secs(45)) {
        return Err(format!(
            "check_input must carry the configured deadline, got {:?}",
            input.git_timeout
        ));
    }
    Ok(())
}

#[test]
fn git_timeout_ms_defaults_to_thirty_seconds() -> Result<(), String> {
    let config = LspAnalysisConfig::default();
    if config.git_timeout != Duration::from_millis(DEFAULT_LSP_GIT_TIMEOUT_MS) {
        return Err(format!(
            "expected the 30s default, got {:?}",
            config.git_timeout
        ));
    }
    let input = config.check_input(Path::new("/workspace"));
    if input.git_timeout != Some(Duration::from_secs(30)) {
        return Err(format!(
            "default check_input must carry the 30s deadline, got {:?}",
            input.git_timeout
        ));
    }
    Ok(())
}

#[test]
fn git_timeout_ms_malformed_initialization_value_keeps_default() -> Result<(), String> {
    // #2303: the initialization/push path is lenient — a malformed value
    // is ignored and the 30s default stays in effect.
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"gitTimeoutMs": "fast"})),
    );
    if config.git_timeout != Duration::from_millis(DEFAULT_LSP_GIT_TIMEOUT_MS) {
        return Err(format!(
            "a malformed value must keep the 30s default, got {:?}",
            config.git_timeout
        ));
    }
    if config
        .session_value_sources()
        .get("git_timeout_ms")
        .and_then(Value::as_str)
        != Some("default")
    {
        return Err(
            "a silently ignored gitTimeoutMs must disclose default, not initialization".to_string(),
        );
    }
    Ok(())
}

#[test]
fn validated_pulled_options_rejects_wrong_typed_git_timeout_ms() -> Result<(), String> {
    // #2303: the pull path is fail-closed — a supported key with the
    // wrong JSON type fails the whole pull instead of being silently
    // ignored.
    let ok = validated_pulled_options(&[json!({"gitTimeoutMs": 45_000})])?;
    if ok.is_none() {
        return Err("a numeric gitTimeoutMs pull must validate".to_string());
    }
    let err = match validated_pulled_options(&[json!({"gitTimeoutMs": "45000"})]) {
        Err(err) => err,
        Ok(_) => return Err("a string gitTimeoutMs must fail the pull".to_string()),
    };
    if !err.contains("gitTimeoutMs") {
        return Err(format!("the failure must name the key, got: {err}"));
    }
    Ok(())
}

#[test]
fn session_value_sources_disclose_git_timeout_ms_origin() -> Result<(), String> {
    // #2303: the default, initialization, and pulled origins are all
    // distinguishable for the new key; there is no `ripr.toml` slot.
    let default_sources = LspAnalysisConfig::default().session_value_sources();
    if default_sources
        .get("git_timeout_ms")
        .and_then(Value::as_str)
        != Some("default")
    {
        return Err("unset gitTimeoutMs must disclose as default".to_string());
    }
    let init_sources = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"gitTimeoutMs": 45_000})),
    )
    .session_value_sources();
    if init_sources.get("git_timeout_ms").and_then(Value::as_str) != Some("initialization") {
        return Err("initialization gitTimeoutMs must disclose as initialization".to_string());
    }
    let pulled_sources = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"gitTimeoutMs": 45_000})),
    )
    .with_pulled_options(Some(&json!({"gitTimeoutMs": 60_000})))
    .session_value_sources();
    if pulled_sources.get("git_timeout_ms").and_then(Value::as_str) != Some("pulled") {
        return Err("pulled gitTimeoutMs must disclose as pulled".to_string());
    }
    Ok(())
}

#[test]
fn effective_settings_eq_compares_git_timeout() -> Result<(), String> {
    // #2303: a re-pull that changes only the deadline is NOT a no-op —
    // it must reschedule analysis like any other effective change.
    let base = LspAnalysisConfig::default();
    let changed = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"gitTimeoutMs": 45_000})),
    );
    if base.effective_settings_eq(&changed) {
        return Err("a changed deadline must not compare equal".to_string());
    }
    let same = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"gitTimeoutMs": 30_000})),
    );
    if !base.effective_settings_eq(&same) {
        return Err("an explicit 30s must equal the default".to_string());
    }
    Ok(())
}

#[test]
fn refresh_deadline_ms_applies_from_initialization_options() -> Result<(), String> {
    // #1972: a valid `refreshDeadlineMs` session value sets the physical
    // deadline for one refresh analysis attempt.
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"refreshDeadlineMs": 120_000})),
    );
    if config.refresh_deadline != Duration::from_mins(2) {
        return Err(format!(
            "expected a 120s deadline, got {:?}",
            config.refresh_deadline
        ));
    }
    Ok(())
}

#[test]
fn refresh_deadline_ms_defaults_to_ten_minutes() -> Result<(), String> {
    let config = LspAnalysisConfig::default();
    if config.refresh_deadline != Duration::from_millis(DEFAULT_LSP_REFRESH_DEADLINE_MS) {
        return Err(format!(
            "expected the 600s default, got {:?}",
            config.refresh_deadline
        ));
    }
    Ok(())
}

#[test]
fn refresh_deadline_ms_malformed_initialization_value_keeps_default() -> Result<(), String> {
    // #1972: the initialization/push path is lenient — a malformed value
    // is ignored and the 600s default stays in effect.
    let config = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"refreshDeadlineMs": "soon"})),
    );
    if config.refresh_deadline != Duration::from_millis(DEFAULT_LSP_REFRESH_DEADLINE_MS) {
        return Err(format!(
            "a malformed value must keep the 600s default, got {:?}",
            config.refresh_deadline
        ));
    }
    if config
        .session_value_sources()
        .get("refresh_deadline_ms")
        .and_then(Value::as_str)
        != Some("default")
    {
        return Err(
            "a silently ignored refreshDeadlineMs must disclose default, not initialization"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn validated_pulled_options_rejects_wrong_typed_refresh_deadline_ms() -> Result<(), String> {
    // #1972: the pull path is fail-closed — a supported key with the
    // wrong JSON type fails the whole pull instead of being silently
    // ignored.
    let ok = validated_pulled_options(&[json!({"refreshDeadlineMs": 120_000})])?;
    if ok.is_none() {
        return Err("a numeric refreshDeadlineMs pull must validate".to_string());
    }
    let err = match validated_pulled_options(&[json!({"refreshDeadlineMs": "120000"})]) {
        Err(err) => err,
        Ok(_) => return Err("a string refreshDeadlineMs must fail the pull".to_string()),
    };
    if !err.contains("refreshDeadlineMs") {
        return Err(format!("the failure must name the key, got: {err}"));
    }
    Ok(())
}

#[test]
fn session_value_sources_disclose_refresh_deadline_ms_origin() -> Result<(), String> {
    // #1972: the default, initialization, and pulled origins are all
    // distinguishable for the new key; there is no `ripr.toml` slot.
    let default_sources = LspAnalysisConfig::default().session_value_sources();
    if default_sources
        .get("refresh_deadline_ms")
        .and_then(Value::as_str)
        != Some("default")
    {
        return Err("unset refreshDeadlineMs must disclose as default".to_string());
    }
    let init_sources = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"refreshDeadlineMs": 120_000})),
    )
    .session_value_sources();
    if init_sources
        .get("refresh_deadline_ms")
        .and_then(Value::as_str)
        != Some("initialization")
    {
        return Err("initialization refreshDeadlineMs must disclose as initialization".to_string());
    }
    let pulled_sources = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"refreshDeadlineMs": 120_000})),
    )
    .with_pulled_options(Some(&json!({"refreshDeadlineMs": 180_000})))
    .session_value_sources();
    if pulled_sources
        .get("refresh_deadline_ms")
        .and_then(Value::as_str)
        != Some("pulled")
    {
        return Err("pulled refreshDeadlineMs must disclose as pulled".to_string());
    }
    Ok(())
}

#[test]
fn effective_settings_eq_compares_refresh_deadline() -> Result<(), String> {
    // #1972: a re-pull that changes only the physical deadline is NOT a
    // no-op — it must reschedule analysis like any other effective change.
    let base = LspAnalysisConfig::default();
    let changed = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"refreshDeadlineMs": 120_000})),
    );
    if base.effective_settings_eq(&changed) {
        return Err("a changed deadline must not compare equal".to_string());
    }
    let same = LspAnalysisConfig::from_repo_config_and_options(
        RiprConfig::default(),
        Some(&json!({"refreshDeadlineMs": 600_000})),
    );
    if !base.effective_settings_eq(&same) {
        return Err("an explicit 600s must equal the default".to_string());
    }
    Ok(())
}
