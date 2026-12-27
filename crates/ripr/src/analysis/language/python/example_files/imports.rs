//! The imports a Python file writes, and the example files they reach.
//!
//! Read from the text rather than the parsed tree: the retained facts hold a
//! module's top-level imports only, and a file that does not parse, a doctest
//! and a program inside a string import too.

use super::{FOLDER, is_name_character};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Calls whose first argument is the name of a module to import.
const IMPORT_CALLS: [&str; 4] = ["import_module", "__import__", "run_module", "resolve_name"];

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Import {
    /// The dotted name as written, with the imported member.
    pub(super) name: Vec<String>,
    /// For a relative import, the package it starts from.
    package: Option<Vec<String>>,
    /// The name goes on with a value (`f"shop.{name}"`).
    goes_on: bool,
}

impl Import {
    pub(super) fn names_the_folder(&self) -> bool {
        self.name.iter().any(|part| part == FOLDER)
    }

    /// Whether a relative import names a module of the workspace.
    pub(super) fn is_found(&self, sources: &HashMap<PathBuf, String>) -> bool {
        self.package.as_ref().is_some_and(|package| {
            let mut path: PathBuf = package.iter().collect();
            self.name.iter().any(|part| {
                path.push(part);
                sources.contains_key(&path.with_extension("py"))
                    || sources.contains_key(&path.join("__init__.py"))
            })
        })
    }
}

/// Every module name that `text` imports, at any place in a line.
pub(super) fn imports(file: &Path, text: &str) -> Vec<Import> {
    let mut found = Vec::new();
    for (before, after) in words(text, "import") {
        if !after.starts_with([' ', '\t', '\u{c}', '\\', '(', '*']) {
            continue;
        }
        let (package, module) = match source_module(before) {
            None => (None, Vec::new()),
            Some(module) => {
                let level = module.chars().take_while(|part| *part == '.').count();
                (package_above(file, level), parts(&module))
            }
        };
        let names = imported_names(after);
        if names.is_empty() && !module.is_empty() {
            found.push(Import {
                name: module.clone(),
                package: package.clone(),
                goes_on: false,
            });
        }
        found.extend(names.into_iter().map(|name| Import {
            name: [module.clone(), name].concat(),
            package: package.clone(),
            goes_on: false,
        }));
    }
    for call in IMPORT_CALLS {
        for (_, after) in words(text, call) {
            let Some(argument) = after.trim_start().strip_prefix('(') else {
                continue;
            };
            let name: String = argument
                .trim_start()
                .trim_start_matches(['f', 'r', 'F', 'R'])
                .trim_start_matches(['"', '\''])
                .chars()
                .take_while(|character| is_name_character(*character) || *character == '.')
                .collect();
            if argument.contains(['"', '\'']) && !parts(&name).is_empty() {
                found.push(Import {
                    goes_on: name.ends_with('.'),
                    name: parts(&name),
                    package: None,
                });
            }
        }
    }
    found
}

/// The module of `from <module> import`, given the text before `import`.
fn source_module(before: &str) -> Option<String> {
    let mut rest = before;
    let mut words: Vec<&str> = Vec::new();
    loop {
        rest = rest.trim_end_matches([' ', '\t', '\u{c}']);
        let joined = rest
            .strip_suffix("\\\n")
            .or_else(|| rest.strip_suffix("\\\r\n"));
        if let Some(line) = joined {
            rest = line;
            continue;
        }
        let start = rest
            .trim_end_matches(|character| is_name_character(character) || character == '.')
            .len();
        let word = &rest[start..];
        // `from` may touch the dots of a relative import.
        let (word, dots) = word
            .strip_prefix("from.")
            .map_or((word, None), |_| ("from", Some(&word[4..])));
        words.extend(dots);
        if word == "from" {
            words.reverse();
            return Some(words.concat());
        }
        // More words than a spaced dotted name has: a sentence.
        if word.is_empty() || words.len() > 8 {
            return None;
        }
        words.push(word);
        rest = &rest[..start];
    }
}

