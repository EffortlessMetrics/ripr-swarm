//! The config file a package's `scripts.test` hands its test runner
//! (`jest --config ./scripts/jest/jest.config.js`), so the single-file verify
//! command loads the same config (#17346).

use super::super::vitest_config_selection::{Selection, config_selection, selects};
use super::{
    PackageDiscovery, TsFramework, local_binary_launcher, normalized_path, script_commands,
    script_executable,
};
use std::path::Path;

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
    runner_config(script)
}

/// [`script_framework_config`] of one script's text.
pub(super) fn runner_config(script: &str) -> Option<(TsFramework, String)> {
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

/// One of the Vitest configs that the scripts called by `scripts.test` use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CalledConfig {
    /// `None` where the script leaves the config to Vitest.
    path: Option<String>,
    /// The files it runs; `None` when the config is not read exactly.
    selection: Option<Selection>,
}

/// The configs of [`super::runner_script::called_vitest_configs`], read from
/// the package at `root`.
pub(super) fn called_configs(pkg_json: &str, root: &Path) -> Vec<CalledConfig> {
    let Ok(manifest) = serde_json::from_str(pkg_json) else {
        return Vec::new();
    };
    super::runner_script::called_vitest_configs(&manifest)
        .into_iter()
        .map(|path| {
            let selection = match &path {
                // `include` stands relative to the directory Vitest starts in,
                // wherever the config lies.
                Some(path) if crate::domain::verify_config_path_is_package_local(path) => {
                    let file = root.join(path);
                    super::read_config_capped(root, &file)
                        .ok()
                        .and_then(|text| config_selection(&file, &text))
                }
                Some(_) => None,
                None => match super::pnpm_root_vitest::root_config(root) {
                    Some(Some((file, text))) => config_selection(&file, &text),
                    Some(None) => Some(Selection::default()),
                    None => None,
                },
            };
            CalledConfig { path, selection }
        })
        .collect()
}

/// The config to run `file` with, a path relative to the package: the first
/// that is read and selects it, else the first that is not read. `None` when
/// every config is read and leaves the file out (#22942).
fn config_for<'c>(configs: &'c [CalledConfig], file: &str) -> Option<&'c CalledConfig> {
    let runs = |config: &CalledConfig| {
        config
            .selection
            .as_ref()
            .map(|selection| selects(selection, file))
    };
    configs
        .iter()
        .find(|config| runs(config) == Some(true))
        .or_else(|| configs.iter().find(|config| runs(config).is_none()))
}

/// `command` with `--config <path>` directly after the runner when
/// `scripts.test` passes that runner a config, else unchanged (#17346).
///
/// `None` when the script names a config the command cannot carry (outside
/// the package, or not quotable on the host): the command without it would
/// load another config. `None` too when `scripts.test` calls several scripts
/// and no config of theirs runs the file.
pub(super) fn with_script_config(
    command: String,
    discovery: &PackageDiscovery,
    test_file: &Path,
    windows: bool,
) -> Option<String> {
    let called = &discovery.called_script_configs;
    let chosen;
    let config = if called.is_empty() || discovery.framework_hint != Some(TsFramework::Vitest) {
        discovery.script_framework_config.as_ref()
    } else {
        let package = discovery.package_root.as_deref()?;
        let file = test_file.strip_prefix(package).unwrap_or(test_file);
        let path = config_for(called, &normalized_path(file))?.path.clone();
        chosen = path.map(|path| (TsFramework::Vitest, path));
        chosen.as_ref()
    };
    let Some((framework, path)) = config else {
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
