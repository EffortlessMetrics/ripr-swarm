//! Text-file doctests pytest collects through `--doctest-glob` (#17649).
//!
//! `addopts = "--doctest-glob=docs/*.rst"` makes pytest run the `>>>`
//! examples of matching text files. A changed function whose only test is
//! such an example otherwise has no test for the relation index to read and
//! reads `no_static_path`, asking for a test that already exists.
//!
//! The examples of one text file share a namespace (`>>> from pkg.core import
//! double` binds `double` for every later example), so they are not evaluated
//! here. An example that calls a function the changed module defines, after a
//! plain `>>> from <module> import <name>` line in the same file, is kept as
//! an opaque comparison, the reading a docstring example the evaluator cannot
//! run already gets (#13869): it reaches the function, earns no credit and
//! asks for no repair.
//!
//! The configuration must collect the files ([`PytestSection::doctest_globs`])
//! and a `conftest.py` above a file must not reshape its collection. The walk
//! skips the directories pytest does not recurse into and stops at fixed
//! bounds; a file past a bound is not read (it reads as before).

use super::{
    Example, PytestSection, conftests_allow_collection, defined_names, dotted_module_path,
    pytest_section, undecided_example_test,
};
use crate::analysis::language::python::PythonTest;
use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::path_glob::segment_glob_matches;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

mod watch_inputs;
pub(crate) use watch_inputs::PythonDoctestInputs;

/// The most directory entries the walk visits.
const MAX_WALK_ENTRIES: usize = 4096;

/// The most text files read for one analysis.
const MAX_TEXT_FILES: usize = 32;

/// The most bytes read from one text file.
const MAX_TEXT_BYTES: u64 = 256 * 1024;

/// The most examples kept for one changed module.
const MAX_EXAMPLES: usize = 64;

/// A run-local snapshot of text files admitted by pytest collection. Diff
/// analysis can visit several changed modules; the bounded directory walk,
/// conftest checks, and file reads apply once to that workspace snapshot.
#[derive(Default)]
pub(in crate::analysis::language::python) struct GlobDoctests {
    files: Vec<(PathBuf, String)>,
}

impl GlobDoctests {
    pub(in crate::analysis::language::python) fn collect(root: &Path) -> Self {
        let Some(section) = pytest_section(root) else {
            return Self::default();
        };
        let globs = readable_globs(&section);
        if globs.is_empty() {
            return Self::default();
        }
        let files = text_files(root, &globs, &section)
            .into_iter()
            .filter_map(|file| {
                let text = read_text(&root.join(&file))?;
                (!refuses_examples(&file, &text)).then_some((file, text))
            })
            .collect();
        Self { files }
    }

    pub(in crate::analysis::language::python) fn tests_for(
        &self,
        file: &Path,
        new_source: &str,
    ) -> Vec<PythonTest> {
        if self.files.is_empty() {
            return Vec::new();
        }
        let Some(import_module) = dotted_module_path(file) else {
            return Vec::new();
        };
        let Ok(Mod::Module(module)) = parse_module_result(file, new_source) else {
            return Vec::new();
        };
        let defined = defined_names(&module.body, new_source);
        let functions: Vec<String> = module
            .body
            .iter()
            .filter_map(|statement| match statement {
                Stmt::FunctionDef(function) => Some(function.name.to_string()),
                _ => None,
            })
            .filter(|name| defined.contains(name))
            .collect();
        if functions.is_empty() {
            return Vec::new();
        }
        let mut tests = Vec::new();
        for (text_file, text) in &self.files {
            for (name, example) in file_examples(text, &import_module, &functions) {
                if tests.len() >= MAX_EXAMPLES {
                    return tests;
                }
                tests.extend(undecided_example_test(
                    text_file,
                    &import_module,
                    &name,
                    &example,
                ));
            }
        }
        tests
    }
}

/// pytest functions that raise an outcome pytest's doctest runner re-raises,
/// ending the text file's doctest before its later prompts run.
const STOPS_DOCTEST: [&str; 3] = ["skip", "importorskip", "xfail"];

