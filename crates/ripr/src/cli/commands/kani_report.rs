//! CLI projection of an explicitly supplied Kani result and its source binding.
//! Import and native-result decisions belong to the app/domain owners; this command only reads bounded artifacts, writes reports, and never runs Kani.

use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::unknown_argument;
use crate::output;
use std::path::{Path, PathBuf};

const DEFAULT_JSON: &str = "target/ripr/reports/kani-import.json";
const DEFAULT_MARKDOWN: &str = "target/ripr/reports/kani-import.md";

/// Help route these argument errors point at. The kani options are documented
/// only behind the command's own `--help` (#13237); the top-level `ripr help`
/// overview names the command but none of its flags.
fn help_pointer() -> String {
    crate::cli::suggest::help_pointer("reports kani")
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    root: PathBuf,
    input: PathBuf,
    binding: PathBuf,
    out: PathBuf,
    out_md: PathBuf,
    uses_default_output: bool,
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let options = parse_options(args)?;
    let native_json = read_input(
        &options.input,
        "--input",
        crate::app::kani_import::MAX_NATIVE_BYTES as u64,
    )?;
    let binding_json = read_input(
        &options.binding,
        "--binding",
        crate::app::kani_import::MAX_BINDING_BYTES as u64,
    )?;
    let report =
        crate::app::kani_import::import_kani_report(&options.root, &native_json, &binding_json)
            .map_err(|err| {
                let suffix = format!("; see `{}`", help_pointer());
                if err.ends_with(&suffix) {
                    err
                } else {
                    err + &suffix
                }
            })?;
    let rendered_json = output::kani_report::render_json(&report)?;
    let rendered_markdown = output::kani_report::render_markdown(&report)?;

    // Resolve aliases before either report is written: replacing an input
    // artifact or checked source would destroy the evidence described here.
    validate_output_paths(&options, &report.checked_source_paths)?;
    if options.uses_default_output {
        crate::atomic_file::ensure_report_output_contained(&options.root)?;
    }
    for path in [&options.out, &options.out_md] {
        crate::atomic_file::ensure_relative_output_contained(path)?;
        output::file_write::validate_destination(path).map_err(|error| {
            format!(
                "reports kani output {} is unavailable: {error}; choose a writable --out or --out-md path; see `{}`",
                output::outcome::display_path(path),
                help_pointer()
            )
        })?;
    }
    super::write_text_file(&options.out, &rendered_json)?;
    // A previously absent leaf can become an alias on this filesystem.
    validate_output_paths(&options, &report.checked_source_paths)
        .map_err(|error| format!("{error}; the JSON report may already exist"))?;
    super::write_text_file(&options.out_md, &rendered_markdown)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    // Native failure is retained in the report, not converted into an import
    // failure. Returning Ok means parsing/binding/rendering completed only.
    Ok(())
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let pointer = help_pointer();
    let mut root = None;
    let mut input = None;
    let mut binding = None;
    let mut out = None;
    let mut out_md = None;
    let mut index = 0usize;
    while index < args.len() {
        let flag = args[index].as_str();
        if flag == "--root" {
            // #9008/#10542: `--root` reconciles duplicates instead of the
            // generic slot refusal — a conflicting repeat is a usage error
            // naming both values, an identical repeat is absorbed for
            // scripted double-root invocations.
            index += 1;
            let value = expect_value(args, index, flag)?;
            if value.trim().is_empty() {
                return Err(format!(
                    "reports kani {flag} requires a non-empty path; see `{pointer}`"
                ));
            }
            let reconciled = reconcile_root(
                root.as_deref().unwrap_or(Path::new(".")),
                root.is_some(),
                value,
                "reports kani",
            )?;
            root = Some(reconciled);
            index += 1;
            continue;
        }
        let slot = match flag {
            "--input" => &mut input,
            "--binding" => &mut binding,
            "--out" => &mut out,
            "--out-md" => &mut out_md,
            other => return Err(unknown_argument("reports kani", other)),
        };
        if slot.is_some() {
            return Err(format!(
                "reports kani does not accept duplicate {flag}; see `{pointer}`"
            ));
        }
        index += 1;
        let value = expect_value(args, index, flag)?;
        if value.trim().is_empty() {
            return Err(format!(
                "reports kani {flag} requires a non-empty path; see `{pointer}`"
            ));
        }
        *slot = Some(PathBuf::from(value));
        index += 1;
    }

    let input = input.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--input",
            &format!("reports kani requires --input PATH; see `{pointer}`"),
        )
    })?;
    let binding = binding.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required(
            "--binding",
            &format!("reports kani requires --binding PATH; see `{pointer}`"),
        )
    })?;
    let root = root.unwrap_or_else(|| PathBuf::from("."));
    let uses_default_output = out.is_none() || out_md.is_none();
    let out = out.unwrap_or_else(|| root.join(DEFAULT_JSON));
    let out_md = out_md.unwrap_or_else(|| root.join(DEFAULT_MARKDOWN));
    Ok(Options {
        root,
        input,
        binding,
        out,
        out_md,
        uses_default_output,
    })
}

