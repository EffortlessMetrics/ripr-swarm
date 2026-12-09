use std::path::{Path, PathBuf};

pub(crate) fn expect_value<'a>(
    args: &'a [String],
    idx: usize,
    flag: &str,
) -> Result<&'a str, String> {
    args.get(idx)
        .map(|s| s.as_str())
        .ok_or_else(|| missing_value(flag))
}

/// The refusal for a value flag with nothing after it. Parsers that read
/// argv their own way (a following flag counts as a missing value) use it
/// too, so every spelling of this refusal carries the typed code (#11979).
pub(crate) fn missing_value(flag: &str) -> String {
    let message = format!("missing value for {flag}; pass a value right after it");
    // #11979: the typed code and flag travel to the JSON-requested boundary.
    crate::cli::usage_refusal::note_missing_value(flag, &message);
    message
}

/// The value of a path-taking flag, refused when it is empty or blank.
///
/// An empty path is almost always an unset shell variable (`--out "$DIR"`).
/// Left alone it reaches the filesystem as the current directory or as a
/// nameless file and fails far from the cause, or, for an output directory,
/// writes into the working tree and exits 0.
pub(crate) fn expect_path_value<'a>(
    args: &'a [String],
    idx: usize,
    flag: &str,
) -> Result<&'a str, String> {
    let value = expect_value(args, idx, flag)?;
    if value.trim().is_empty() {
        // Typed like a missing value under a JSON request (#14859).
        return Err(crate::cli::usage_refusal::empty_value(
            flag,
            &format!(
                "{flag} requires a non-empty path; pass a path right after it (an empty value usually means an unset shell variable)"
            ),
        ));
    }
    Ok(value)
}

/// Reconcile a `--root VALUE` occurrence against the root a command parser
/// has already accepted (#9008, #10542).
///
/// #9008: a repeated `--root` with a *different* value is a usage error, not
/// a silent last-win that analyzes a root the user never meant. The error
/// names the command and both values, matching the tone of the agent
/// family's `refuse_repeated_flag` (`{command} takes {flag} once`).
///
/// #10542: `--root` deliberately stays friendly to scripted double-root
/// invocations, so an *identical* repeat is silently absorbed instead of
/// refused. The comparison is on the raw value against the already-set root;
/// parsers track whether their current root came from an explicit `--root`
/// (`current_explicit`) so the implicit default (usually `.`) is simply
/// upgraded by the first explicit occurrence, and a conflict between two
/// explicit values is what refuses.
///
/// Callers set `current` to the already-accepted root (the implicit default
/// when nothing was accepted yet) and pass `current_explicit = true` only
/// after an explicit `--root` was seen; on `Ok` they store the returned root
/// and mark it explicit.
pub(crate) fn reconcile_root(
    current: &Path,
    current_explicit: bool,
    value: &str,
    command: &str,
) -> Result<PathBuf, String> {
    if current_explicit && current != Path::new(value) {
        return Err(format!(
            "{command} takes --root once (got '{}' and '{value}')",
            current.display()
        ));
    }
    Ok(PathBuf::from(value))
}

/// Reconcile a repeated single-value input flag the same way as `--root`
/// (#9008, #17579): an identical repeat is absorbed for scripted invocations, a
/// different value is a usage error naming both. Used for flags that choose
/// what is analyzed or which file is read or written (`check --base`,
/// `--diff`, `--gap-ledger`), where a silent last-win drops one of them.
/// Tuning flags such as `--mode` keep the conventional last-wins override.
pub(crate) fn reconcile_value(
    previous: Option<&str>,
    flag: &str,
    value: &str,
    command: &str,
) -> Result<(), String> {
    match previous {
        Some(previous) if previous != value => Err(format!(
            "{command} takes {flag} once (got '{previous}' and '{value}'); pass one of them"
        )),
        _ => Ok(()),
    }
}

/// Place an implicit default output under the selected root (#15378).
///
/// Report readers (`reports ci-summary --root`, the gate report's hints and
/// the agent commands) look under `<root>/target/ripr`, so a writer's
/// *default* destination follows `--root` too. An explicit relative output
/// keeps its documented invoking-directory meaning; only defaults move. The
/// implicit `.` root keeps the bare relative spelling so existing messages
/// and reports are unchanged.
pub(crate) fn default_output_under_root(root: &Path, default: &str) -> PathBuf {
    if root == Path::new(".") || root.as_os_str().is_empty() {
        PathBuf::from(default)
    } else {
        root.join(default)
    }
}

#[cfg(test)]
mod tests;
