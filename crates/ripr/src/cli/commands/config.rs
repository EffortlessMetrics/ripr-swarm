//! Repository configuration commands.

use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::config::{RiprConfig, load_for_root};
use crate::output::path::human_path;
use crate::output::suppressions::load_suppressions_for_root_at;
use std::path::{Path, PathBuf};

#[path = "config/spelling.rs"]
mod spelling;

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