fn read_input(path: &Path, flag: &str, limit: u64) -> Result<String, String> {
    crate::bounded_input::refuse_non_regular_input(path)
        .and_then(|()| crate::bounded_input::read_to_string_with_limit(path, limit))
        .map_err(|error| {
            let detail = crate::bounded_input::read_failure_detail(&error);
            let mut message = format!(
                "reports kani read {flag} {} failed: {detail}",
                output::outcome::display_path(path)
            );
            // A directory or an oversized file already names its own next step in
            // the detail; do not stack a second one on it.
            if !detail.contains("; ") {
                message.push_str(&format!("; pass an existing, readable {flag} file"));
            }
            message
        })
}

fn validate_output_paths(options: &Options, checked_sources: &[PathBuf]) -> Result<(), String> {
    let pointer = help_pointer();
    let out = output_identity(&options.out)?;
    let out_md = output_identity(&options.out_md)?;
    if paths_alias(&out, &out_md) {
        return Err(format!(
            "reports kani requires distinct --out and --out-md paths; see `{pointer}`"
        ));
    }
    for (flag, input) in [("--input", &options.input), ("--binding", &options.binding)] {
        let identity = std::fs::canonicalize(input).map_err(|error| {
            format!(
                "reports kani resolve {flag} {} failed: {error}; pass an existing, readable {flag} file",
                output::outcome::display_path(input)
            )
        })?;
        if paths_alias(&identity, &out) || paths_alias(&identity, &out_md) {
            return Err(format!(
                "reports kani output must not replace the {flag} artifact; see `{pointer}`"
            ));
        }
    }
    if checked_sources
        .iter()
        .any(|source| paths_alias(source, &out) || paths_alias(source, &out_md))
    {
        return Err(format!(
            "reports kani output must not replace a checked source file; see `{pointer}`"
        ));
    }
    Ok(())
}

fn paths_alias(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        left == right
            || matches!(
                (left.metadata(), right.metadata()),
                (Ok(left), Ok(right))
                    if left.dev() == right.dev() && left.ino() == right.ino()
            )
    }
    #[cfg(not(unix))]
    {
        left == right
    }
}

/// Resolve existing aliases while allowing report directories not yet created.
/// The ordinary atomic output writer still owns destination acquisition.
fn output_identity(path: &Path) -> Result<PathBuf, String> {
    let pointer = help_pointer();
    let absolute = std::path::absolute(path).map_err(|error| {
        format!(
            "reports kani resolve output {} failed: {error}; see `{pointer}`",
            path.display()
        )
    })?;
    let mut cursor = absolute.as_path();
    let mut suffix = Vec::<std::ffi::OsString>::new();
    loop {
        match std::fs::canonicalize(cursor) {
            Ok(mut identity) => {
                for component in suffix.iter().rev() {
                    identity.push(component);
                }
                return Ok(identity);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "reports kani resolve output {} failed: {error}; see `{pointer}`",
                    path.display()
                ));
            }
        }
        let name = cursor.file_name().ok_or_else(|| {
            format!(
                "reports kani cannot resolve output {}; use an existing parent without unresolved '..' components",
                path.display()
            )
        })?;
        suffix.push(name.to_os_string());
        cursor = cursor.parent().ok_or_else(|| {
            format!(
                "reports kani output {} has no existing parent; use an existing parent without unresolved '..' components",
                path.display()
            )
        })?;
    }
}

#[cfg(test)]
#[path = "kani_report_tests.rs"]
mod tests;
