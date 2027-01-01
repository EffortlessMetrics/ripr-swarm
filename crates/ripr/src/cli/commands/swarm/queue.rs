use crate::cli::commands_context::ensure_command_root_noted;
use crate::cli::commands_numeric::parse_positive_usize;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Options {
    pub(super) root: PathBuf,
    pub(super) gap_ledger: PathBuf,
    pub(super) language: String,
    pub(super) top: usize,
}

pub(super) fn parse_options(args: &[String]) -> Result<Options, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "swarm queue",
        &["--gap-ledger", "--language"],
        &["--root", "--top", "--format"],
    )?;
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut gap_ledger = PathBuf::from("target/ripr/reports/gap-decision-ledger.json");
    let mut language = output::agent_seam_packets::QUEUE_ALL_LANGUAGES.to_string();
    let mut top = 10usize;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--root",
                        "swarm queue --root requires a non-empty path; pass a value right after --root",
                    ));
                }
                let reconciled = reconcile_root(&root, root_explicit, value, "swarm queue")?;
                root = reconciled;
                root_explicit = true;
            }
            "--gap-ledger" => {
                i += 1;
                let value = expect_value(args, i, "--gap-ledger")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--gap-ledger",
                        "swarm queue --gap-ledger requires a non-empty path; pass a value right after --gap-ledger",
                    ));
                }
                gap_ledger = PathBuf::from(value);
            }
            "--language" => {
                i += 1;
                let value = expect_value(args, i, "--language")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--language",
                        "swarm queue --language requires a non-empty language; pass a value right after --language",
                    ));
                }
                language = value.to_string();
            }
            "--top" => {
                i += 1;
                top = parse_positive_usize(expect_value(args, i, "--top")?, "swarm queue --top")?;
            }
            "--format" => {
                i += 1;
                let value = expect_value(args, i, "--format")?;
                if value != "json" {
                    return Err(unknown_value("swarm queue format", value, &["json"]));
                }
            }
            "--json" => {}
            other => return Err(unknown_argument("swarm queue", other)),
        }
        i += 1;
    }

    Ok(Options {
        root,
        gap_ledger,
        language,
        top,
    })
}

pub(super) fn run(options: Options) -> Result<(), String> {
    ensure_command_root_noted(&options.root, "swarm queue")?;
    let contents = read_gap_ledger(&options.gap_ledger)?;
    let rendered = render_from_gap_ledger_contents(&options, &contents)?;
    print!("{rendered}");
    Ok(())
}

/// Read the user-named `--gap-ledger` input with the shared missing-input
/// diagnostic (#9851): plain `not found` — never a raw OS errno — plus the
/// producer command, in the sibling `reports gap-ledger` vocabulary.
fn read_gap_ledger(path: &Path) -> Result<String, String> {
    crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        let mut message = format!(
            "swarm queue --gap-ledger {} is invalid: {}",
            output::outcome::display_path(path),
            crate::bounded_input::read_failure_detail(&err)
        );
        if err.kind() == std::io::ErrorKind::NotFound {
            message.push_str(
                ". Generate it first (for example `ripr reports gap-ledger --root . \
                 --repo-exposure target/ripr/reports/repo-exposure.json --out gap-ledger.json`), \
                 or pass the correct path",
            );
        }
        message
    })
}

fn render_from_gap_ledger_contents(options: &Options, contents: &str) -> Result<String, String> {
    let source =
        output::gap_decision_ledger::parse_gap_record_source_json(contents).map_err(|err| {
            format!(
                "swarm queue --gap-ledger {} is invalid: {err}; regenerate it with `ripr reports gap-ledger` or pass the ledger that command wrote",
                options.gap_ledger.display()
            )
        })?;
    let root_display = output::outcome::display_path(&options.root);
    let gap_ledger_display = output::outcome::display_path(&options.gap_ledger);
    let rendered = match gap_ledger_root_status(&options.root, source.root.as_deref()) {
        GapLedgerRootStatus::Missing => {
            output::agent_seam_packets::render_agent_gap_record_queue_missing_root_json(
                &root_display,
                &gap_ledger_display,
                source.generated_at.as_deref(),
                &source.records,
                &options.language,
                options.top,
            )?
        }
        GapLedgerRootStatus::Mismatch { ledger_root, .. } => {
            output::agent_seam_packets::render_agent_gap_record_queue_wrong_root_json(
                &root_display,
                &gap_ledger_display,
                &ledger_root,
                source.generated_at.as_deref(),
                &source.records,
                &options.language,
                options.top,
            )?
        }
        GapLedgerRootStatus::Match => {
            output::agent_seam_packets::render_agent_gap_record_queue_json(
                &root_display,
                &gap_ledger_display,
                &source.records,
                &options.language,
                options.top,
            )?
        }
    };
    Ok(rendered)
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum GapLedgerRootStatus {
    Match,
    Missing,
    Mismatch { ledger_root: String, reason: String },
}

fn gap_ledger_root_status(requested_root: &Path, ledger_root: Option<&str>) -> GapLedgerRootStatus {
    let Some(raw_ledger_root) = ledger_root.map(str::trim).filter(|root| !root.is_empty()) else {
        return GapLedgerRootStatus::Missing;
    };
    let requested_root_display = output::outcome::display_path(requested_root);
    let ledger_root_display = output::path::display_path_text(raw_ledger_root);
    if requested_root_display == ledger_root_display {
        return GapLedgerRootStatus::Match;
    }

    let requested_canonical = requested_root.canonicalize().ok();
    let ledger_root_path = Path::new(raw_ledger_root);
    let ledger_canonical = ledger_root_path.canonicalize().ok();
    if requested_canonical.is_some()
        && ledger_canonical.is_some()
        && requested_canonical == ledger_canonical
    {
        return GapLedgerRootStatus::Match;
    }

    GapLedgerRootStatus::Mismatch {
        ledger_root: ledger_root_display.clone(),
        reason: format!(
            "gap ledger root {ledger_root_display} does not match requested --root {requested_root_display}; regenerate the gap decision ledger for the selected root before assigning swarm work"
        ),
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
