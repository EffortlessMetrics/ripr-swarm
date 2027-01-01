use crate::app::CheckInput;
use crate::config::{CheckInputExplicit, RiprConfig, apply_to_check_input, load_for_root};
use std::path::Path;

/// A named refusal has already reached its decision. Reporting its JSON
/// document must not replace that decision with an I/O panic. Preserve the
/// renderers' newline conventions and JSON escaping. A typed `--json` refusal
/// document is the machine answer, so it goes to stdout (the convention of
/// `check`, `diff`, `agent packet`, `agent verify-execute`) while the human
/// prose reaches stderr through the returned error. A stdout write or flush
/// failure is returned (prefixed like the other stdout writers so a closed
/// pipe stays silent): no JSON was delivered, so the caller must report an
/// operational failure (exit 2) instead of the decision exit 3.
///
/// One owner for card, stub, and packet JSON refusals (#9127): terminal-safe
/// JSON, a trailing newline, then the chunked stdout writer.
pub(in crate::cli) fn write_stdout_refusal_json(document: String) -> Result<(), String> {
    write_stdout_chunked(&prepared_stdout_refusal_json(document))
}

/// Terminal-safe JSON plus a trailing newline. Card/stub and `agent packet`
/// refusals share this document so a control or bidi character in the envelope
/// cannot reach the terminal raw (#9127).
fn prepared_stdout_refusal_json(document: String) -> String {
    let document = crate::terminal_text::json_terminal_safe(document);
    if document.ends_with('\n') {
        document
    } else {
        format!("{document}\n")
    }
}

/// Map a producer outcome after its original report has reached stdout.
/// Only the typed unsupported-input result fails; usable partial evidence
/// stays advisory. The caller must not append a refusal to the report.
pub(super) fn analysis_outcome_exit_result(
    command_name: &str,
    outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
) -> Result<(), String> {
    if outcome.is_some_and(|outcome| {
        outcome.kind == crate::analysis_outcome::AnalysisOutcomeKind::UnsupportedInput
    }) {
        return Err(format!(
            "{command_name}: analysis could not complete (unsupported_input); see the emitted report's limitations and recovery routes"
        ));
    }
    Ok(())
}

fn root_metadata_refusal(root: &Path, command_name: &str, error: &std::io::Error) -> String {
    // NotFound and NotADirectory (ENOTDIR: a file-typed parent such as
    // `file.txt/sub`) both prove the root is not an existing directory, so
    // they keep the plain wording; any other kind names the io error.
    if matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    ) {
        return format!(
            "{command_name} root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            root.display()
        );
    }
    format!(
        "{command_name} root {} could not be inspected ({:?}: {error}), so it is not confirmed to be a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
        root.display(),
        error.kind()
    )
}

/// The shared root gate for a command that writes under `target/ripr`: the
/// directory check of [`ensure_command_root_dir`] plus the output-containment
/// check, so a checked-in `target` link cannot redirect its output (#7781).
pub(super) fn ensure_command_root(root: &Path, command_name: &str) -> Result<(), String> {
    ensure_command_root_dir(root, command_name)?;
    // #7781: every command that writes under `target/ripr` shares this
    // gate, so a checked-in `target` link cannot redirect its output.
    crate::atomic_file::ensure_default_output_contained(root)
        .map_err(|error| format!("{command_name}: {error}"))
}

/// [`ensure_command_root`] for a command with no report envelope of its own:
/// under `--json` the refusal is also the shared `cli_refusal` document
/// (`input_unusable`, the root as typed), so an agent reading stdout is not
/// left with nothing (#15260 did this for `cache status`). Commands that
/// write their own refusal envelope for a bad root (`check`, `diff`,
/// `context`, `rerun`, `agent brief`, `agent packet`) keep the plain gate, or
/// stdout would carry two documents.
pub(super) fn ensure_command_root_noted(root: &Path, command_name: &str) -> Result<(), String> {
    ensure_command_root(root, command_name).map_err(|message| note_root_unusable(root, &message))
}

/// The directory-only form of [`ensure_command_root_noted`].
pub(super) fn ensure_command_root_dir_noted(root: &Path, command_name: &str) -> Result<(), String> {
    ensure_command_root_dir(root, command_name)
        .map_err(|message| note_root_unusable(root, &message))
}

fn note_root_unusable(root: &Path, message: &str) -> String {
    crate::cli::usage_refusal::input_unusable(Some(&root.to_string_lossy()), message)
}

