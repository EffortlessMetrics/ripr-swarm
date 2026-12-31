//! The config file a package's `scripts.test` hands its test runner
//! (`jest --config ./scripts/jest/jest.config.js`), so the single-file verify
//! command loads the same config (#17346).

use super::{
    PackageDiscovery, TsFramework, local_binary_launcher, script_commands, script_executable,
};

/// The runner and unquoted config path that `scripts.test` passes with
/// `--config <path>`, `--config=<path>` or `-c <path>`.
///
/// Read from the raw (not lowercased) script, so the path keeps its case.
/// Only one plain `jest` or `vitest` command counts: a chain, a dispatcher or
/// a wrapped shell program may run another config, and an inline JSON config
/// (`jest --config '{...}'`) is not a path.
pub(super) fn script_framework_config(pkg_json: &str) -> Option<(TsFramework, String)> {
    let value: serde_json::Value = serde_json::from_str(pkg_json).ok()?;
    // The script that runs the tests may have another name (#22857).
    let named = super::runner_script::runner_script(&value).map(|(_, script)| script);
    let script = match &named {
        Some(script) => script.as_str(),
        None => value.get("scripts")?.get("test")?.as_str()?,
    };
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
    Some((framework, path.to_string()))
}

/// `command` with `--config <path>` directly after the runner when
/// `scripts.test` passes that runner a config, else unchanged (#17346).
///
/// `None` when the script names a config the command cannot carry (outside
/// the package, or not quotable on the host): the command without it would
/// load another config.
pub(super) fn with_script_config(
    command: String,
    discovery: &PackageDiscovery,
    windows: bool,
) -> Option<String> {
    let Some((framework, path)) = &discovery.script_framework_config else {
        return Some(command);
    };
    if discovery.framework_hint != Some(*framework) {
        return Some(command);
    }
    let runner = match framework {
        TsFramework::Jest => "jest",
        TsFramework::Vitest => "vitest run",
        _ => return Some(command),
    };
    if !crate::domain::verify_config_path_is_package_local(path) {
        return None;
    }
    let path = crate::domain::shell_quote_file_arg_for_host(path, windows)?;
    let runner = format!("{} {runner}", local_binary_launcher(discovery.runner_hint));
    let arguments = command.strip_prefix(&runner)?;
    Some(format!("{runner} --config {path}{arguments}"))
}

#[cfg(test)]
mod tests;
