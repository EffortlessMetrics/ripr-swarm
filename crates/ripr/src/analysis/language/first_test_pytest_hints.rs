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
    if let Some(text) = crate::analysis::committed_source::committed_text_at(path, MAX_CONFIG_BYTES)
    {
        return text.ok();
    }
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > MAX_CONFIG_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn ini_style_config(file_name: &str) -> bool {
    matches!(
        file_name,
        "pytest.ini" | ".pytest.ini" | "tox.ini" | "setup.cfg"
    )
}

fn collect_ini_continuations<'a, I>(lines: &mut std::iter::Peekable<I>) -> String
where
    I: Iterator<Item = &'a str>,
{
    let mut value = String::new();
    while let Some(raw) = lines.peek().copied() {
        if raw.trim().is_empty() {
            break;
        }
        if raw.starts_with('[') && !raw.contains('=') {
            break;
        }
        let Some(first) = raw.chars().next() else {
            break;
        };
        if first != ' ' && first != '\t' {
            break;
        }
        let raw = match lines.next() {
            Some(line) => line,
            None => break,
        };
        if !value.is_empty() {
            value.push(' ');
        }
        value.push_str(raw.trim());
    }
    value
}

fn key_value_suggests_unindexed(key: &str, value: &str) -> bool {
    match key {
        "python_files" | "python_classes" | "python_functions" => {
            !value.is_empty() && value != "[]"
        }
        "addopts" => value.contains("--doctest-modules"),
        _ => false,
    }
}

fn section_suggests_unindexed(text: &str, file_name: &str) -> bool {
    let headers: &[&str] = match file_name {
        "pyproject.toml" => &["[tool.pytest.ini_options]", "[tool.pytest]"],
        "tox.ini" => &["[pytest]"],
        "setup.cfg" => &["[tool:pytest]"],
        _ => &["[pytest]"],
    };
    let ini_style = ini_style_config(file_name);
    let mut lines = text.lines().peekable();
    while let Some(raw_line) = lines.next() {
        let line = raw_line.trim();
        if !headers.contains(&line) {
            continue;
        }
        while let Some(raw_peek) = lines.peek().copied() {
            let peek = raw_peek.trim();
            if peek.starts_with('[') && !peek.contains('=') {
                break;
            }
            let Some(raw_line) = lines.next() else {
                break;
            };
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((key, value_part)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let mut value = value_part.trim().to_string();
            if ini_style && value.is_empty() {
                value = collect_ini_continuations(&mut lines);
            }
            if key_value_suggests_unindexed(key, &value) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;
