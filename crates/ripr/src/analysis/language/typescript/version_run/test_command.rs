//! Whether the package's own test command runs a test as ripr read it.
//!
//! Running both versions of a method shows what an assertion receives, as
//! long as the method is the one the module declares. A setup file can put
//! another on the prototype (`App.prototype.handle = ..`), and ripr reads
//! those of the runner configs it has as sources. This refuses a test whose
//! `test` script names another config or leaves the test's file out, and one
//! below a runner config that ripr was told not to read.

use super::super::bounded_read::read_config_capped;
use super::super::paths::normalized_path;
use super::super::setup_file_mocks::is_runner_config_source;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Options that change which files run or what runs before them.
const MOVING_OPTIONS: [&str; 8] = [
    "--root",
    "--rootDir",
    "--dir",
    "--project",
    "--projects",
    "--workspace",
    "--setupFiles",
    "--setupFilesAfterEnv",
];

/// `false` when the test command may run something other than `test` with the
/// sources ripr read. A project without a readable `test` script keeps the
/// ordinary reading.
pub(in super::super) fn runs_as_read(
    root: &Path,
    test: &Path,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let test = PathBuf::from(normalized_path(test.strip_prefix(root).unwrap_or(test)));
    let known = |file: &Path| {
        let file = normalized_path(file);
        sources.keys().any(|source| normalized_path(source) == file)
    };
    let mut script_read = false;
    for dir in test.ancestors().skip(1) {
        let unread_config = std::fs::read_dir(root.join(dir)).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let name = PathBuf::from(entry.file_name());
                is_runner_config_source(&name) && !known(&dir.join(name))
            })
        });
        if unread_config {
            return false;
        }
        if script_read {
            continue;
        }
        let Some(script) = read_config_capped(root, &root.join(dir).join("package.json"))
            .ok()
            .map(|text| test_script(&text))
        else {
            continue;
        };
        // The nearest package runs the test.
        script_read = true;
        let file = test.strip_prefix(dir).unwrap_or(&test);
        if script.is_some_and(|script| {
            !script_runs(&script, &normalized_path(file), |config| {
                is_runner_config_source(config) && known(&dir.join(config))
            })
        }) {
            return false;
        }
    }
    true
}

fn test_script(manifest: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(manifest).ok()?;
    Some(manifest.get("scripts")?.get("test")?.as_str()?.to_string())
}

/// Whether every Vitest or Jest command of `script` runs `file` with a config
/// that ripr read.
fn script_runs(script: &str, file: &str, read: impl Fn(&Path) -> bool) -> bool {
    script.split(['&', '|', ';']).all(|command| {
        let mut words = command
            .split_whitespace()
            .map(|word| word.trim_matches(['"', '\'']));
        if !words.any(|word| matches!(word.rsplit('/').next(), Some("vitest" | "jest"))) {
            return true;
        }
        let mut filters = Vec::new();
        while let Some(word) = words.next() {
            let (option, value) = word
                .split_once('=')
                .map_or((word, None), |(option, value)| (option, Some(value)));
            if matches!(option, "--config" | "-c") {
                let config = value.or_else(|| words.next()).unwrap_or_default();
                if !read(Path::new(config.trim_start_matches("./"))) {
                    return false;
                }
            } else if MOVING_OPTIONS.contains(&option) {
                return false;
            } else if !word.starts_with('-')
                && (word.contains('/') || word.contains(".test") || word.contains(".spec"))
            {
                filters.push(word.trim_start_matches("./"));
            }
        }
        // A pattern may select more than its text says.
        filters.is_empty()
            || filters
                .iter()
                .any(|filter| filter.contains(['*', '(', '[', '\\', '$']) || file.contains(filter))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_runs_the_files_it_names_with_the_config_ripr_read() {
        for (script, runs) in [
            ("vitest", true),
            ("vitest run --reporter verbose", true),
            ("tsc && npx vitest run", true),
            ("vitest run test/a.test.ts", true),
            ("vitest run test/", true),
            ("jest 'test/.*\\.ts$'", true),
            ("vitest run --config ./vitest.config.ts", true),
            ("vitest run test/b.test.ts", false),
            ("eslint . && vitest run other/", false),
            ("vitest run --config ./custom.ts", false),
            ("jest -c custom.js", false),
            ("jest --config=custom.js", false),
            ("jest --setupFiles ./setup.js", false),
            ("vitest --root packages/a", false),
            ("mocha --config custom.js", true),
        ] {
            let read = |config: &Path| config == Path::new("vitest.config.ts");
            assert_eq!(
                script_runs(script, "test/a.test.ts", read),
                runs,
                "{script}"
            );
        }
    }
}
