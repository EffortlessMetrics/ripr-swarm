//! `ripr plus` argv adapter (#5193): parses flags and help, then calls the
//! application use case in `app::ripr_plus`.

use std::path::{Path, PathBuf};

use crate::app::ripr_plus::{PLUS_HELP, RiprPlusOptions, execute_ripr_plus};
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::unknown_argument;

pub(crate) fn ripr_plus(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    let mut options = parse_options(args)?;
    // #18180: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept) and write the receipt under it. The artifact paths are
    // read as typed from the current directory.
    let explicit = options.root.is_some();
    let mut root = options.root.take().unwrap_or_else(|| PathBuf::from("."));
    super::check::resolve_implicit_command_root(&mut root, explicit)?;
    crate::cli::commands_context::ensure_command_root(&root, "plus")?;
    crate::cli::commands_context::note_inputs_found_only_under_root(
        &root,
        &[
            ("--gap-ledger", options.gap_ledger.as_deref()),
            (
                "--repo-exposure-summary",
                options.repo_exposure_summary.as_deref(),
            ),
        ],
    );
    options.root = Some(root);
    execute_ripr_plus(options)
}

pub(crate) fn parse_options(args: &[String]) -> Result<RiprPlusOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "plus",
        &["--gap-ledger", "--repo-exposure-summary"],
        &["--root"],
    )?;
    let mut options = RiprPlusOptions::default();
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--check" => options.check = true,
            "--root" => {
                index += 1;
                options.root = Some(reconcile_root(
                    options.root.as_deref().unwrap_or(Path::new(".")),
                    options.root.is_some(),
                    non_empty_arg(args, index, "--root")?,
                    "plus",
                )?);
            }
            "--gap-ledger" => {
                index += 1;
                options.gap_ledger =
                    Some(PathBuf::from(non_empty_arg(args, index, "--gap-ledger")?));
            }
            "--repo-exposure-summary" => {
                index += 1;
                options.repo_exposure_summary = Some(PathBuf::from(non_empty_arg(
                    args,
                    index,
                    "--repo-exposure-summary",
                )?));
            }
            other => return Err(unknown_argument("plus", other)),
        }
        index += 1;
    }
    if options.gap_ledger.is_some() && options.repo_exposure_summary.is_some() {
        return Err(
            "plus accepts either --gap-ledger or --repo-exposure-summary, not both".to_string(),
        );
    }
    if options.gap_ledger.is_none() && options.repo_exposure_summary.is_none() {
        return Err(
            "plus requires either --repo-exposure-summary <path> or --gap-ledger <path>; \
             the binary-first `ripr plus` composes a receipt from a pre-computed artifact and \
             does not run an in-process full-repo scan. \
             Run `ripr check --root . --format repo-exposure-summary-json > summary.json` first, \
             then `ripr plus --repo-exposure-summary summary.json`."
                .to_string(),
        );
    }
    Ok(options)
}

fn non_empty_arg<'a>(args: &'a [String], index: usize, flag: &str) -> Result<&'a str, String> {
    let Some(value) = args.get(index) else {
        return Err(format!("plus {flag} requires a path; pass `{flag} <path>`"));
    };
    if value.trim().is_empty() {
        return Err(format!(
            "plus {flag} requires a non-empty path; pass `{flag} <path>`"
        ));
    }
    Ok(value)
}

fn print_help() {
    println!("{}", crate::cli::help::render_command_help(PLUS_HELP, &[]));
}
