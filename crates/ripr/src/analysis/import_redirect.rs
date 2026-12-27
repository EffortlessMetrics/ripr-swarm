//! Could a test's import have reached another file before the change (#22006)?
//!
//! The TypeScript adapter reads the files of the new version. It sees neither
//! a deleted module, which may have been the file that an import found before
//! (`area.js` beside `area.ts`), nor the configuration files that say where an
//! import leads. A class named beside a message check must fail on the old
//! code, so it is withheld where either changed.

use super::diff::ChangedFile;
use super::language::{LanguageId, route};
use crate::domain::Finding;
use std::path::{Path, PathBuf};

const CLASS_PIN: &str = "typescript_error_class_pin: ";

/// Files that can redirect an import, beside the patterns in `resolves`.
const RESOLUTION_FILES: [&str; 8] = [
    ".babelrc",
    ".babelrc.json",
    ".swcrc",
    "bunfig.toml",
    "deno.json",
    "deno.jsonc",
    "import_map.json",
    "pnpm-workspace.yaml",
];

/// Drop every class pin from `findings` when the change may have redirected
/// an import. `without_text` are the deleted files and those that Git shows as
/// binary. `some_files_unread` says that `changed` lacks a file of the
/// change: one outside `--path`, one marked as generated, or a rename,
/// for example.
///
/// A change outside `--root` is not known here.
pub(super) fn withhold_class_pins(
    findings: &mut [Finding],
    changed: &[ChangedFile],
    without_text: &[PathBuf],
    some_files_unread: bool,
) {
    if !some_files_unread
        && !without_text
            .iter()
            .any(|path| is_module(path) || resolves(path))
        && !changed.iter().any(redirects)
    {
        return;
    }
    for finding in findings {
        finding.evidence.retain(|line| !line.starts_with(CLASS_PIN));
    }
}

fn is_module(path: &Path) -> bool {
    matches!(
        route(path),
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
    )
}

fn file_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}

fn resolves(path: &Path) -> bool {
    let name = file_name(path);
    name == "package.json"
        || name.contains(".config.")
        || name.starts_with("vitest.workspace.")
        || (name.ends_with(".json")
            && (name.starts_with("tsconfig") || name.starts_with("jsconfig")))
        || RESOLUTION_FILES.contains(&name)
}

fn redirects(file: &ChangedFile) -> bool {
    if file_name(&file.path) != "package.json" {
        return resolves(&file.path);
    }
    file.added_lines
        .iter()
        .chain(&file.removed_lines)
        .any(|line| !is_version_line(&line.text))
}

/// `"name": "1.2.3"`, the line that a release or an update of a dependency
/// changes. Every other line of a `package.json` may name a file.
fn is_version_line(line: &str) -> bool {
    let line = line.trim().trim_end_matches(',');
    if line.is_empty() {
        return true;
    }
    line.split_once(": \"")
        .and_then(|(_, value)| value.strip_suffix('"'))
        .is_some_and(|value| {
            value.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '^' | '~'))
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '^' | '~' | '.' | '-' | '+'))
                && value.contains('.')
                && !value.ends_with("js")
        })
}

#[cfg(test)]
mod tests {
    use super::{is_version_line, resolves};
    use std::path::Path;

    #[test]
    fn a_version_line_names_no_file() {
        for (line, version) in [
            ("  \"version\": \"1.2.3\",", true),
            ("    \"vitest\": \"^3.0.0-beta.1\"", true),
            ("  \"main\": \"./old.js\",", false),
            ("  \"main\": \"old.js\",", false),
            ("    \"#area\": \"./src/old.ts\"", false),
            ("    \"area\": \"workspace:*\"", false),
            ("  \"exports\": {", false),
        ] {
            assert_eq!(is_version_line(line), version, "{line}");
        }
    }

    #[test]
    fn configuration_files_can_redirect_an_import() {
        for (path, expected) in [
            ("vitest.config.ts", true),
            ("packages/a/tsconfig.build.json", true),
            ("package.json", true),
            ("src/area.ts", false),
            ("data/config.json", false),
        ] {
            assert_eq!(resolves(Path::new(path)), expected, "{path}");
        }
    }
}