/// The directory-only part of [`ensure_command_root`] (#15249): refuse a
/// missing or non-directory `--root` with the shared wording naming the command
/// actually run. A read-only command uses this form so a hostile `target` link
/// it never writes through does not refuse it.
pub(super) fn ensure_command_root_dir(root: &Path, command_name: &str) -> Result<(), String> {
    // Detected once: every branch below keys on the same typed components.
    let stripped = windows_stripped_components(root);
    match std::fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => {
            // #4951/#4958: Windows strips trailing dots and spaces from every
            // path component, so a typed `x.` — final or interior — can pass
            // this check while addressing an existing sibling the user never
            // typed. Say the rebind instead of running silently against
            // another path.
            if let Some(note) = windows_root_rebind_note(root, command_name) {
                eprintln!("{note}");
            }
            Ok(())
        }
        // Metadata resolved, so the typed name addresses an existing entry.
        // On Windows a stripped component resolves the path to a DIFFERENT
        // existing entry here — that is not the same condition as a
        // genuinely missing path, and the generic refusal conflated them
        // (#4951). Name the resolution instead.
        Ok(_) if !stripped.is_empty() => {
            let resolved = resolved_display(root);
            Err(format!(
                "{command_name} root {} resolves to {resolved}, which is not a directory on this platform \
                 (Windows strips trailing dots and spaces); pass a path without them",
                root.display()
            ))
        }
        // Nothing exists under the normalized name. A stripped component can
        // never exist as typed on Windows (#4951); say which name the platform
        // actually looks for. #4958: an interior stripped component rebinds
        // before the final component is even considered, so when interior
        // components are stripped the refusal names every stripped component;
        // the landed final-component wording stays exact when only the final
        // component is.
        // NotFound only: any other metadata failure (a file-typed parent,
        // permissions) says nothing about the normalized name, so it keeps
        // the generic refusal instead of claiming absence.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !stripped.is_empty() => {
            let final_only = root.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                stripped.len() == 1 && stripped[0] == name
            });
            if final_only {
                let normalized = stripped[0].trim_end_matches(['.', ' ']);
                Err(format!(
                    "{command_name} root {} cannot be addressed as typed on this platform \
                     (Windows strips trailing dots and spaces, so the name normalizes to \
                     {normalized:?}, which does not exist here); pass a path without them",
                    root.display()
                ))
            } else {
                let rebinds = stripped
                    .iter()
                    .map(|name| {
                        format!(
                            "{name:?} normalizes to {:?}",
                            name.trim_end_matches(['.', ' '])
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" and ");
                Err(format!(
                    "{command_name} root {} cannot be addressed as typed on this platform \
                     (Windows strips trailing dots and spaces, so {rebinds}, and the \
                     normalized path does not exist here); pass a path without them",
                    root.display()
                ))
            }
        }
        // The path exists but is not a directory.
        Ok(_) => Err(format!(
            "{command_name} root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            root.display()
        )),
        // Metadata failed. NotFound and NotADirectory prove the root is not a
        // directory, so the existing wording stands; any other kind
        // (permissions, a transient sharing violation) does not prove the path is a
        // non-directory, so the refusal names the actual io error.
        Err(error) => Err(root_metadata_refusal(root, command_name, &error)),
    }
}

/// The stderr disclosure for a root that passed only because this platform's
/// path normalization rebound it to a sibling entry the user did not type
/// (#4951). #4958: any stripped component qualifies — an interior one rebinds
/// the lookup before the final component is considered — and the resolved
/// path names what the run will actually address. `None` when the typed
/// spelling is addressable as typed.
pub(super) fn windows_root_rebind_note(root: &Path, command_name: &str) -> Option<String> {
    if windows_stripped_components(root).is_empty() {
        return None;
    }
    let resolved = resolved_display(root);
    Some(format!(
        "ripr: {command_name} root {} rebinds to {resolved} on this platform \
         (Windows strips trailing dots and spaces from path components); \
         the run addresses the rebound path.",
        root.display()
    ))
}

/// Every typed path component that this platform's path normalization strips
/// trailing dots and spaces from (#4951, #4958). Windows strips them from
/// EVERY component, not only the final one, so an interior `x.` in
/// `<root>/x./child` addresses `<root>/x/child` exactly as a final `x.`
/// addresses `x`. Windows-only: elsewhere such names are literal and
/// addressable, so the vector is empty. Ordered as typed; prefix, root, `.`
/// and `..` components carry no strippable name, so directory references
/// never match.
/// The shared stripped-name predicate: whether this platform's path
/// normalization strips trailing dots and spaces from this component name
/// (#4951). Detection and normalization must agree on exactly these names,
/// so both read this one predicate instead of holding duplicate suffix
/// checks that could diverge.
///
/// A name made only of dots or spaces (for example `...`) trims to an empty
/// component, and collecting into `PathBuf` drops an empty component, so the
/// normalized spelling can name a path shorter than the one the platform
/// actually addresses; no caller compensates for that today.
fn is_windows_stripped(name: &str) -> bool {
    name.ends_with('.') || name.ends_with(' ')
}

