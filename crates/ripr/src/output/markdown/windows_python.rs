//! Shell-named displays for a producer-verified, project-relative Python route.

use super::powershell_literal_from_value;
use crate::agent::loop_commands::{needs_terminal_escape, root_path_text_for_host, shell_arg_for};

/// The caller binds the Python project and its pytest selector. An absolute
/// directory must already be confined to the selected workspace. Neither input
/// is a command: only the fixed native invocation below is rendered.
pub(crate) fn windows_python_pytest_forms(cwd: &str, selector: &str) -> Option<serde_json::Value> {
    if cwd.is_empty()
        || selector.is_empty()
        || selector.starts_with(['-', '@'])
        || cwd
            .chars()
            .chain(selector.chars())
            .any(|ch| ch.is_control() || needs_terminal_escape(ch) || ch == '"')
    {
        return None;
    }
    let cwd = root_path_text_for_host(cwd, true);
    let (test_file, _) = selector.split_once("::")?;
    // A component with a trailing dot or space can only name its original
    // file under verbatim Windows path semantics, which Git Bash does not share.
    if cwd.starts_with("//?/")
        || cwd.starts_with("//./")
        || cwd
            .split('/')
            .chain(test_file.split(['/', '\\']))
            .any(|part| part != "." && part.ends_with(['.', ' ']))
    {
        return None;
    }
    let drive =
        cwd.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && cwd.get(1..3) == Some(":/");
    // A drive-relative path or a PowerShell provider name cannot be bound to
    // the same filesystem directory in both shells.
    let path = if drive { &cwd[2..] } else { &cwd };
    if path.contains(':') || (cwd.starts_with('/') && !cwd.starts_with("//")) {
        return None;
    }
    let cwd = if drive || cwd.starts_with('/') {
        cwd
    } else {
        // Avoid CDPATH, home expansion, and the special `cd -` argument.
        format!("./{cwd}")
    };
    let bash_cwd = shell_arg_for(&cwd, false);
    let bash_selector = shell_arg_for(selector, false);
    let ps_cwd = powershell_literal_from_value(&cwd);
    let ps_selector = powershell_literal_from_value(selector);
    // A child shell preserves the interactive location and returns the native
    // exit code, including a failed Set-Location or missing python.exe. A
    // trailing Pop-Location in the caller would incorrectly set $? to true.
    // Honor the first application on PATH. A batch shim has cmd.exe argument
    // expansion rules and cannot promise literal selector bytes.
    let powershell = format!(
        "powershell.exe -NoProfile -NonInteractive -Command {{ $ErrorActionPreference = 'Stop'; Set-Location -LiteralPath {ps_cwd}; $python = (Get-Command -Name python -CommandType Application)[0].Path; if ($python -notlike '*.exe') {{ throw 'The selected python is a shim. Activate a native Python interpreter to use this form.' }}; & $python -m pytest {ps_selector}; exit $LASTEXITCODE }}"
    );
    Some(serde_json::json!({
        "bash": format!("(cd -P -- {bash_cwd} && MSYS2_ARG_CONV_EXCL='*' python -m pytest {bash_selector})"),
        "powershell": powershell,
    }))
}

#[cfg(test)]
mod tests;
