//! Signals that pytest may collect tests ripr's default scan does not index
//! (#21966).

use std::path::Path;

const MAX_CONFIG_BYTES: u64 = 64 * 1024;

/// Whether project pytest configuration names collection outside ripr's default
/// scan (`test_*.py` / `test_*` defs) or enables module doctests.
pub(super) fn pytest_config_suggests_unindexed_tests(root: &Path) -> bool {
    for name in [
        "pytest.ini",
        ".pytest.ini",
        "pytest.toml",
        ".pytest.toml",
        "pyproject.toml",
        "tox.ini",
        "setup.cfg",
    ] {
        let path = root.join(name);
        let Some(text) = read_bounded(&path) else {
            continue;
        };
        if section_suggests_unindexed(&text, name) {
            return true;
        }
    }
    false
}

fn read_bounded(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > MAX_CONFIG_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn section_suggests_unindexed(text: &str, file_name: &str) -> bool {
    let headers: &[&str] = match file_name {
        "pyproject.toml" => &["[tool.pytest.ini_options]", "[tool.pytest]"],
        "tox.ini" => &["[pytest]"],
        "setup.cfg" => &["[tool:pytest]"],
        _ => &["[pytest]"],
    };
    let mut lines = text.lines().map(str::trim).peekable();
    while let Some(line) = lines.next() {
        if !headers.contains(&line) {
            continue;
        }
        while let Some(line) = lines.peek().copied() {
            if line.starts_with('[') && !line.contains('=') {
                break;
            }
            let Some(line) = lines.next() else {
                break;
            };
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "python_files" | "python_classes" | "python_functions" => {
                    if value.is_empty() || value == "[]" {
                        continue;
                    }
                    return true;
                }
                "addopts" if value.contains("--doctest-modules") => return true,
                _ => {}
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;
