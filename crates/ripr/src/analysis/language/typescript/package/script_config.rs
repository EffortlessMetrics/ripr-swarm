//! The config file a package's `scripts.test` hands its test runner
//! (`jest --config ./scripts/jest/jest.config.js`), so the single-file verify
//! command loads the same config (#17346).

use super::{TsFramework, script_commands, script_executable, shell_quote_file_arg};

/// The runner and shell-quoted config path that `scripts.test` passes with
/// `--config <path>`, `--config=<path>` or `-c <path>`.
///
/// Read from the raw (not lowercased) script, so the path keeps its case.
/// Only one plain `jest` or `vitest` command counts: a chain, a dispatcher or
/// a wrapped shell program may run another config, and an inline JSON config
/// (`jest --config '{...}'`) is not a path.
pub(super) fn script_framework_config(pkg_json: &str) -> Option<(TsFramework, String)> {
    let value: serde_json::Value = serde_json::from_str(pkg_json).ok()?;
    let script = value.get("scripts")?.get("test")?.as_str()?;
    let commands = script_commands(script)?;
    let [words] = commands.as_slice() else {
        return None;
    };
    let (executable, _) = script_executable(words)?;
    let framework = match executable {
        "jest" => TsFramework::Jest,
        "vitest" => TsFramework::Vitest,
        _ => return None,
    };
    let mut args = words
        .iter()
        .map(|(word, _)| word.as_str())
        .skip_while(|word| word.rsplit(['/', '\\']).next() != Some(executable))
        .skip(1);
    let path = loop {
        let arg = args.next()?;
        if let Some(path) = arg.strip_prefix("--config=") {
            break path;
        }
        if arg == "--config" || arg == "-c" {
            break args.next()?;
        }
    };
    let path = path.trim();
    if path.is_empty() || path.starts_with(['{', '-']) {
        return None;
    }
    Some((framework, shell_quote_file_arg(path)))
}

#[cfg(test)]
mod tests;
