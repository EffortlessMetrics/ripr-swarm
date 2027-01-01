use crate::cli::commands_context::ensure_command_root_noted;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Options {
    pub(super) root: PathBuf,
    pub(super) result: PathBuf,
}

pub(super) fn parse_options(args: &[String]) -> Result<Options, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "swarm ingest",
        &["--result"],
        &["--root", "--format"],
    )?;
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut result = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--root",
                        "swarm ingest --root requires a non-empty path; pass a value right after --root",
                    ));
                }
                let reconciled = reconcile_root(&root, root_explicit, value, "swarm ingest")?;
                root = reconciled;
                root_explicit = true;
            }
            "--result" => {
                i += 1;
                let value = expect_value(args, i, "--result")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--result",
                        "swarm ingest --result requires a non-empty path; pass a value right after --result",
                    ));
                }
                result = Some(PathBuf::from(value));
            }
            "--format" => {
                i += 1;
                let value = expect_value(args, i, "--format")?;
                if value != "json" {
                    return Err(unknown_value("swarm ingest format", value, &["json"]));
                }
            }
            "--json" => {}
            other => return Err(unknown_argument("swarm ingest", other)),
        }
        i += 1;
    }

    Ok(Options {
        root,
        result: result.ok_or_else(|| {
            crate::cli::usage_refusal::missing_required(
                "--result",
                "swarm ingest requires --result <path>; add `--result <path>` to the command",
            )
        })?,
    })
}

pub(super) fn run(options: Options) -> Result<(), String> {
    ensure_command_root_noted(&options.root, "swarm ingest")?;
    let root = options.root.canonicalize().map_err(|err| {
        format!(
            "canonicalize swarm ingest root {} failed: {err}",
            options.root.display()
        )
    })?;
    let result_path = validate_result_path(&root, &options.result)?;
    let contents =
        crate::bounded_input::read_regular_artifact_text(&result_path).map_err(|err| {
            format!(
                "read swarm ingest --result {} failed: {err}",
                options.result.display()
            )
        })?;
    let rendered = output::swarm_ingest::render_swarm_ingest_json(
        &contents,
        &output::outcome::display_path(&options.result),
        &root,
    )?;
    print!("{rendered}");
    Ok(())
}

/// Say in user words why `--result` could not be resolved and what to pass
/// instead (#14313): the agent result is written by the agent loop, not by
/// this command, so a missing file usually means a wrong path or root.
fn result_path_refusal(root: &Path, path: &Path, err: &std::io::Error) -> String {
    let shown = crate::output::path::human_path(path);
    if err.kind() == std::io::ErrorKind::NotFound {
        format!(
            "swarm ingest --result {shown} was not found (relative paths resolve against --root {}); pass the agent result JSON your agent run wrote, for example `--result target/ripr/workflow/agent-result.json`",
            crate::output::path::human_path(root)
        )
    } else {
        format!(
            "swarm ingest --result {shown} could not be resolved: {err}; check the path names a readable file under --root, then rerun"
        )
    }
}

/// `root` must already be canonicalized: the forbidden-edit path comparison
/// anchors absolute edited-path spellings against it (#5984).
fn validate_result_path(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let candidate = candidate
        .canonicalize()
        .map_err(|err| result_path_refusal(root, path, &err))?;

    if !candidate.starts_with(root) {
        return Err(format!(
            "swarm ingest --result {} must stay under root {}; pass a path inside that root, or change `--root`",
            crate::output::path::human_path(path),
            crate::output::path::human_path(root)
        ));
    }

    Ok(candidate)
}

#[cfg(test)]
mod tests;
