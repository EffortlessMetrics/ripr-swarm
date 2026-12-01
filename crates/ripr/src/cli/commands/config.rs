//! Repository configuration commands.

use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::config::{RiprConfig, load_for_root};
use crate::output::path::human_path;
use crate::output::suppressions::load_suppressions_for_root_at;
use std::path::{Path, PathBuf};

pub(in crate::cli) fn config(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_config_help();
        return Ok(());
    }

    let Some((subcommand, rest)) = args.split_first() else {
        help::print_config_help();
        return Ok(());
    };
    if subcommand != "validate" {
        return Err(unknown_value(
            "config subcommand",
            subcommand,
            &["validate"],
        ));
    }

    println!("{}", validate_config(&parse_validate_root(rest)?)?);
    Ok(())
}

fn parse_validate_root(args: &[String]) -> Result<PathBuf, String> {
    let mut root: Option<PathBuf> = None;
    let mut rest = args;
    while let Some((flag, tail)) = rest.split_first() {
        if flag != "--root" {
            return Err(unknown_argument("config validate", flag));
        }
        // `--root` is an option token here; `./--root` names the literal path.
        let Some((value, after_value)) = tail.split_first() else {
            return Err("missing value for --root; pass a value right after it".to_string());
        };
        if value == "--root" {
            return Err("missing value for --root; pass a value right after it".to_string());
        }
        // #9008/#10542: every repeated `--root` with an identical value is
        // absorbed for scripted invocations; a conflicting one is a usage
        // error naming both values.
        let reconciled = reconcile_root(
            root.as_deref().unwrap_or(Path::new(".")),
            root.is_some(),
            value,
            "config validate",
        )?;
        root = Some(reconciled);
        rest = after_value;
    }
    Ok(root.unwrap_or_else(|| PathBuf::from(".")))
}

fn validate_config(root: &Path) -> Result<String, String> {
    if !root.is_dir() {
        return Err(format!(
            "config validate root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            root.display()
        ));
    }
    // A missing file is a valid first run, but saying "ripr.toml valid" there
    // told users a file they never wrote had been checked. Ancestor
    // discovery can also validate a parent's file the user did not point at,
    // so the success line names the file that actually governed (#9604).
    match load_for_root(root) {
        Ok(config) => {
            let mut config_line = match &config.source_path {
                // `human_path` is the lossless renderer: the escaping display
                // renderer would rewrite a real `%` or `\` in the filename and
                // name a file that does not exist (#9604 review).
                Some(path) => format!("✓ ripr.toml valid ({})", human_path(path)),
                None => "✓ no ripr.toml found; built-in defaults apply".to_string(),
            };
            for warning in &config.deprecation_warnings {
                config_line.push_str("\nwarning: ");
                config_line.push_str(warning);
            }
            validate_declared_paths(root, &config)?;
            Ok(match validate_suppressions_manifest(root, &config)? {
                Some(manifest_line) => format!("{config_line}\n{manifest_line}"),
                None => config_line,
            })
        }
        // Marker detection can refuse a root that has no config file at all
        // (Python markers in a binary without `lang-python`). That is a
        // setup advisory about a file the user never wrote, not a validation
        // failure — the command stays green and carries the note. The
        // discovered-file guard matters: a parse/read error is prefixed with
        // the file path, which can itself start with this text when a parent
        // directory is named after the marker sentence; a malformed config
        // must still fail instead of passing as an advisory (#9604 review).
        Err(error)
            if error.starts_with("Python project markers were detected")
                && !crate::config::config_discovered_for_root(root) =>
        {
            Ok(format!(
                "✓ no ripr.toml found; built-in defaults apply (note: {error})"
            ))
        }
        Err(error) => Err(error),
    }
}

