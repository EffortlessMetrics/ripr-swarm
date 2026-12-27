#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;
use crate::config::CONFIG_FILE_NAME;
use std::fs;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn temp_dir(label: &str) -> PathBuf {
    let suffix = crate::testing::unique_temp_suffix();
    std::env::temp_dir().join(format!("ripr-config-{label}-{suffix}"))
}

fn temp_workspace(label: &str) -> Result<PathBuf, String> {
    let root = temp_dir(label);
    fs::create_dir_all(&root).map_err(|err| format!("create temp workspace: {err}"))?;
    Ok(root)
}

#[test]
fn validate_root_repeats_beyond_two_identical_values_are_absorbed() {
    // #13326 review: scripted invocations may repeat --root any number
    // of times; only a conflicting value is a usage error.
    for repeated in [
        vec!["--root", "a"],
        vec!["--root", "a", "--root", "a"],
        vec!["--root", "a", "--root", "a", "--root", "a"],
    ] {
        let parsed = parse_validate_root(&args(&repeated));
        assert_eq!(parsed, Ok((PathBuf::from("a"), true)), "args: {repeated:?}");
    }
}

#[test]
fn validate_without_root_is_implicit_so_the_workspace_root_is_resolved() {
    // #20508: only an untyped root may widen to the workspace root.
    assert_eq!(
        parse_validate_root(&args(&[])),
        Ok((PathBuf::from("."), false))
    );
    assert_eq!(
        parse_validate_root(&args(&["--root", "."])),
        Ok((PathBuf::from("."), true))
    );
}

#[test]
fn validate_root_conflict_names_both_values() -> Result<(), String> {
    match parse_validate_root(&args(&["--root", "a", "--root", "b"])) {
        Ok(root) => Err(format!("conflicting roots must refuse, got {root:?}")),
        Err(error) => {
            if !(error.contains("'a'") && error.contains("'b'")) {
                return Err(format!("the conflict error must name both values: {error}"));
            }
            Ok(())
        }
    }
}

