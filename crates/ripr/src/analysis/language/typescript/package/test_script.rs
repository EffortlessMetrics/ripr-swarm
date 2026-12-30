//! The manifest script that runs a package's tests, when it is not a plain
//! `scripts.test` (#22857).

use super::script_commands;

/// The text of the script that runs this package's tests.
///
/// - `test` that only calls other scripts of this manifest
///   (`pnpm test:node && pnpm test:edge`): the first of them that runs Vitest
///   or Jest directly, with its `--config`.
/// - no `test`: a script of [`is_test_script_name`] that runs plain Vitest or
///   Jest, with no config, since its name does not say which files it covers.
/// - anything else: `test` as written.
pub(super) fn test_script(manifest: &serde_json::Value) -> Option<&str> {
    let scripts = manifest.get("scripts")?.as_object()?;
    let text = |name: &str| scripts.get(name).and_then(serde_json::Value::as_str);
    let Some(test) = text("test") else {
        return scripts
            .iter()
            .filter(|(name, _)| is_test_script_name(name))
            .filter_map(|(_, script)| script.as_str())
            .find(|script| runs_framework_directly(script) == Some(false));
    };
    Some(
        called_scripts(test)
            .and_then(|names| {
                let called = names.iter().map(|name| text(name));
                // A name this manifest does not hold is a binary, not a script.
                let called = called.collect::<Option<Vec<_>>>()?;
                called
                    .into_iter()
                    .find(|script| runs_framework_directly(script).is_some())
            })
            .unwrap_or(test),
    )
}

/// `test:unit`, `test:lib`, `unit`. Names that say another kind of run are
/// left out.
fn is_test_script_name(name: &str) -> bool {
    let kind = match name.split_once(':') {
        Some(("test", kind)) => kind,
        None => name,
        Some(_) => return false,
    };
    matches!(kind, "unit" | "lib" | "vitest" | "jest" | "run" | "node")
        && (name.contains(':') || kind == "unit")
}

/// The scripts a chain of `<package manager> [run] <name>` calls, when every
/// command of it is such a call with no further argument.
fn called_scripts(script: &str) -> Option<Vec<String>> {
    let commands = script_commands(script)?;
    let mut names = Vec::new();
    for words in &commands {
        let words: Vec<&str> = words.iter().map(|(word, _)| word.as_str()).collect();
        let name = match words.as_slice() {
            // `a && b` holds an empty command between the two `&`.
            [] => continue,
            ["npm" | "pnpm" | "yarn" | "bun", "run", name] => name,
            ["pnpm" | "yarn", name] => name,
            _ => return None,
        };
        names.push((*name).to_string());
    }
    (!names.is_empty()).then_some(names)
}

/// Is this one `vitest` or `jest` command that covers the files its config
/// selects? `Some(true)` when it names that config itself. A filter, a watch
/// flag or any other argument is `None`.
fn runs_framework_directly(script: &str) -> Option<bool> {
    let commands = script_commands(script)?;
    let [words] = commands.as_slice() else {
        return None;
    };
    let mut words = words.iter().map(|(word, _)| word.as_str()).peekable();
    let vitest = match words.next()? {
        "vitest" => true,
        "jest" => false,
        _ => return None,
    };
    if vitest {
        words.next_if_eq(&"run");
    }
    let mut has_config = false;
    while let Some(word) = words.next() {
        match word {
            "--run" if vitest => {}
            "--config" | "-c" => {
                words.next()?;
                has_config = true;
            }
            _ if word.starts_with("--config=") => has_config = true,
            _ => return None,
        }
    }
    Some(has_config)
}

#[cfg(test)]
mod tests;
