//! Files that Go source compiles in with `//go:embed`. A change to one changes
//! what the program does, and a deleted one is no longer in any package, so the
//! patterns are read from the source.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(super) struct Patterns<'a> {
    root: &'a Path,
    /// The patterns in each directory read so far.
    read: BTreeMap<PathBuf, Vec<String>>,
}

impl<'a> Patterns<'a> {
    pub(super) fn new(root: &'a Path) -> Self {
        Self {
            root,
            read: BTreeMap::new(),
        }
    }

    /// Whether non-test Go source at or above `file`, in its module, embeds it.
    /// A pattern that is not simple counts as a match.
    pub(super) fn name(&mut self, file: &Path) -> bool {
        let Some(module) = super::module_dir(self.root, file) else {
            return false;
        };
        file.ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(&module))
            .any(|dir| {
                let root = self.root;
                let patterns = self
                    .read
                    .entry(dir.to_path_buf())
                    .or_insert_with(|| read_patterns(&root.join(dir)));
                file.strip_prefix(dir)
                    .is_ok_and(|rest| patterns.iter().any(|pattern| matches(pattern, rest)))
            })
    }
}

fn read_patterns(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|extension| extension == "go")
                && !super::is_go_test_path(path)
                && path.is_file()
        })
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|line| line.trim_start().strip_prefix("//go:embed"))
                .filter(|rest| rest.starts_with([' ', '\t']))
                .flat_map(split)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The patterns of one directive. A pattern in quotes may hold spaces.
fn split(text: &str) -> Vec<String> {
    let mut patterns = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let quote = matches!(first, '"' | '`').then_some(first);
        let body = &rest[quote.map_or(0, char::len_utf8)..];
        let end = body
            .find(|character: char| quote.map_or(character.is_whitespace(), |q| q == character))
            .unwrap_or(body.len());
        patterns.push(body[..end].to_string());
        rest = body[end..]
            .trim_start_matches(|character| Some(character) == quote)
            .trim_start();
    }
    patterns
}

/// Whether `pattern` names `file`, or a directory that holds it.
fn matches(pattern: &str, file: &Path) -> bool {
    let pattern = pattern.strip_prefix("all:").unwrap_or(pattern);
    let mut parts = file.iter();
    pattern.split('/').all(|part| {
        parts
            .next()
            .is_some_and(|name| matches_part(part, &name.to_string_lossy()))
    })
}

fn matches_part(pattern: &str, name: &str) -> bool {
    if pattern.contains(['?', '[', '\\']) {
        return true;
    }
    let Some((first, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(mut left) = name.strip_prefix(first) else {
        return false;
    };
    let mut pieces: Vec<&str> = rest.split('*').collect();
    let last = pieces.pop().unwrap_or_default();
    for piece in pieces {
        match left.find(piece) {
            Some(at) => left = &left[at + piece.len()..],
            None => return false,
        }
    }
    left.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::{matches, split};
    use std::path::Path;

    #[test]
    fn a_directive_can_hold_several_patterns() {
        assert_eq!(
            split(" a.txt \"b c.txt\"\t`d e/*`  all:web"),
            ["a.txt", "b c.txt", "d e/*", "all:web"]
        );
    }

    #[test]
    fn a_pattern_names_a_file_or_a_directory_above_it() {
        for (pattern, file, expected) in [
            ("greeting.txt", "greeting.txt", true),
            ("greeting.txt", "sub/greeting.txt", false),
            ("web", "web/css/site.css", true),
            ("all:web", "web/.hidden", true),
            ("web/*", "web/index.html", true),
            ("web/*.html", "web/index.html", true),
            ("web/*.html", "web/index.css", false),
            ("t*s/a*b*c", "tests/aXbYc", true),
            ("t*s/a*b*c", "tests/acb", false),
            ("*.txt", "README.md", false),
            ("file?.txt", "file1.txt", true),
        ] {
            assert_eq!(
                matches(pattern, Path::new(file)),
                expected,
                "{pattern} {file}"
            );
        }
    }
}
