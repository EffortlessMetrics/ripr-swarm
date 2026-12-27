//! Dispatch for `ripr capabilities`.
//!
//! CLI adapter only: the table lives in `crate::domain::language_capability`
//! and the rendering in `crate::output::language_capabilities`.

use crate::cli::help;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::domain::LanguageId;
use crate::output;
use ripr_contract::domain::language_capability::{
    LANGUAGE_CAPABILITIES_SCHEMA_VERSION, in_published_registry,
};

pub(in crate::cli) fn capabilities(args: &[String]) -> Result<(), String> {
    let mut json_output = false;
    let mut markdown_output = false;
    let mut language: Option<LanguageId> = None;
    let mut arguments = args.iter();
    while let Some(arg) = arguments.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                help::print_capabilities_help();
                return Ok(());
            }
            "--json" => json_output = true,
            "--markdown" => markdown_output = true,
            "--language" => {
                let value = match arguments.next().map(String::as_str) {
                    Some("--help" | "-h" | "--json" | "--language") | None => {
                        return Err(crate::cli::parse::missing_value("--language"));
                    }
                    Some(value) => value,
                };
                if language.is_some() {
                    return Err(
                        "capabilities accepts at most one --language. Run `ripr capabilities --help`."
                            .to_string(),
                    );
                }
                let parsed = LanguageId::from_wire(value).ok_or_else(|| {
                    let accepted: Vec<&str> = LanguageId::ALL
                        .iter()
                        .filter(|language| in_published_registry(**language))
                        .map(LanguageId::as_str)
                        .collect();
                    unknown_value("language", value, &accepted)
                })?;
                if !in_published_registry(parsed) {
                    return Err(format!(
                        "capabilities does not list {name}: the capability registry {version} covers only the languages it was published with, and a later registry version will add {name}. {name} support in ripr is an opt-in preview: it analyzes diffs only, needs a build with Cargo feature `{feature}`, and needs `{wire}` in ripr.toml [languages] enabled. This says nothing about how complete that preview is.",
                        name = parsed.display_name(),
                        version = LANGUAGE_CAPABILITIES_SCHEMA_VERSION,
                        feature = parsed.required_feature(),
                        wire = parsed.as_str(),
                    ));
                }
                language = Some(parsed);
            }
            other if other.starts_with('-') => return Err(unknown_argument("capabilities", other)),
            other => {
                return Err(format!(
                    "capabilities does not accept positional arguments; got {other:?}. Run `ripr capabilities --help`."
                ));
            }
        }
    }
    if markdown_output {
        if json_output || language.is_some() {
            return Err(crate::cli::usage_refusal::conflicting_flags(
                "--markdown",
                "capabilities --markdown prints the whole-table docs block; it cannot be combined with --json or --language. Run `ripr capabilities --help`.",
            ));
        }
        print!("{}", output::language_capabilities::render_markdown());
    } else if json_output {
        print!("{}", output::language_capabilities::render_json(language));
    } else {
        print!("{}", output::language_capabilities::render_human(language));
    }
    Ok(())
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
