//! A package whose Vitest or Jest run stands in a script other than
//! `scripts.test` (#22857): `"test:lib": "vitest"` with no `test` script, or
//! `"test": "pnpm test:node && pnpm test:edge"`.

use super::{TsFramework, script_commands};

/// The framework and the raw text of the script, other than `scripts.test`
/// itself, that runs this package's tests.
///
/// - A `test` that only calls scripts of the same manifest, joined by `&&` and
///   without arguments, resolves to the first of them that starts Vitest or
///   Jest.
/// - Without a `test` script, a `test:*`, `test-*` or `unit` script counts when it is
///   that runner with no config, and no other one names the other runner.
///
/// `None` for every other shape: a filter, a watch flag, an environment
/// variable or another tool in the script is one that a single-file command
/// would drop.
pub(super) fn runner_script(manifest: &serde_json::Value) -> Option<(TsFramework, String)> {
    let scripts = manifest.get("scripts")?.as_object()?;
    let text = |name: &str| scripts.get(name)?.as_str();
    if scripts.contains_key("test") {
        let called = called_scripts(text("test")?)?
            .into_iter()
            .map(|name| (name != "test").then(|| text(&name)).flatten())
            .collect::<Option<Vec<_>>>()?;
        let first = called.into_iter().find(|script| starts_runner(script))?;
        let (framework, _) = plain_runner(first)?;
        return Some((framework, first.to_string()));
    }
    let mut found: Option<(TsFramework, String)> = None;
    for (name, script) in scripts {
        if name != "unit" && !name.starts_with("test:") && !name.starts_with("test-") {
            continue;
        }
        let Some(script) = script.as_str() else {
            continue;
        };
        let Some((framework, false)) = plain_runner(script) else {
            continue;
        };
        match &found {
            Some((other, _)) if *other != framework => return None,
            Some(_) => {}
            None => found = Some((framework, script.to_string())),
        }
    }
    found
}

/// The config each Vitest script passes that `scripts.test` calls, in the order
/// of the calls, when it calls more than one (#22942). `None` for a script that
/// leaves the config to Vitest. Each of them runs its own test files, so the
/// first one's config need not run the related test.
pub(super) fn called_vitest_configs(manifest: &serde_json::Value) -> Vec<Option<String>> {
    let Some((TsFramework::Vitest, _)) = runner_script(manifest) else {
        return Vec::new();
    };
    let text = |name: &str| manifest.get("scripts")?.get(name)?.as_str();
    let configs: Vec<Option<String>> = text("test")
        .and_then(called_scripts)
        .unwrap_or_default()
        .iter()
        .filter_map(|name| text(name))
        .filter_map(|script| match plain_runner(script)? {
            (TsFramework::Vitest, true) => {
                Some(Some(super::script_config::runner_config(script)?.1))
            }
            (TsFramework::Vitest, false) => Some(None),
            _ => None,
        })
        .collect();
    if configs.len() > 1 {
        configs
    } else {
        Vec::new()
    }
}

/// The scripts that `script` calls when it does nothing else.
fn called_scripts(script: &str) -> Option<Vec<String>> {
    script
        .split("&&")
        .map(|command| {
            let words = single_command(command)?;
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            match words.as_slice() {
                ["npm" | "pnpm" | "yarn", "run", name]
                | ["npm", "run-script", name]
                | ["pnpm" | "yarn", name] => Some((*name).to_string()),
                _ => None,
            }
        })
        .collect()
}

/// The words of a script that is one command.
fn single_command(script: &str) -> Option<Vec<String>> {
    match script_commands(script)?.as_slice() {
        [words] => Some(words.iter().map(|(word, _)| word.clone()).collect()),
        _ => None,
    }
}

/// Does any command of `script` start Vitest or Jest, in whatever form?
fn starts_runner(script: &str) -> bool {
    script_commands(script).is_none_or(|commands| {
        commands.iter().flatten().any(|(word, _)| {
            matches!(
                word.rsplit(['/', '\\']).next(),
                Some("vitest" | "jest" | "jest.js" | "vitest.mjs")
            )
        })
    })
}

/// The runner of a script that is one `vitest` or `jest` command, and whether
/// it passes a config. Only options that leave the selection of tests and the
/// result of one file alone are read.
fn plain_runner(script: &str) -> Option<(TsFramework, bool)> {
    let words = single_command(script)?;
    let mut words = words.iter().map(String::as_str);
    let framework = match words.next()? {
        "vitest" => TsFramework::Vitest,
        "jest" => TsFramework::Jest,
        _ => return None,
    };
    let mut config = false;
    let mut first = true;
    while let Some(word) = words.next() {
        match word {
            "run" if first && framework == TsFramework::Vitest => {}
            "--config" | "-c" => {
                words.next()?;
                config = true;
            }
            "--run" | "--no-watch" | "--watch=false" | "--watchAll=false" | "--passWithNoTests"
            | "--coverage" | "--silent" | "--verbose" | "--ci" => {}
            _ if word.starts_with("--config=") => config = true,
            _ if word.starts_with("--retry=") || word.starts_with("--reporter=") => {}
            _ => return None,
        }
        first = false;
    }
    Some((framework, config))
}

#[cfg(test)]
mod tests;