/// #15495: exact-path keys name one repository file each. A path that is
/// not a file under the root is a typo or a moved file, and every consumer
/// would otherwise treat the setting as off without a word. Every missing
/// entry is listed so one run reports all of them. Existence uses the same
/// no-follow check as workspace discovery, so a linked leaf or parent, which
/// analysis would skip, counts as missing too.
fn validate_declared_paths(root: &Path, config: &RiprConfig) -> Result<(), String> {
    let analysis = config.analysis();
    let languages = config.languages();
    let mut declared: Vec<(String, String)> = Vec::new();
    for target in analysis.production_like_targets() {
        declared.push((
            "analysis.production_like_targets".to_string(),
            target.to_string_lossy().into_owned(),
        ));
    }
    for (index, harness) in analysis.test_harnesses().iter().enumerate() {
        declared.push((
            format!("analysis.test_harnesses[{index}].target"),
            harness.target.to_string_lossy().into_owned(),
        ));
    }
    for (key, files) in [
        (
            "languages.rust.handwritten_files",
            &languages.rust.handwritten_files,
        ),
        (
            "languages.python.handwritten_files",
            &languages.python.handwritten_files,
        ),
        (
            "languages.typescript.handwritten_files",
            &languages.typescript.handwritten_files,
        ),
    ] {
        for file in files {
            declared.push((key.to_string(), file.clone()));
        }
    }
    let missing: Vec<String> = declared
        .into_iter()
        .filter(|(_, path)| !crate::analysis::is_regular_source_below_root(root, Path::new(path)))
        .map(|(key, path)| format!("- {key}: `{path}`"))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "ripr.toml names {} path{} that {} not a file under {}:\n{}\nLinks are not followed. Create the file, fix the path, or remove the entry.",
        missing.len(),
        if missing.len() == 1 { "" } else { "s" },
        if missing.len() == 1 { "is" } else { "are" },
        human_path(root),
        missing.join("\n")
    ))
}

fn uninspectable_manifest(display: &str, root: &Path, error: &std::io::Error) -> String {
    format!(
        "[suppressions] path `{display}` cannot be inspected under {}: {error}; fix the path or its permissions, then re-run `ripr config validate`",
        human_path(root),
    )
}

/// #15308: the suppressions manifest the config selects is part of the
/// config. A configured file that does not exist is a typo or an uncommitted
/// file, and every consumer would otherwise read it as an empty manifest
/// without a word; a present manifest is parsed with the same parser `check`
/// uses. An absent default manifest is the normal first run and stays silent.
fn validate_suppressions_manifest(
    root: &Path,
    config: &RiprConfig,
) -> Result<Option<String>, String> {
    let relative = config.suppressions().path();
    let display = config.suppressions().display_path();
    let manifest = root.join(relative);
    // Only a confirmed absence is the silent default case; a permission or
    // other metadata error must not read as "no manifest".
    match std::fs::symlink_metadata(&manifest) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if config.suppressions().is_default() {
                return Ok(None);
            }
            return Err(format!(
                "[suppressions] path `{display}` does not exist under {}; create the file, fix the path in ripr.toml, or remove the key to use the default `{}`",
                human_path(root),
                crate::config::DEFAULT_SUPPRESSIONS_PATH,
            ));
        }
        Err(error) => return Err(uninspectable_manifest(&display, root, &error)),
        Ok(_) => {}
    }
    match std::fs::metadata(&manifest) {
        Ok(_) => {}
        // A dangling link is an entry the loader would read as an empty
        // manifest without a word, at the default path too.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "[suppressions] path `{display}` is a link that names no file under {}; fix or remove the link, then re-run `ripr config validate`",
                human_path(root),
            ));
        }
        Err(error) => return Err(uninspectable_manifest(&display, root, &error)),
    }
    match load_suppressions_for_root_at(root, relative) {
        // The path is repository text that reaches stdout through a plain
        // `println!`; failures are escaped by the CLI error sink instead.
        Ok(entries) => Ok(Some(crate::terminal_text::terminal_safe(format!(
            "✓ suppressions valid ({display}, {} entr{})",
            entries.len(),
            if entries.len() == 1 { "y" } else { "ies" }
        )))),
        Err(violations) => Err(format!(
            "{display} validation failed:\n{}\nfix the lines above, then re-run `ripr config validate`",
            violations.join("\n")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CONFIG_FILE_NAME;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("ripr-config-{label}-{nonce}"))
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
            assert_eq!(parsed, Ok(PathBuf::from("a")), "args: {repeated:?}");
        }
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
        if !message.starts_with("✓ no ripr.toml found; built-in defaults apply (note: Python project markers were detected")
        {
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
                if !error.contains("ripr.toml") || !error.contains(expected) || error.contains('\0')
                {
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
            Err("unknown config subcommand \"unknown\". Accepted: validate.".to_string())
        );
    }

    #[test]
    fn unknown_config_subcommand_suggests_validate_for_validat() {
        assert_eq!(
            config(&args(&["validat"])),
            Err(
                "unknown config subcommand \"validat\". Did you mean `validate`? Accepted: validate."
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
}

#[cfg(test)]
#[path = "config/suppressions_manifest_tests.rs"]
mod suppressions_manifest_tests;

#[cfg(test)]
#[path = "config/declared_paths_tests.rs"]
mod declared_paths_tests;
