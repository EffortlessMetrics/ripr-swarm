//! Repository configuration commands.

use super::doctor::language_detection_partial_advisory;
use crate::app::Mode;
use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::config::language_detection::{
    DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES, detect_languages_with_budget,
};
use crate::config::{
    LspDiagnosticProfile, RiprConfig, empty_enabled_languages_advisory,
    languages_enabled_is_explicit, load_for_root,
};
use crate::output::path::human_path;
use crate::output::suppressions::load_suppressions_for_root_at;
use std::path::{Path, PathBuf};

#[path = "config/show_sections.rs"]
mod show_sections;
#[path = "config/spelling.rs"]
mod spelling;

pub(in crate::cli) fn config(args: &[String]) -> Result<(), String> {
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_config_help();
        return Ok(());
    };
    if subcommand == "--help" || subcommand == "-h" {
        help::print_config_help();
        return Ok(());
    }
    match subcommand.as_str() {
        "validate" => {
            if rest.iter().any(|arg| arg == "--help" || arg == "-h") {
                help::print_config_help();
                return Ok(());
            }
            let (mut root, root_explicit) = parse_validate_root(rest)?;
            // #20508: without a typed `--root`, validate the file `ripr
            // check` and `config show` load, not a closer one they skip.
            let _ = super::check::resolve_implicit_command_root(&mut root, root_explicit)?;
            println!("{}", validate_config(&root)?);
            Ok(())
        }
        "show" => {
            if rest.iter().any(|arg| arg == "--help" || arg == "-h") {
                help::print_config_show_help();
                return Ok(());
            }
            let options = parse_show_options(rest)?;
            println!("{}", show_config(&options)?);
            Ok(())
        }
        other => Err(unknown_value(
            "config subcommand",
            other,
            &["show", "validate"],
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigShowOptions {
    root: PathBuf,
    root_explicit: bool,
    json: bool,
}

fn parse_show_options(args: &[String]) -> Result<ConfigShowOptions, String> {
    let mut root: Option<PathBuf> = None;
    let mut json = false;
    let mut rest = args;
    while let Some((flag, tail)) = rest.split_first() {
        match flag.as_str() {
            "--json" => {
                json = true;
                rest = tail;
            }
            "--root" => {
                let Some((value, after_value)) = tail.split_first() else {
                    return Err("missing value for --root; pass a value right after it".to_string());
                };
                if value == "--root" || value == "--json" {
                    return Err("missing value for --root; pass a value right after it".to_string());
                }
                let reconciled = reconcile_root(
                    root.as_deref().unwrap_or(Path::new(".")),
                    root.is_some(),
                    value,
                    "config show",
                )?;
                root = Some(reconciled);
                rest = after_value;
            }
            other => return Err(unknown_argument("config show", other)),
        }
    }
    let root_explicit = root.is_some();
    Ok(ConfigShowOptions {
        root: root.unwrap_or_else(|| PathBuf::from(".")),
        root_explicit,
        json,
    })
}

fn show_config(options: &ConfigShowOptions) -> Result<String, String> {
    show_config_with_budget(options, DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES)
}

fn show_config_with_budget(
    options: &ConfigShowOptions,
    max_detection_entries: usize,
) -> Result<String, String> {
    let mut root = options.root.clone();
    let _ = super::check::resolve_implicit_command_root(&mut root, options.root_explicit)?;
    if !root.is_dir() {
        return Err(format!(
            "config show root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            root.display()
        ));
    }
    let mut config = load_for_root(&root)?;
    let detection = detect_languages_with_budget(&root, max_detection_entries);
    // A partial walk cannot prove a language absent (#16387), so the
    // detected list is never shown without saying the scan stopped early.
    config
        .load_warnings
        .extend(language_detection_partial_advisory(&detection));
    let detected: Vec<&'static str> = detection
        .languages
        .into_iter()
        .map(|lang| lang.as_str())
        .collect();
    if options.json {
        render_config_show_json(&root, &config, &detected)
    } else {
        Ok(render_config_show_human(&root, &config, &detected))
    }
}

/// The value a `ripr check` in this root uses: the key when set, otherwise
/// the check input's own default.
fn effective_include_unchanged_tests(config: &RiprConfig) -> bool {
    config
        .analysis()
        .include_unchanged_tests()
        .unwrap_or(crate::app::CheckInput::default().include_unchanged_tests)
}

fn languages_provenance(config: &RiprConfig) -> &'static str {
    if languages_enabled_is_explicit(config) {
        "explicit"
    } else {
        "auto-detected"
    }
}

fn render_config_show_human(root: &Path, config: &RiprConfig, detected: &[&'static str]) -> String {
    let source = match &config.source_path {
        Some(path) => human_path(path),
        None => "built-in defaults (no ripr.toml found)".to_string(),
    };
    let enabled: Vec<&'static str> = config
        .languages()
        .enabled()
        .iter()
        .map(|lang| lang.as_str())
        .collect();
    let provenance = languages_provenance(config);
    let enabled_display = if enabled.is_empty() {
        "none".to_string()
    } else {
        enabled.join(", ")
    };
    let mode_line = match config.analysis().mode() {
        Some(mode) => mode.as_str().to_string(),
        None => format!("{} (default)", Mode::Draft.as_str()),
    };
    let oracles = config.oracles();
    let findings = &config.severity().findings;
    let seams = &config.severity().seams;
    let seam_diagnostics = config.lsp().seam_diagnostics().unwrap_or(true);
    let diagnostic_profile = config
        .lsp()
        .diagnostic_profile()
        .unwrap_or(LspDiagnosticProfile::Actionable)
        .as_str();
    let suppressions_path = config.suppressions().display_path();
    let suppressions_suffix = if config.suppressions().is_default() {
        " (default)"
    } else {
        ""
    };

    let mut lines = vec![
        format!("Root: {}", human_path(root)),
        format!("Config: {source}"),
        format!("Languages: {enabled_display} ({provenance})"),
    ];
    if !detected.is_empty() {
        lines.push(format!("Detected languages: {}", detected.join(", ")));
    }
    lines.push("Analysis:".to_string());
    lines.push(format!("  mode: {mode_line}"));
    // A check run without the key includes unchanged tests (`CheckInput`'s
    // default), so print that effective value rather than omitting the row.
    let include_unchanged_line = match config.analysis().include_unchanged_tests() {
        Some(include) => include.to_string(),
        None => format!("{} (default)", effective_include_unchanged_tests(config)),
    };
    lines.push(format!(
        "  include_unchanged_tests: {include_unchanged_line}"
    ));
    lines.extend(show_sections::human_analysis_rows(config));
    lines.push("Oracles:".to_string());
    lines.push(format!(
        "  snapshot_strength: {}",
        oracles.snapshot_strength.as_str()
    ));
    lines.push(format!(
        "  mock_expectation_strength: {}",
        oracles.mock_expectation_strength.as_str()
    ));
    lines.push(format!(
        "  broad_error_strength: {}",
        oracles.broad_error_strength.as_str()
    ));
    lines.push("Severity:".to_string());
    lines.push(format!(
        "  findings: exposed={}, weakly_exposed={}, reachable_unrevealed={}, no_static_path={}, infection_unknown={}, propagation_unknown={}, static_unknown={}",
        findings.exposed.as_str(),
        findings.weakly_exposed.as_str(),
        findings.reachable_unrevealed.as_str(),
        findings.no_static_path.as_str(),
        findings.infection_unknown.as_str(),
        findings.propagation_unknown.as_str(),
        findings.static_unknown.as_str(),
    ));
    lines.push(format!(
        "  seams: strongly_gripped={}, weakly_gripped={}, ungripped={}, reachable_unrevealed={}, activation_unknown={}, propagation_unknown={}, observation_unknown={}, discrimination_unknown={}, opaque={}, intentional={}, suppressed={}",
        seams.strongly_gripped.as_str(),
        seams.weakly_gripped.as_str(),
        seams.ungripped.as_str(),
        seams.reachable_unrevealed.as_str(),
        seams.activation_unknown.as_str(),
        seams.propagation_unknown.as_str(),
        seams.observation_unknown.as_str(),
        seams.discrimination_unknown.as_str(),
        seams.opaque.as_str(),
        seams.intentional.as_str(),
        seams.suppressed.as_str(),
    ));
    lines.push("LSP:".to_string());
    lines.push(format!("  seam_diagnostics: {seam_diagnostics}"));
    lines.push(format!("  diagnostic_profile: {diagnostic_profile}"));
    lines.push("Reports:".to_string());
    lines.push(format!(
        "  max_related_tests: {}",
        config.reports().max_related_tests()
    ));
    lines.push("Suppressions:".to_string());
    lines.push(format!("  path: {suppressions_path}{suppressions_suffix}"));
    lines.extend(show_sections::human_optional_sections(config));
    for warning in &config.load_warnings {
        lines.push(format!("Warning: {warning}"));
    }
    crate::terminal_text::terminal_safe(lines.join("\n"))
}

fn render_config_show_json(
    root: &Path,
    config: &RiprConfig,
    detected: &[&'static str],
) -> Result<String, String> {
    let enabled: Vec<&'static str> = config
        .languages()
        .enabled()
        .iter()
        .map(|lang| lang.as_str())
        .collect();
    let (source_kind, source_path) = match &config.source_path {
        Some(path) => ("file", Some(human_path(path))),
        None => ("built_in_defaults", None),
    };
    let effective_mode = config
        .analysis()
        .mode()
        .map_or(Mode::Draft.as_str(), Mode::as_str);
    let oracles = config.oracles();
    let findings = &config.severity().findings;
    let seams = &config.severity().seams;
    let seam_diagnostics = config.lsp().seam_diagnostics().unwrap_or(true);
    let diagnostic_profile = config
        .lsp()
        .diagnostic_profile()
        .unwrap_or(LspDiagnosticProfile::Actionable)
        .as_str();

    let extra = show_sections::json_sections(config);
    let document = serde_json::json!({
        "schema_version": "0.1",
        "kind": "config_show",
        "root": human_path(root),
        "source": {
            "kind": source_kind,
            "path": source_path,
        },
        "languages": {
            "enabled": enabled,
            "provenance": languages_provenance(config),
            "detected": detected,
            "settings": extra.language_settings,
        },
        "analysis": {
            "mode": effective_mode,
            "mode_explicit": config.analysis().mode().is_some(),
            "include_unchanged_tests": effective_include_unchanged_tests(config),
            "include_unchanged_tests_explicit": config.analysis().include_unchanged_tests().is_some(),
            "base_ref": extra.base_ref,
            "production_like_targets": extra.production_like_targets,
            "test_harnesses": extra.test_harnesses,
        },
        "oracles": {
            "snapshot_strength": oracles.snapshot_strength.as_str(),
            "mock_expectation_strength": oracles.mock_expectation_strength.as_str(),
            "broad_error_strength": oracles.broad_error_strength.as_str(),
        },
        "severity": {
            "findings": {
                "exposed": findings.exposed.as_str(),
                "weakly_exposed": findings.weakly_exposed.as_str(),
                "reachable_unrevealed": findings.reachable_unrevealed.as_str(),
                "no_static_path": findings.no_static_path.as_str(),
                "infection_unknown": findings.infection_unknown.as_str(),
                "propagation_unknown": findings.propagation_unknown.as_str(),
                "static_unknown": findings.static_unknown.as_str(),
            },
            "seams": {
                "strongly_gripped": seams.strongly_gripped.as_str(),
                "weakly_gripped": seams.weakly_gripped.as_str(),
                "ungripped": seams.ungripped.as_str(),
                "reachable_unrevealed": seams.reachable_unrevealed.as_str(),
                "activation_unknown": seams.activation_unknown.as_str(),
                "propagation_unknown": seams.propagation_unknown.as_str(),
                "observation_unknown": seams.observation_unknown.as_str(),
                "discrimination_unknown": seams.discrimination_unknown.as_str(),
                "opaque": seams.opaque.as_str(),
                "intentional": seams.intentional.as_str(),
                "suppressed": seams.suppressed.as_str(),
            },
        },
        "lsp": {
            "seam_diagnostics": seam_diagnostics,
            "diagnostic_profile": diagnostic_profile,
        },
        "reports": {
            "max_related_tests": config.reports().max_related_tests(),
        },
        "suppressions": {
            "path": config.suppressions().display_path(),
            "is_default": config.suppressions().is_default(),
        },
        "typescript": extra.typescript,
        "perl": extra.perl,
        "profiles": extra.profiles,
        "overrides": extra.overrides,
        "warnings": &config.load_warnings,
    });
    serde_json::to_string_pretty(&document)
        .map(crate::terminal_text::json_terminal_safe)
        .map_err(|err| {
            format!(
                "failed to render config show JSON: {err}. Run `ripr config show` without `--json` to read the same settings."
            )
        })
}

fn parse_validate_root(args: &[String]) -> Result<(PathBuf, bool), String> {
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
    let root_explicit = root.is_some();
    Ok((root.unwrap_or_else(|| PathBuf::from(".")), root_explicit))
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
            let empty_languages = empty_enabled_languages_advisory(&config, root);
            for warning in config.load_warnings.iter().chain(&empty_languages) {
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
    let (present, absent): (Vec<_>, Vec<_>) = declared.into_iter().partition(|(_, path)| {
        crate::analysis::is_regular_source_below_root(root, Path::new(path))
    });
    // #16396: a case-insensitive filesystem resolves a wrong-case spelling,
    // but analysis matches configured paths case-sensitively.
    let respelled: Vec<String> = present
        .iter()
        .filter_map(|(key, path)| {
            spelling::disk_spelling(root, path)
                .map(|real| format!("- {key}: `{path}` is spelled `{real}` on disk"))
        })
        .collect();
    let missing: Vec<String> = absent
        .into_iter()
        .map(|(key, path)| match spelling::disk_spelling(root, &path) {
            // Offer the real spelling only when it would itself pass the
            // regular-file check; a directory or link would be refused too.
            Some(real)
                if crate::analysis::is_regular_source_below_root(root, Path::new(&real)) =>
            {
                format!(
                    "- {key}: `{path}` (a differently cased entry exists: `{real}`; copy that spelling)"
                )
            }
            _ => format!("- {key}: `{path}`"),
        })
        .collect();
    let mut sections: Vec<String> = Vec::new();
    if !missing.is_empty() {
        sections.push(format!(
            "ripr.toml names {} path{} that {} not a file under {}:\n{}\nLinks are not followed. Create the file, fix the path, or remove the entry.",
            missing.len(),
            if missing.len() == 1 { "" } else { "s" },
            if missing.len() == 1 { "is" } else { "are" },
            human_path(root),
            missing.join("\n")
        ));
    }
    if !respelled.is_empty() {
        sections.push(format!(
            "ripr.toml names {} path{} whose spelling differs from the directory entries under {} (matching is case-sensitive, so a differently cased entry matches nothing on Linux):\n{}\nCopy the on-disk spelling into ripr.toml.",
            respelled.len(),
            if respelled.len() == 1 { "" } else { "s" },
            human_path(root),
            respelled.join("\n")
        ));
    }
    if sections.is_empty() {
        return Ok(());
    }
    Err(sections.join("\n"))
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
#[path = "config_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "config/suppressions_manifest_tests.rs"]
mod suppressions_manifest_tests;

#[cfg(test)]
#[path = "config/declared_paths_tests.rs"]
mod declared_paths_tests;