#[test]
fn validate_root_missing_value_and_unknown_argument_keep_their_errors() -> Result<(), String> {
    for (case, argv, needle) in [
        ("bare --root", vec!["--root"], "missing value for --root"),
        (
            "--root as the value",
            vec!["--root", "--root"],
            "missing value for --root",
        ),
        (
            "a stray token",
            vec!["--root", "a", "b"],
            "unknown config validate argument",
        ),
    ] {
        match parse_validate_root(&args(&argv)) {
            Ok(root) => {
                return Err(format!("{case} must refuse, got {root:?}"));
            }
            Err(error) => {
                if !error.contains(needle) {
                    return Err(format!("{case} must report '{needle}', got: {error}"));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn validate_accepts_a_valid_root_config() -> Result<(), String> {
    let root = temp_dir("valid");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(
        root.join(CONFIG_FILE_NAME),
        "[analysis]\nmode = \"draft\"\ninclude_unchanged_tests = true\n",
    )
    .map_err(|error| error.to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let message = result?;
    // #9604 batch B: the success line names the file that governed, so
    // ancestor discovery cannot silently validate a parent's config.
    if !message.starts_with("✓ ripr.toml valid (") || !message.contains(CONFIG_FILE_NAME) {
        return Err(format!(
            "valid configuration returned the wrong success message: {message}"
        ));
    }
    Ok(())
}

#[test]
fn validate_accepts_a_missing_config_using_built_in_defaults() -> Result<(), String> {
    let root = temp_dir("missing");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    if result? != "✓ no ripr.toml found; built-in defaults apply" {
        return Err("missing configuration returned the wrong success message".to_string());
    }
    Ok(())
}

#[test]
fn validate_names_the_discovered_file_losslessly() -> Result<(), String> {
    // #9604 review: a real `%` in a directory name must survive the
    // success line. The escaping display renderer would rewrite it and
    // name a file that does not exist.
    let root = temp_dir("lossless").join("100%");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(
        root.join(CONFIG_FILE_NAME),
        "[analysis]\nmode = \"draft\"\ninclude_unchanged_tests = true\n",
    )
    .map_err(|error| error.to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let message = result?;
    if !message.starts_with("✓ ripr.toml valid (") || !message.contains("100%") {
        return Err(format!(
            "the success line must name the discovered file losslessly: {message}"
        ));
    }
    Ok(())
}

#[test]
fn validate_rejects_a_malformed_config_under_a_marker_named_root() -> Result<(), String> {
    // #9604 review: loader errors are prefixed with the file path, which
    // can itself start with the marker sentence when a parent directory
    // is named after it. The advisory branch must not swallow a real
    // parse failure.
    let parent = temp_dir("marker-named-root");
    let root = parent.join("Python project markers were detected");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(root.join(CONFIG_FILE_NAME), "not = [valid toml\n")
        .map_err(|error| error.to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&parent).map_err(|error| error.to_string())?;
    result
        .err()
        .ok_or_else(|| {
            "a malformed config must fail even when the root path starts with the marker sentence"
                .to_string()
        })
        .map(|_| ())
}

#[cfg(not(feature = "lang-python"))]
#[test]
fn validate_carries_python_marker_refusal_as_an_advisory() -> Result<(), String> {
    // Without `lang-python`, marker detection refuses a marker-only root;
    // `config validate` downgrades that to a green advisory because the
    // user never wrote a config file (#9604).
    let root = temp_dir("python-marker-advisory");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(root.join("pyproject.toml"), "[project]\nname = \"demo\"\n")
        .map_err(|error| error.to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let message = result?;
    if !message.starts_with(
        "✓ no ripr.toml found; built-in defaults apply (note: Python project markers were detected",
    ) {
        return Err(format!(
            "marker refusal must stay a green advisory naming the note: {message}"
        ));
    }
    Ok(())
}

#[test]
fn validate_rejects_missing_and_file_roots() -> Result<(), String> {
    let missing = temp_dir("missing-root");
    let missing_error = validate_config(&missing).err().ok_or_else(|| {
        "a nonexistent validation root must not use built-in defaults".to_string()
    })?;
    if !missing_error.contains("is not a directory") {
        return Err(format!("unexpected missing-root error: {missing_error}"));
    }

    let file_root = temp_dir("file-root");
    fs::write(&file_root, "not a directory\n").map_err(|error| error.to_string())?;
    let file_error = validate_config(&file_root)
        .err()
        .ok_or_else(|| "a file validation root must not use built-in defaults".to_string())?;
    fs::remove_file(&file_root).map_err(|error| error.to_string())?;
    if !file_error.contains("is not a directory") {
        return Err(format!("unexpected file-root error: {file_error}"));
    }
    Ok(())
}

#[test]
fn validate_rejects_a_nul_path_in_valid_toml() -> Result<(), String> {
    let root = temp_dir("nul-path");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(
        root.join(CONFIG_FILE_NAME),
        r#"[suppressions]
path = ".ripr/suppressions\u0000.toml"
"#,
    )
    .map_err(|error| error.to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let error = result
        .err()
        .ok_or_else(|| "an unusable path must not validate".to_string())?;
    assert!(error.contains("ripr.toml"), "{error}");
    assert!(
        error.contains("suppressions.path must not contain NUL characters"),
        "{error}"
    );
    assert!(!error.contains('\0'));
    Ok(())
}

#[test]
fn validate_rejects_unusable_perl_executable_paths() -> Result<(), String> {
    let root = temp_dir("perl-executable");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let result = (|| {
        for (value, expected) in [
            ("''", "perl.executable must not be empty"),
            (
                r#""tools/\u0000exporter""#,
                "perl.executable must not contain NUL characters",
            ),
        ] {
            fs::write(
                root.join(CONFIG_FILE_NAME),
                format!("[perl]\nexecutable = {value}\n"),
            )
            .map_err(|error| error.to_string())?;
            let error = validate_config(&root)
                .err()
                .ok_or_else(|| format!("unusable Perl executable {value} validated"))?;
            if !error.contains("ripr.toml") || !error.contains(expected) || error.contains('\0') {
                return Err(format!("unexpected executable validation error: {error:?}"));
            }
        }
        Ok(())
    })();
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    result
}

#[test]
fn validate_reports_line_column_for_semantic_mode_error() -> Result<(), String> {
    let root = temp_dir("semantic-line");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let source = "[analysis]\nmode = \"bad\"\n";
    fs::write(root.join(CONFIG_FILE_NAME), source).map_err(|error| error.to_string())?;

    let diagnostic = match crate::config::parse_config_diagnostic(source) {
        Ok(_) => return Err("invalid mode must fail parse".to_string()),
        Err(diagnostic) => diagnostic,
    };
    let location = diagnostic
        .location
        .as_ref()
        .ok_or_else(|| "expected exact coordinates on invalid mode".to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let error = match result {
        Ok(message) => {
            return Err(format!("invalid mode unexpectedly passed with {message}"));
        }
        Err(error) => error,
    };
    let first_line = error.lines().next().unwrap_or("");
    let needle = format!(":{}:{}:", location.start.line, location.start.column);
    if !first_line.contains(&needle) {
        return Err(format!(
            "expected semantic coordinates {needle} in {first_line}"
        ));
    }
    Ok(())
}

#[test]
fn validate_returns_the_loader_error_for_invalid_toml() -> Result<(), String> {
    let root = temp_dir("invalid");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(root.join(CONFIG_FILE_NAME), "[analysis\n").map_err(|error| error.to_string())?;

    let result = validate_config(&root);
    fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let error = match result {
        Ok(message) => {
            return Err(format!(
                "invalid TOML unexpectedly passed validation with {message}"
            ));
        }
        Err(error) => error,
    };
    if !error.contains("ripr.toml") || !error.contains("invalid ripr.toml") {
        return Err(format!("expected a path-qualified TOML error, got {error}"));
    }
    Ok(())
}

#[test]
fn unknown_config_subcommand_lists_validate_without_a_near_miss() {
    assert_eq!(
        config(&args(&["unknown"])),
        Err("unknown config subcommand \"unknown\". Accepted: show, validate.".to_string())
    );
}

#[test]
fn unknown_config_subcommand_suggests_validate_for_validat() {
    assert_eq!(
        config(&args(&["validat"])),
        Err(
            "unknown config subcommand \"validat\". Did you mean `validate`? Accepted: show, validate."
                .to_string()
        )
    );
}

#[test]
fn validate_parser_rejects_unknown_arguments_and_missing_root() -> Result<(), String> {
    let cases = [
        (
            args(&["validate", "--root"]),
            "missing value for --root; pass a value right after it".to_string(),
        ),
        (
            args(&["validate", "--wat"]),
            "unknown config validate argument \"--wat\". Run `ripr config validate --help`."
                .to_string(),
        ),
        (
            args(&["validate", "--root", "/tmp/workspace", "extra"]),
            "unknown config validate argument \"extra\". Run `ripr config validate --help`."
                .to_string(),
        ),
    ];
    for (input, expected) in cases {
        let actual = config(&input);
        if actual != Err(expected.clone()) {
            return Err(format!("expected {expected:?}, got {actual:?}"));
        }
    }
    Ok(())
}

/// #16387: `config show` lists detected languages, so a walk that stopped at
/// its entry budget must say so; a complete walk adds no warning.
#[test]
fn show_discloses_a_partial_language_scan() -> Result<(), String> {
    let root = temp_workspace("show-partial-scan")?;
    for index in 0..4 {
        fs::write(root.join(format!("note-{index}.txt")), "")
            .map_err(|err| format!("write note: {err}"))?;
    }
    let options = |json| ConfigShowOptions {
        root: root.clone(),
        root_explicit: true,
        json,
    };
    let disclosure = "language detection partial";

    let partial = show_config_with_budget(&options(false), 1)?;
    assert!(partial.contains(disclosure), "{partial}");
    let partial: serde_json::Value =
        serde_json::from_str(&show_config_with_budget(&options(true), 1)?)
            .map_err(|err| format!("parse show JSON: {err}"))?;
    assert!(
        partial["warnings"].to_string().contains(disclosure),
        "{partial}"
    );

    let complete = show_config(&options(false))?;
    assert!(!complete.contains(disclosure), "{complete}");
    Ok(())
}

#[test]
fn show_without_ripr_toml_reports_built_in_defaults_and_auto_detected_languages()
-> Result<(), String> {
    let root = temp_workspace("show-defaults")?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|err| format!("write Cargo.toml: {err}"))?;
    // Without the Python language the loader refuses a Python project it cannot
    // analyze, so the marker is written only where the detection is asserted.
    #[cfg(feature = "lang-python")]
    fs::write(
        root.join("pyproject.toml"),
        "[project]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|err| format!("write pyproject.toml: {err}"))?;

    let human = show_config(&ConfigShowOptions {
        root: root.clone(),
        root_explicit: true,
        json: false,
    })?;
    assert!(
        human.contains("Config: built-in defaults (no ripr.toml found)"),
        "expected built-in defaults in human output: {human}"
    );
    assert!(
        human.contains("(auto-detected)"),
        "expected auto-detected provenance in human output: {human}"
    );
    assert!(
        human.contains("mode: draft (default)"),
        "expected default draft mode in human output: {human}"
    );
    assert!(
        human.contains("include_unchanged_tests: true (default)"),
        "expected the check default for unchanged tests in human output: {human}"
    );
    assert!(
        human.contains("path: .ripr/suppressions.toml (default)"),
        "expected default suppressions path in human output: {human}"
    );

    let json_text = show_config(&ConfigShowOptions {
        root: root.clone(),
        root_explicit: true,
        json: true,
    })?;
    let doc: serde_json::Value =
        serde_json::from_str(&json_text).map_err(|err| format!("parse show JSON: {err}"))?;
    assert_eq!(doc["schema_version"], "0.1");
    assert_eq!(doc["kind"], "config_show");
    assert_eq!(doc["source"]["kind"], "built_in_defaults");
    assert!(doc["source"]["path"].is_null());
    assert_eq!(doc["languages"]["provenance"], "auto-detected");
    let detected = doc["languages"]["detected"]
        .as_array()
        .ok_or_else(|| "languages.detected must be an array".to_string())?;
    assert!(
        detected.iter().any(|v| v == "rust"),
        "expected rust in detected: {detected:?}"
    );
    #[cfg(feature = "lang-python")]
    assert!(
        detected.iter().any(|v| v == "python"),
        "expected python in detected: {detected:?}"
    );
    assert_eq!(doc["analysis"]["mode"], "draft");
    assert_eq!(doc["analysis"]["mode_explicit"], false);
    assert_eq!(doc["analysis"]["include_unchanged_tests"], true);
    assert_eq!(doc["analysis"]["include_unchanged_tests_explicit"], false);
    assert_eq!(doc["oracles"]["snapshot_strength"], "medium");
    assert_eq!(doc["oracles"]["mock_expectation_strength"], "medium");
    assert_eq!(doc["oracles"]["broad_error_strength"], "weak");
    assert_eq!(doc["severity"]["findings"]["exposed"], "info");
    assert_eq!(doc["severity"]["seams"]["ungripped"], "warning");
    assert_eq!(doc["lsp"]["seam_diagnostics"], true);
    assert_eq!(doc["lsp"]["diagnostic_profile"], "actionable");
    assert_eq!(
        doc["reports"]["max_related_tests"],
        crate::config::DEFAULT_CONTEXT_RELATED_TESTS
    );
    assert_eq!(doc["suppressions"]["path"], ".ripr/suppressions.toml");
    assert_eq!(doc["suppressions"]["is_default"], true);
    Ok(())
}

#[test]
fn show_with_explicit_ripr_toml_reports_file_path_and_pinned_settings() -> Result<(), String> {
    let root = temp_workspace("show-explicit")?;
    fs::write(
        root.join("ripr.toml"),
        r#"[languages]
enabled = ["rust"]

[analysis]
mode = "deep"

[oracles]
snapshot_strength = "strong"
mock_expectation_strength = "weak"
broad_error_strength = "smoke"

[severity.findings]
exposed = "note"

[severity.seams]
ungripped = "info"

[lsp]
seam_diagnostics = false
diagnostic_profile = "full"

[reports]
max_related_tests = 7

[suppressions]
path = "custom/suppressions.toml"
"#,
    )
    .map_err(|err| format!("write ripr.toml: {err}"))?;

    let human = show_config(&ConfigShowOptions {
        root: root.clone(),
        root_explicit: true,
        json: false,
    })?;
    assert!(
        human.contains("ripr.toml") && !human.contains("built-in defaults"),
        "expected explicit ripr.toml path in human output: {human}"
    );
    assert!(
        human.contains("Languages: rust (explicit)"),
        "expected explicit language provenance: {human}"
    );
    assert!(
        human.contains("mode: deep") && !human.contains("mode: deep (default)"),
        "expected explicit mode: {human}"
    );
    assert!(
        human.contains("max_related_tests: 7"),
        "expected custom max_related_tests: {human}"
    );
    assert!(
        human
            .lines()
            .any(|line| line == "  path: custom/suppressions.toml"),
        "expected custom suppressions path: {human}"
    );

    let json_text = show_config(&ConfigShowOptions {
        root: root.clone(),
        root_explicit: true,
        json: true,
    })?;
    let doc: serde_json::Value =
        serde_json::from_str(&json_text).map_err(|err| format!("parse show JSON: {err}"))?;
    assert_eq!(doc["source"]["kind"], "file");
    assert!(
        doc["source"]["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("ripr.toml")),
        "expected source.path ending in ripr.toml: {doc}"
    );
    assert_eq!(doc["languages"]["enabled"], serde_json::json!(["rust"]));
    assert_eq!(doc["languages"]["provenance"], "explicit");
    assert_eq!(doc["analysis"]["mode"], "deep");
    assert_eq!(doc["analysis"]["mode_explicit"], true);
    assert_eq!(doc["oracles"]["snapshot_strength"], "strong");
    assert_eq!(doc["oracles"]["mock_expectation_strength"], "weak");
    assert_eq!(doc["oracles"]["broad_error_strength"], "smoke");
    assert_eq!(doc["severity"]["findings"]["exposed"], "note");
    assert_eq!(doc["severity"]["seams"]["ungripped"], "info");
    assert_eq!(doc["lsp"]["seam_diagnostics"], false);
    assert_eq!(doc["lsp"]["diagnostic_profile"], "full");
    assert_eq!(doc["reports"]["max_related_tests"], 7);
    assert_eq!(doc["suppressions"]["path"], "custom/suppressions.toml");
    assert_eq!(doc["suppressions"]["is_default"], false);
    Ok(())
}

#[test]
fn show_reports_loader_warnings_in_human_and_json() -> Result<(), String> {
    // `[languages.python]` under an enabled list without python loads but has
    // no effect; `config show` must carry the loader's warning, not drop it.
    let root = temp_workspace("show-load-warning")?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"rust\"]\n\n[languages.python]\nhandwritten_files = [\"gen/own.py\"]\n",
    )
    .map_err(|err| format!("write ripr.toml: {err}"))?;
    let expected =
        "[languages.python] has no effect because languages.enabled does not list `python`";

    let human = show_config(&ConfigShowOptions {
        root: root.clone(),
        root_explicit: true,
        json: false,
    })?;
    assert!(
        human
            .lines()
            .any(|line| line.starts_with("Warning: ") && line.contains(expected)),
        "expected the loader warning line in human output: {human}"
    );

    let json_text = show_config(&ConfigShowOptions {
        root: root.clone(),
        root_explicit: true,
        json: true,
    })?;
    let doc: serde_json::Value =
        serde_json::from_str(&json_text).map_err(|err| format!("parse show JSON: {err}"))?;
    let warnings = doc["warnings"]
        .as_array()
        .ok_or_else(|| format!("expected a warnings array: {doc}"))?;
    assert_eq!(warnings.len(), 1, "expected one loader warning: {doc}");
    assert!(
        warnings
            .first()
            .and_then(serde_json::Value::as_str)
            .is_some_and(|w| w.contains(expected)),
        "expected the loader warning in JSON: {doc}"
    );
    Ok(())
}

#[test]
fn show_parser_rejects_unknown_arguments_and_missing_root() -> Result<(), String> {
    let cases = [
        (
            args(&["show", "--root"]),
            "missing value for --root; pass a value right after it".to_string(),
        ),
        (
            args(&["show", "--root", "--json"]),
            "missing value for --root; pass a value right after it".to_string(),
        ),
        (
            args(&["show", "--wat"]),
            "unknown config show argument \"--wat\". Run `ripr config show --help`.".to_string(),
        ),
        (
            args(&["show", "--root", "/tmp/workspace", "extra"]),
            "unknown config show argument \"extra\". Run `ripr config show --help`.".to_string(),
        ),
    ];
    for (input, expected) in cases {
        let actual = config(&input);
        if actual != Err(expected.clone()) {
            return Err(format!("expected {expected:?}, got {actual:?}"));
        }
    }
    Ok(())
}

#[test]
fn show_rejects_malformed_ripr_toml() -> Result<(), String> {
    let root = temp_workspace("show-invalid")?;
    fs::write(root.join("ripr.toml"), "[analysis\n")
        .map_err(|err| format!("write invalid ripr.toml: {err}"))?;
    let err = match show_config(&ConfigShowOptions {
        root,
        root_explicit: true,
        json: true,
    }) {
        Ok(output) => {
            return Err(format!(
                "malformed ripr.toml must fail config show, got: {output}"
            ));
        }
        Err(err) => err,
    };
    assert!(
        err.contains("ripr.toml"),
        "expected path-qualified config error, got: {err}"
    );
    Ok(())
}