pub(super) fn windows_stripped_components(path: &Path) -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    path.components()
        .filter_map(|component| match component {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .filter(|name| is_windows_stripped(name))
        .collect()
}

/// The typed path with every stripped component replaced by the spelling this
/// platform actually addresses (#4958), so a refusal can name the on-disk
/// target without resolving the filesystem. Identity except for stripped
/// components.
pub(super) fn windows_normalized_path(path: &Path) -> std::path::PathBuf {
    path.components()
        .map(|component| match component {
            std::path::Component::Normal(name) => {
                let text = name.to_string_lossy();
                if is_windows_stripped(&text) {
                    std::ffi::OsString::from(text.trim_end_matches(['.', ' ']))
                } else {
                    name.to_os_string()
                }
            }
            component => component.as_os_str().to_os_string(),
        })
        .collect()
}

/// Canonical on-disk spelling of an existing path, with the `\\?\` verbatim
/// prefix `canonicalize` returns on Windows rendered back to its ordinary
/// form, so a message names a path the user can retype.
fn resolved_display(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.display().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    text.strip_prefix(r"\\?\")
        .map(str::to_string)
        .unwrap_or(text)
}

pub(super) fn load_root_input_and_config(root: &Path) -> Result<(CheckInput, RiprConfig), String> {
    let config = load_for_root(root)?;
    let mut input = CheckInput {
        root: root.to_path_buf(),
        ..CheckInput::default()
    };
    apply_to_check_input(&mut input, &config, CheckInputExplicit::default());
    Ok((input, config))
}

/// Write `text` to stdout in bounded chunks.
///
/// A single large write to a Windows console or pipe can fail with
/// `os error 87` ("the parameter is incorrect"); chunking keeps every
/// underlying write small enough to avoid that limit. Write errors are
/// returned as `Err` rather than panicking, so a failed write surfaces as
/// a normal CLI error instead of aborting the process.
///
/// Test builds must publish through the capture-aware `print!` path. libtest
/// intercepts only the macro route; raw Write-handle bytes reach the real
/// stdout, where an in-process command document interleaves with a concurrent
/// `test NAME ... ok` row and the fail-closed windows-advisory summarizer
/// rejects the whole run as an unrecognized observation (nightly
/// 41778491177, run 1, #9272: `test cli::commands::check::tests::
/// enclosing_workspace_does_not_claim_a_nested_repository ... {`). Production
/// keeps the handle path: a closed stdout stays a returned `Err` instead of a
/// `print!` panic, and the chunked writes stay bounded for the console limit.
pub(super) fn write_stdout_chunked(text: &str) -> Result<(), String> {
    crate::analysis::cancellation::begin_cli_publication()?;
    #[cfg(test)]
    {
        print!("{text}");
        Ok(())
    }
    #[cfg(not(test))]
    {
        use std::io::Write;
        const CHUNK: usize = 16 * 1024;
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        for chunk in text.as_bytes().chunks(CHUNK) {
            handle.write_all(chunk).map_err(|err| {
                format!("write to stdout failed: {err}; check where ripr's output goes (a full disk, a closed or read-only file) and rerun; the output is incomplete")
            })?;
        }
        handle
            .flush()
            .map_err(|err| format!("flush stdout failed: {err}; check where ripr's output goes (a full disk, a closed or read-only file) and rerun; the output is incomplete"))
    }
}

/// Error-message markers produced when the reading end of a stdout pipe has
/// closed: `EPIPE` on Unix, `ERROR_NO_DATA` (232) or `ERROR_BROKEN_PIPE`
/// (109) on Windows.
pub const CLOSED_PIPE_MARKERS: [&str; 3] = ["Broken pipe", "(os error 232)", "(os error 109)"];

const CLOSED_STDOUT_WRITE_PREFIXES: [&str; 3] = [
    "write to stdout failed",
    "flush stdout failed",
    "write repo exposure JSON failed",
];

/// A typed stdout write error whose cause is a closed pipe, as produced by
/// the chunked stdout writers and the streamed repo-exposure JSON writer.
pub fn is_closed_stdout_error(message: &str) -> bool {
    CLOSED_STDOUT_WRITE_PREFIXES
        .iter()
        .any(|prefix| message.starts_with(prefix))
        && CLOSED_PIPE_MARKERS
            .iter()
            .any(|marker| message.contains(marker))
}

/// Typed refusal for a [`load_for_root`] failure (#6834, shared #7331).
///
/// A present-but-unloadable config entry is `config_invalid`. No config
/// entry anywhere means automatic language detection refused (e.g. Python
/// markers in a Rust-only binary), not a broken file: the untyped fallback
/// makes no claim, while `config_invalid` would misdirect to
/// `analysis/config-load` (#6952 review).
pub(super) fn config_load_refusal(root: &Path, err: String) -> crate::core_error::CoreError {
    if crate::config::config_discovered_for_root(root) {
        crate::core_error::CoreError::config_invalid(err)
    } else {
        crate::core_error::CoreError::from(err)
    }
}

/// Refusal exit for a post-argv-parse failure of a `--json` command
/// (#7331).
///
/// Writes the shared typed refusal envelope — the same shape `check` uses
/// (#6834), keyed with the refusing command's own `schema_version` — to
/// stdout, then returns the unchanged prose error for stderr. The exit code
/// stays `2` and argv usage errors stay prose-only: every command calls this
/// only below its argv parser, exactly like `refuse_check`.
pub(super) fn refuse_json_envelope(
    schema_version: &'static str,
    scope: &'static str,
    mode: Option<&'static str>,
    root: &Path,
    base: Option<&str>,
    error: impl Into<crate::core_error::CoreError>,
) -> String {
    refuse_json_envelope_checked(schema_version, scope, mode, root, base, error)
        .unwrap_or_else(|failure| failure)
}

/// [`refuse_json_envelope`] that keeps delivery failure distinct: `Ok` is the
/// prose error after the envelope reached stdout; `Err` is a render or stdout
/// write/flush failure, meaning no machine answer was delivered. A caller that
/// maps a refusal to the decision exit (3) must map `Err` to an operational
/// failure (2) instead.
pub(super) fn refuse_json_envelope_checked(
    schema_version: &'static str,
    scope: &'static str,
    mode: Option<&'static str>,
    root: &Path,
    base: Option<&str>,
    error: impl Into<crate::core_error::CoreError>,
) -> Result<String, String> {
    refuse_json_envelope_checked_with_format(
        schema_version,
        scope,
        mode,
        root,
        base,
        error,
        crate::app::OutputFormat::Json,
    )
}

/// Render the existing refusal with the requested JSON presentation.
pub(super) fn refuse_json_envelope_with_format(
    schema_version: &'static str,
    scope: &'static str,
    mode: Option<&'static str>,
    root: &Path,
    base: Option<&str>,
    error: impl Into<crate::core_error::CoreError>,
    format: crate::app::OutputFormat,
) -> String {
    refuse_json_envelope_checked_with_format(schema_version, scope, mode, root, base, error, format)
        .unwrap_or_else(|failure| failure)
}

fn refuse_json_envelope_checked_with_format(
    schema_version: &'static str,
    scope: &'static str,
    mode: Option<&'static str>,
    root: &Path,
    base: Option<&str>,
    error: impl Into<crate::core_error::CoreError>,
    format: crate::app::OutputFormat,
) -> Result<String, String> {
    let error = error.into();
    let rendered = crate::output::limited_check::render_refusal_envelope(
        &crate::output::limited_check::RefusalEnvelopeContext {
            schema_version,
            scope,
            mode,
            root,
            base,
        },
        &error,
    );
    write_stdout_refusal_json(crate::output::compact_json::finish(rendered?, &format))?;
    Ok(error.to_string())
}

/// A supplied input path is read as typed from the current directory, while
/// `--out` resolves against the resolved root (#18989). From a subdirectory
/// the same relative spelling therefore names two files, and a file an
/// earlier command wrote under the root is "not found" here. For each
/// relative input that is absent as typed but present under `root`, say so
/// and name the path that works. Nothing is redirected: the read that
/// follows still uses the typed path and reports its own outcome. A path
/// with a `..` component is left alone.
pub(super) fn inputs_found_only_under_root(
    root: &Path,
    inputs: &[(&str, Option<&Path>)],
) -> Vec<String> {
    if root.as_os_str().is_empty() || root == Path::new(".") {
        return Vec::new();
    }
    inputs
        .iter()
        .filter_map(|(flag, path)| {
            let path = (*path)?;
            // A `..` path can leave the root, so "under the root" would not
            // be true of it; it gets no note.
            let leaves_root = path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir));
            if path.is_absolute() || leaves_root || path.exists() {
                return None;
            }
            let under_root = root.join(path);
            under_root.is_file().then(|| {
                // Quoted like the other paste-able hints, so a path with a
                // space survives the shell.
                let working = crate::agent::loop_commands::shell_arg_for(
                    &crate::output::path::human_path(&under_root),
                    cfg!(windows),
                );
                format!(
                    "ripr: {flag} {} is not in the current directory, where input paths are read, and this run still reads it there; the same path exists under the resolved root: pass {flag} {working}",
                    crate::output::path::human_path(path)
                )
            })
        })
        .collect()
}

/// Print [`inputs_found_only_under_root`] on stderr, terminal-safe.
pub(super) fn note_inputs_found_only_under_root(root: &Path, inputs: &[(&str, Option<&Path>)]) {
    for note in inputs_found_only_under_root(root, inputs) {
        eprintln!("{}", crate::terminal_text::terminal_safe(note));
    }
}

#[cfg(test)]
mod tests;