/// An example that skips the doctest or obtains a dynamic fixture can change
/// which calls run. Inspect only executable prompts, including continuations.
/// Prose, output, comments and strings mentioning these APIs are not calls.
fn refuses_examples(file: &Path, text: &str) -> bool {
    if text.contains("doctest:") || text.contains('\\') {
        return true;
    }
    if !text.contains("skip") && !text.contains("xfail") && !text.contains("getfixture") {
        return false;
    }
    let mut prompts = String::new();
    let mut in_example = false;
    for line in text.lines() {
        let line = line.trim_start();
        if let Some(code) = line.strip_prefix(">>> ") {
            in_example = true;
            prompts.push_str(code);
        } else if in_example && (line.trim_end() == "..." || line.starts_with("... ")) {
            // A bare `...` is doctest's blank line inside an example; the
            // example continues after it.
            prompts.push_str(line.strip_prefix("... ").unwrap_or(""));
        } else {
            in_example = false;
            continue;
        }
        prompts.push('\n');
    }
    let Ok(Mod::Module(module)) = parse_module_result(file, &prompts) else {
        return true;
    };
    let mut pytest_names = BTreeSet::from(["pytest".to_string()]);
    let mut skip_names = BTreeSet::new();
    visit_statements(&module.body, &mut |statement| match statement {
        Stmt::Import(import) => {
            for alias in &import.names {
                if alias.name.as_str() == "pytest" {
                    pytest_names.insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                }
            }
        }
        Stmt::ImportFrom(import)
            if import
                .module
                .as_ref()
                .is_some_and(|name| name.as_str() == "pytest") =>
        {
            for alias in &import.names {
                match alias.name.as_str() {
                    name if STOPS_DOCTEST.contains(&name) => {
                        skip_names.insert(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                    }
                    "*" => {
                        skip_names.extend(STOPS_DOCTEST.map(String::from));
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    });
    let mut refused = false;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        refused |= match expr {
            Expr::Name(name) => {
                name.id.as_str() == "getfixture" || skip_names.contains(name.id.as_str())
            }
            Expr::Attribute(attr) if STOPS_DOCTEST.contains(&attr.attr.as_str()) => {
                matches!(attr.value.as_ref(), Expr::Name(name) if pytest_names.contains(name.id.as_str()))
            }
            _ => false,
        };
    });
    refused
}

fn readable_globs(section: &PytestSection) -> Vec<String> {
    let globs = section.doctest_globs();
    if globs.iter().all(|glob| readable_glob(glob)) {
        globs
    } else {
        Vec::new()
    }
}

fn matches_collection(section: &PytestSection, globs: &[String], relative: &Path) -> bool {
    section.under_testpaths(relative)
        && relative_text(relative)
            .is_some_and(|path| globs.iter().any(|glob| glob_matches(glob, &path)))
}

/// A glob this reader matches like pytest's `fnmatch_ex`: `*` and `?` only.
/// A character class or an absolute pattern is not read.
fn readable_glob(glob: &str) -> bool {
    !glob.is_empty() && !glob.contains(['[', ']', '\\']) && !glob.starts_with('/')
}

/// Whether pytest's `fnmatch_ex(glob, path)` holds for root-relative `path`:
/// a pattern without a `/` matches the file name; one with a `/` matches the
/// end of the path, with `*` crossing directories.
fn glob_matches(glob: &str, path: &str) -> bool {
    match glob.contains('/') {
        false => path
            .rsplit('/')
            .next()
            .is_some_and(|name| segment_glob_matches(glob, name)),
        true => segment_glob_matches(&format!("*/{glob}"), &format!("/{path}")),
    }
}

/// The root-relative text files the globs match that pytest collects, in path
/// order, bounded.
fn text_files(root: &Path, globs: &[String], section: &PytestSection) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![PathBuf::new()];
    let mut visited = 0usize;
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&directory)) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            visited += 1;
            if visited > MAX_WALK_ENTRIES {
                return Vec::new();
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let relative = directory.join(&name);
            if kind.is_dir() {
                if !skipped_directory(&name) {
                    pending.push(relative);
                }
                continue;
            }
            if !kind.is_file() || name.ends_with(".py") {
                continue;
            }
            if matches_collection(section, globs, &relative)
                && conftests_allow_collection(root, &relative)
            {
                found.push(relative);
                if found.len() > MAX_TEXT_FILES {
                    return Vec::new();
                }
            }
        }
    }
    found.sort();
    found
}

/// The directories pytest's default `norecursedirs` skips.
fn skipped_directory(name: &str) -> bool {
    name.starts_with('.')
        || name.ends_with(".egg")
        || matches!(
            name,
            "_darcs"
                | "build"
                | "CVS"
                | "dist"
                | "node_modules"
                | "venv"
                | "{arch}"
                | "__pycache__"
        )
}

fn relative_text(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        parts.push(part.to_str()?);
    }
    Some(parts.join("/"))
}

fn read_text(path: &Path) -> Option<String> {
    use std::io::Read;
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_TEXT_BYTES {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_TEXT_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_TEXT_BYTES).then_some(text)
}

/// The examples of one text file that call one of `functions` by a name a
/// plain `from <import_module> import ...` line earlier in the file bound,
/// with the function each one calls. An import that renames (`as`), uses
/// parentheses or a star, or a later rebinding of the name stops the name
/// from being read; a `# doctest:` directive or a backslash anywhere in the
/// file stops the whole file, as in the docstring reader.
fn file_examples(text: &str, import_module: &str, functions: &[String]) -> Vec<(String, Example)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut bound: Vec<String> = Vec::new();
    let mut examples = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(source) = line.trim_start().strip_prefix(">>> ") else {
            continue;
        };
        let source = source.trim_end();
        if let Some(names) = plain_import(source, import_module) {
            for name in names {
                if functions.contains(&name) && !bound.contains(&name) {
                    bound.push(name);
                }
            }
            continue;
        }
        // Any other statement that names a bound function may rebind it.
        if (source.contains('=') && !source.contains("=="))
            || source.starts_with("import ")
            || source.starts_with("from ")
            || source.starts_with("def ")
            || source.starts_with("del ")
        {
            bound.retain(|name| !mentions(source, name));
            continue;
        }
        let Some(expected) = lines.get(index + 1).map(|next| next.trim()) else {
            continue;
        };
        if expected.is_empty() || expected.starts_with(">>>") || expected.starts_with("...") {
            continue;
        }
        let example = Example {
            line: index + 1,
            call: source.to_string(),
            expected: expected.to_string(),
        };
        if let Some(name) = bound.iter().find(|name| example.calls(name)) {
            examples.push((name.clone(), example));
        }
    }
    examples
}

/// The names of `from <import_module> import a, b` with no rename,
/// parentheses or star.
fn plain_import(source: &str, import_module: &str) -> Option<Vec<String>> {
    let rest = source.strip_prefix("from ")?;
    let (module, names) = rest.split_once(" import ")?;
    if module.trim() != import_module || names.contains(['(', ')', '*', ';']) {
        return None;
    }
    let mut out = Vec::new();
    for name in names.split(',') {
        let name = name.trim();
        if name.is_empty()
            || name.contains(' ')
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            return None;
        }
        out.push(name.to_string());
    }
    Some(out)
}

fn mentions(source: &str, name: &str) -> bool {
    crate::analysis::language::python::module_constants::mentions_identifier(source, name)
}

#[cfg(test)]
mod tests;
