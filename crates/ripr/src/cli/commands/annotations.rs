//! `ripr annotations` argv adapter (#5193): parses flags and help, then calls
//! the application use case in `app::annotations`.

use crate::app::annotations::{ANNOTATIONS_HELP, AnnotationOptions, execute_annotations};
use crate::app::subcommand::{NonEmptyPlaceholder, non_empty_arg};
use crate::cli::suggest::unknown_argument;

pub(crate) fn annotations(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    execute_annotations(parse_options(args)?)
}

pub(crate) fn parse_options(args: &[String]) -> Result<AnnotationOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "annotations",
        &["--comments", "--out"],
        &[],
    )?;
    let mut options = AnnotationOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--comments" => {
                i += 1;
                options.comments = non_empty_arg(
                    "annotations",
                    args,
                    i,
                    "--comments",
                    NonEmptyPlaceholder::Path,
                )?
                .to_string();
                options.comments_explicit = true;
            }
            "--out" => {
                i += 1;
                options.out =
                    non_empty_arg("annotations", args, i, "--out", NonEmptyPlaceholder::Path)?
                        .to_string();
            }
            "--check" => options.check = true,
            other => return Err(unknown_argument("annotations", other)),
        }
        i += 1;
    }
    Ok(options)
}

fn print_help() {
    println!(
        "{}",
        crate::cli::help::render_command_help(ANNOTATIONS_HELP, &[])
    );
}

#[cfg(test)]
#[path = "annotations_tests.rs"]
mod tests;