/// The dotted names after `import`; none for a star.
fn imported_names(after: &str) -> Vec<Vec<String>> {
    let after = after.trim_start_matches([' ', '\t', '\u{c}', '\\', '\r', '\n']);
    let list: String = if let Some(list) = after.strip_prefix('(') {
        let mut text = String::new();
        for line in list.lines() {
            let code = line.split('#').next().unwrap_or_default();
            text.push_str(code.split(')').next().unwrap_or_default());
            text.push(' ');
            if code.contains(')') {
                break;
            }
        }
        text
    } else {
        let mut text = String::new();
        for line in after.lines() {
            let code = line.split([';', '#']).next().unwrap_or_default();
            text.push_str(code.trim_end_matches('\\'));
            if !code.ends_with('\\') {
                break;
            }
        }
        text
    };
    list.split(',')
        .map(|name| {
            let name: String = name
                .trim_start()
                .chars()
                .take_while(|character| is_name_character(*character) || *character == '.')
                .collect();
            parts(&name)
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// The package a relative import of `level` dots starts from.
fn package_above(file: &Path, level: usize) -> Option<Vec<String>> {
    let directory = file.ancestors().nth(level).filter(|_| level > 0)?;
    Some(dotted(directory))
}

fn parts(name: &str) -> Vec<String> {
    name.split('.')
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn dotted(path: &Path) -> Vec<String> {
    path.iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect()
}

/// The text before and after each whole word `word`.
fn words<'t>(text: &'t str, word: &'t str) -> impl Iterator<Item = (&'t str, &'t str)> {
    text.match_indices(word)
        .map(move |(start, _)| (&text[..start], &text[start + word.len()..]))
        .filter(|(before, after)| {
            !before.ends_with(is_name_character) && !after.starts_with(is_name_character)
        })
}

/// The modules of one example folder by the last part of their name.
pub(super) struct ModuleIndex<'a> {
    /// Parts of the folder's own path, which no import tail includes.
    above: usize,
    modules: BTreeMap<String, Vec<(Vec<String>, &'a Path)>>,
    files: Vec<&'a Path>,
}

impl<'a> ModuleIndex<'a> {
    pub(super) fn new(folder: &Path, files: &[&'a Path]) -> Self {
        let mut modules: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for file in files {
            let mut name = dotted(&file.with_extension(""));
            if name.last().is_some_and(|last| last == "__init__") {
                name.pop();
            }
            if let Some(last) = name.last() {
                modules
                    .entry(last.clone())
                    .or_default()
                    .push((name.clone(), *file));
            }
        }
        Self {
            above: folder.iter().count(),
            modules,
            files: files.to_vec(),
        }
    }

    /// The files that `import` may run: the module it names, under any tail of
    /// its path below the folder, and all of a package on the way.
    pub(super) fn reached(&self, import: &Import) -> Vec<&'a Path> {
        let mut reached = Vec::new();
        for length in 1..=import.name.len() {
            let name = &import.name[..length];
            let Some(modules) = name.last().and_then(|last| self.modules.get(last)) else {
                continue;
            };
            for (module, file) in modules {
                let by_tail = module.len() >= self.above + length && module.ends_with(name);
                let by_path = import.package.as_ref().is_some_and(|package| {
                    module.len() == package.len() + length
                        && module.starts_with(package)
                        && module.ends_with(name)
                });
                if by_tail || by_path {
                    reached.push(*file);
                    if file.ends_with("__init__.py") {
                        self.below(file.parent(), &mut reached);
                    }
                }
            }
        }
        if import.goes_on {
            for file in &self.files {
                let package = file.ancestors().skip(1).find(|directory| {
                    let directory = dotted(directory);
                    directory.len() >= self.above + import.name.len()
                        && directory.ends_with(&import.name)
                });
                reached.extend(package.map(|_| *file));
            }
        }
        reached
    }

    fn below(&self, directory: Option<&Path>, reached: &mut Vec<&'a Path>) {
        if let Some(directory) = directory {
            reached.extend(
                self.files
                    .iter()
                    .copied()
                    .filter(|file| file.starts_with(directory)),
            );
        }
    }
}
