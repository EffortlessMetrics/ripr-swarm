//! Whether any test can read what the owner prints (#17962).
//!
//! `effect_alignment::test_may_read_effect` finds a test that captures output
//! by a known name (`capsys`, `redirect_stdout`, `sys.stdout`). A test can
//! also capture it through a class of its own (`with Tape() as tape:`), hand
//! the owner an object that does, or call another function of the owner's
//! module that prints the same text. A test is known not to read the output
//! only when every name it uses, in its body and in the same-file helpers it
//! calls, is one of:
//!
//! - its own local or argument, which then holds a value of the others;
//! - a builtin, `pytest`, `unittest`, `asyncio` or a standard module of
//!   `stream_write::QUIET_MODULES`;
//! - a definition of the owner's module that captures nothing
//!   (`stream_write::Definitions`);
//! - a scalar constant of the test file.
//!
//! Every other name, a class of the test file included, reads as a possible
//! capture and keeps the credit of a print under a loop or a branch. A print
//! that runs on every call never had that credit (`result_cannot_read_effect`),
//! so there an unknown name alone is no capture: something has to show one
//! (`Reader::shows_capture`).

use super::effect_alignment::{
    ChangedEffect, NON_CAPTURING_FIXTURES, spells_capture, test_may_read_effect,
};
use super::module_constants::{
    mentions_identifier, visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, import_source_module_matches_owner,
    owner_import_modules_for,
};
use super::result_unread_store::{callers_of, dotted, setup_may_read};
use super::sink_alignment::parse_test_function_scope;
use super::stream_write::{
    Definitions, QUIET_BUILTINS, QUIET_MODULES, is_builtin_class, root_name,
};
use super::{PythonImport, PythonOwner, PythonTest};
use rustpython_parser::ast::{ExceptHandler, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Whether none of the tests that may run the changed line reads what it
/// prints. `strict` is for a print under a loop or a branch: no setup code may
/// run around the tests, and no test file that names the module, itself or
/// through a file it imports, may read any output.
/// Otherwise a test that calls the owner and captures output by a known name
/// is left to the per-test gate, and any other test counts as a reader only
/// when something shows that it captures output.
pub(super) fn no_test_reads_output(
    source: &str,
    owner: &PythonOwner,
    related: &[PythonRelatedCandidate<'_>],
    tests: &[PythonTest],
    strict: bool,
) -> bool {
    let related: HashSet<*const PythonTest> = related
        .iter()
        // A test related by file or test name alone runs the owner only when
        // it names it.
        .filter(|candidate| {
            !matches!(
                candidate.relation,
                PythonRelationKind::SameStem | PythonRelationKind::TestNameSimilarity
            )
        })
        .map(|candidate| std::ptr::from_ref(candidate.test))
        .collect();
    let callers = callers_of(source, owner);
    let mut definitions = None;
    tests.iter().all(|test| {
        let names = |name: &str| {
            mentions_identifier(&test.body_text, name)
                || test
                    .replacing_helpers
                    .iter()
                    .any(|helper| mentions_identifier(helper, name))
        };
        let names_owner = names(&owner.name);
        let runs_owner = related.contains(&std::ptr::from_ref(test))
            || (names_owner || callers.iter().any(|caller| names(caller)))
                && uses_owner_module(test, owner);
        let reads_by_name = [ChangedEffect::Stdout, ChangedEffect::Stderr]
            .iter()
            .any(|effect| test_may_read_effect(effect, test, owner));
        if strict {
            // The test file may name the module in a constant, a fixture or an
            // imported helper, and may run it as a script.
            if test
                .constant_rebinding
                .reads_output_of
                .contains(&owner.file)
            {
                return false;
            }
            if reads_by_name || reads_output(&test.body_text) {
                return !(runs_owner
                    || names(module_word(&owner.file))
                    || uses_owner_module(test, owner));
            }
        }
        if !runs_owner {
            return true;
        }
        let captures_by_name = strict || names_owner || spells_capture(test);
        if reads_by_name && captures_by_name && (strict || !drops_capture(test)) {
            return names_owner;
        }
        let definitions = definitions.get_or_insert_with(|| Definitions::of(source));
        let reader = Reader {
            test,
            owner,
            definitions,
            strict,
        };
        if strict {
            !setup_may_read(test, owner) && reader.cannot_capture()
        } else {
            reader.cannot_capture() || !reader.shows_capture()
        }
    })
}

/// Words of code that reads what other code of its process prints.
const CAPTURE_WORDS: [&str; 13] = [
    "capsys",
    "capfd",
    "readouterr",
    "stdout",
    "stderr",
    "redirect_",
    "getvalue",
    "StringIO",
    "BytesIO",
    "dup2",
    "builtins",
    "doctest",
    "CliRunner",
];

/// Words in the name of an object, or of its module, that captures output.
const OUTPUT_WORDS: [&str; 8] = [
    "captur", "console", "output", "print", "stderr", "stdio", "stdout", "tape",
];

fn speaks_of_output(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    OUTPUT_WORDS.iter().any(|word| name.contains(word))
}

/// Words of code that runs another process.
const PROCESS_WORDS: [&str; 8] = [
    "check_output",
    "getoutput",
    "popen",
    "subprocess",
    "system(",
    "pexpect",
    "pytester",
    "testdir",
];

fn reads_output(text: &str) -> bool {
    captures_output(text) || PROCESS_WORDS.iter().any(|word| text.contains(word))
}

fn captures_output(text: &str) -> bool {
    CAPTURE_WORDS.iter().any(|word| text.contains(word))
}

/// Whether code runs a program by a name it spells as text.
fn runs_a_program(text: &str) -> bool {
    text.contains("runpy") || PROCESS_WORDS.iter().any(|word| text.contains(word))
}

/// The name a module is imported or run by: the file stem, or the directory
/// of an `__init__.py` or `__main__.py`.
fn module_word(file: &Path) -> &str {
    fn name(path: &Path) -> Option<&str> {
        path.file_stem().and_then(|stem| stem.to_str())
    }
    match name(file) {
        Some("__init__" | "__main__") => file.parent().and_then(name),
        stem => stem,
    }
    .unwrap_or_default()
}

/// Record on each test the changed files whose printed output its file may
/// read. The file may when it reads output, or a test helper it imports does,
/// and when it names the changed module, or a workspace file it imports does.
/// A file that starts a program names it as text: `-m pkg` runs a module of the
/// package, so any package around the changed file counts as its name, and a
/// workspace script it spells is read like an import.
/// Imports are followed one step. The names are compared as words, so a module
/// with a common name keeps the credit it had.
pub(super) fn mark_output_reads(
    tests: &mut [PythonTest],
    sources: &HashMap<PathBuf, String>,
    is_changed: impl Fn(&Path) -> bool,
) {
    let printing: Vec<&Path> = sources
        .iter()
        .filter(|(file, source)| source.contains("print") && is_changed(file))
        .map(|(file, _)| file.as_path())
        .collect();
    if printing.is_empty() || tests.is_empty() {
        return;
    }
    let mut by_word: HashMap<&str, Vec<&Path>> = HashMap::new();
    for file in sources.keys() {
        by_word.entry(module_word(file)).or_default().push(file);
    }
    let changed_words: HashSet<&str> = printing.iter().map(|file| module_word(file)).collect();
    let is_package = |directory: &Path| {
        ["__init__.py", "__main__.py"]
            .iter()
            .any(|file| sources.contains_key(&directory.join(file)))
    };
    // The packages around each changed file, by their own names.
    let packages: HashMap<&Path, Vec<&str>> = printing
        .iter()
        .map(|file| {
            let around = file.ancestors().skip(1).filter(|dir| is_package(dir));
            let names = around.filter_map(|dir| dir.file_name()?.to_str());
            (*file, names.collect())
        })
        .collect();
    // The changed modules one file names, read once per file.
    let mut named_by_file: HashMap<&Path, HashSet<&str>> = HashMap::new();
    type Reads = (Arc<Vec<PathBuf>>, Arc<Vec<PathBuf>>);
    let mut quiet_by_file: HashMap<PathBuf, Arc<Vec<String>>> = HashMap::new();
    let mut import_reads = ImportReads::new(sources);
    let mut by_test_file: HashMap<PathBuf, Reads> = HashMap::new();
    for test in tests {
        // Only a `with` object asks for these names.
        if test.body_text.contains("with ") {
            let quiet = quiet_by_file
                .entry(test.file.clone())
                .or_insert_with(|| Arc::new(quiet_imports(test, &mut import_reads, &by_word)));
            test.constant_rebinding.quiet_imports = Arc::clone(quiet);
        }
        let (reads, helpers) = by_test_file.entry(test.file.clone()).or_insert_with(|| {
            let Some((file, source)) = sources.get_key_value(&test.file) else {
                return Reads::default();
            };
            let mut near: HashSet<&Path> = import_reads
                .words_of(file, source)
                .iter()
                .filter_map(|word| by_word.get(word))
                .flatten()
                .copied()
                .collect();
            near.extend(file.ancestors().skip(1).filter_map(|directory| {
                sources
                    .get_key_value(&directory.join("conftest.py"))
                    .map(|(conftest, _)| conftest.as_path())
            }));
            // A helper beside the tests may read output for them; a module of
            // the program that prints does not.
            let helpers: Vec<(&Path, &String)> = near
                .iter()
                .filter(|other| {
                    !printing.contains(*other)
                        && (super::is_test_file(other) || other.parent() == file.parent())
                })
                .filter_map(|other| Some((*other, sources.get(*other)?)))
                .filter(|(_, text)| reads_output(text))
                .collect();
            if !reads_output(source) && helpers.is_empty() {
                return Reads::default();
            }
            near.insert(file);
            let mut programs: HashSet<String> = HashSet::new();
            for text in helpers.iter().map(|(_, text)| *text).chain([source]) {
                if runs_a_program(text) {
                    programs.extend(program_words(text));
                }
            }
            near.extend(
                programs
                    .iter()
                    .filter_map(|word| by_word.get(word.as_str()))
                    .flatten(),
            );
            let mut named: HashSet<&str> = HashSet::new();
            for other in near {
                named.extend(
                    named_by_file
                        .entry(other)
                        .or_insert_with(|| {
                            sources
                                .get(other)
                                .into_iter()
                                .flat_map(|text| words(text))
                                .filter(|word| changed_words.contains(word))
                                .collect()
                        })
                        .iter()
                        .copied(),
                );
            }
            let runs = |changed: &Path| {
                packages
                    .get(changed)
                    .is_some_and(|names| names.iter().any(|name| programs.contains(*name)))
            };
            let reads = printing
                .iter()
                .filter(|changed| named.contains(module_word(changed)) || runs(changed))
                .map(|changed| changed.to_path_buf())
                .collect();
            let capturing = helpers
                .iter()
                .filter(|(_, text)| captures_output(text))
                .map(|(helper, _)| helper.to_path_buf())
                .collect();
            (Arc::new(reads), Arc::new(capturing))
        });
        test.constant_rebinding.reads_output_of = Arc::clone(reads);
        test.constant_rebinding.capturing_helpers = Arc::clone(helpers);
    }
}

/// What the workspace files import and capture, each read once for a run
/// (#20592). The files of one directory import each other, so without this the
/// answer for each of them scanned the whole directory again.
struct ImportReads<'a> {
    sources: &'a HashMap<PathBuf, String>,
    words: HashMap<&'a Path, Rc<HashSet<&'a str>>>,
    captures: HashMap<&'a Path, bool>,
    quiet: HashMap<&'a Path, bool>,
    /// The names a file defines at its top level.
    defined: HashMap<&'a Path, HashSet<&'a str>>,
}

impl<'a> ImportReads<'a> {
    fn new(sources: &'a HashMap<PathBuf, String>) -> Self {
        Self {
            sources,
            words: HashMap::new(),
            captures: HashMap::new(),
            quiet: HashMap::new(),
            defined: HashMap::new(),
        }
    }

    /// Whether a top-level `def`, `async def` or `class` of `file` is called
    /// `name`. A module word such as `utils` names many files, and every
    /// import of every test file asks, so the lines are read once per file.
    fn defines(&mut self, file: &'a Path, name: &str) -> bool {
        let sources = self.sources;
        self.defined
            .entry(file)
            .or_insert_with(|| {
                #[cfg(test)]
                DEFINITION_READS.with(|count| count.set(count.get() + 1));
                let lines = sources.get(file).into_iter().flat_map(|text| text.lines());
                lines
                    .filter_map(|line| {
                        ["def ", "async def ", "class "]
                            .iter()
                            .find_map(|keyword| line.strip_prefix(keyword))
                            .and_then(|rest| words(rest).next())
                    })
                    .collect()
            })
            .contains(name)
    }

    /// [`imported_words`] of `file`, whose text is `source`.
    fn words_of(&mut self, file: &'a Path, source: &'a str) -> Rc<HashSet<&'a str>> {
        Rc::clone(
            self.words
                .entry(file)
                .or_insert_with(|| Rc::new(imported_words(source))),
        )
    }

    /// Whether `file` was read and captures no output, itself or through the
    /// files it imports from its own directory or from test files.
    fn is_quiet(&mut self, file: &'a Path, by_word: &HashMap<&str, Vec<&'a Path>>) -> bool {
        if let Some(&quiet) = self.quiet.get(file) {
            return quiet;
        }
        let quiet = self.reaches_no_capture(file, by_word);
        self.quiet.insert(file, quiet);
        quiet
    }

    fn reaches_no_capture(
        &mut self,
        file: &'a Path,
        by_word: &HashMap<&str, Vec<&'a Path>>,
    ) -> bool {
        let beside = file.parent();
        let mut seen = HashSet::from([file]);
        let mut open = vec![file];
        while let Some(file) = open.pop() {
            let Some(source) = self.sources.get(file) else {
                return false;
            };
            if *self
                .captures
                .entry(file)
                .or_insert_with(|| captures_output(source))
            {
                return false;
            }
            for word in self.words_of(file, source).iter() {
                for &other in by_word.get(word).into_iter().flatten() {
                    if (super::is_test_file(other) || other.parent() == beside)
                        && seen.insert(other)
                    {
                        open.push(other);
                    }
                }
            }
        }
        true
    }
}

/// The names `test`'s file imports from a workspace file that defines them and
/// captures no output, itself or through the test helpers it imports. Every
/// file the import may mean has to agree.
fn quiet_imports<'a>(
    test: &PythonTest,
    reads: &mut ImportReads<'a>,
    by_word: &HashMap<&str, Vec<&'a Path>>,
) -> Vec<String> {
    let named = |module: &str| {
        by_word
            .get(module.rsplit('.').next().unwrap_or_default())
            .map_or(&[][..], Vec::as_slice)
    };
    test.imports
        .iter()
        .filter(|import| {
            let mut files: Vec<&'a Path> = named(&import.source_module)
                .iter()
                .copied()
                .filter(|file| reads.defines(file, &import.imported))
                .collect();
            if files.is_empty() {
                // `import tests.helpers` or `from tests import helpers`.
                files.extend(named(&import.imported));
            }
            !files.is_empty() && files.into_iter().all(|file| reads.is_quiet(file, by_word))
        })
        .filter_map(|import| import.alias.split('.').next().map(ToString::to_string))
        .collect()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
}

/// The words a file may name a program by: those outside its import
/// statements, and `my_tool` for a command spelled `my-tool`.
fn program_words(source: &str) -> HashSet<String> {
    let mut found = HashSet::new();
    for line in source.lines() {
        let code = line.trim_start();
        if code.starts_with("import ") || code.starts_with("from ") {
            continue;
        }
        found.extend(words(line).map(ToString::to_string));
        if line.contains('-') {
            found.extend(words(&line.replace('-', "_")).map(ToString::to_string));
        }
    }
    found
}

#[cfg(test)]
thread_local! {
    /// How often this thread read the imports of a file.
    static IMPORT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How often this thread read the lines of a file for the names it defines.
    static DEFINITION_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The words of a file's import statements, and of its `import_module` and
/// `__import__` calls.
fn imported_words(source: &str) -> HashSet<&str> {
    #[cfg(test)]
    IMPORT_READS.with(|count| count.set(count.get() + 1));
    let mut found = HashSet::new();
    let mut open = false;
    for line in source.lines() {
        let code = line.trim_start();
        let imports = code.starts_with("import ") || code.starts_with("from ");
        if open || imports || line.contains("import_module") || line.contains("__import__") {
            found.extend(words(line));
        }
        open = (open || imports && line.contains('(')) && !line.contains(')');
    }
    found
}

/// Whether the test's file is the owner's or imports from it.
fn uses_owner_module(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.file == owner.file
        || test.imports.iter().any(|import| {
            import_source_module_matches_owner(import, owner, &test.file)
                || is_owner_module(import, owner, test)
        })
}

/// `import tool` or `from pkg import tool` of the owner's module.
fn is_owner_module(import: &PythonImport, owner: &PythonOwner, test: &PythonTest) -> bool {
    let module = if import.source_module.is_empty() {
        import.imported.clone()
    } else {
        format!("{}.{}", import.source_module, import.imported)
    };
    owner_import_modules_for(owner, &test.file).contains(&module)
}

/// The pytest fixtures that hand captured output to the test asking for them.
const CAPTURE_FIXTURES: [&str; 4] = ["capsys", "capsysbinary", "capfd", "capfdbinary"];

/// Whether the test captures output only through a pytest fixture and never
/// looks at what it caught: `capsys` stays unused, or a plain
/// `capsys.readouterr()` drops the text.
fn drops_capture(test: &PythonTest) -> bool {
    let asked: Vec<&str> = test
        .fixtures
        .iter()
        .map(String::as_str)
        .filter(|fixture| CAPTURE_FIXTURES.contains(fixture))
        .collect();
    if asked.is_empty()
        || super::effect_alignment::replaces_print(test)
        || test.doctest_example
        || test
            .replacing_helpers
            .iter()
            .any(|text| captures_output(text))
        || test.decorators.iter().any(|name| captures_output(name))
    {
        return false;
    }
    let mut code = super::sink_alignment::blank_quoted_strings(&test.body_text);
    for word in CAPTURE_FIXTURES.iter().rev().chain(&["readouterr"]) {
        code = code.replace(word, "");
    }
    if captures_output(&code) {
        return false;
    }
    let Some((_, body)) = parse_test_function_scope(&test.body_text) else {
        return false;
    };
    let mut dropped: Vec<TextRange> = Vec::new();
    let mut drop_call = |call: &Expr, name: &str| {
        if let Expr::Call(call) = call
            && let Expr::Attribute(method) = call.func.as_ref()
            && method.attr.as_str() == name
        {
            dropped.push(method.value.range());
        }
    };
    visit_statements(&body, &mut |statement| match statement {
        Stmt::Expr(statement) => drop_call(&statement.value, "readouterr"),
        // `_ = capsys.readouterr()`; reading `_` afterwards is read below.
        Stmt::Assign(statement)
            if statement
                .targets
                .iter()
                .all(|target| matches!(target, Expr::Name(name) if name.id.as_str() == "_")) =>
        {
            drop_call(&statement.value, "readouterr");
        }
        // `with capsys.disabled():` turns the capture off.
        Stmt::With(statement) => {
            for item in &statement.items {
                if item.optional_vars.is_none() {
                    drop_call(&item.context_expr, "disabled");
                }
            }
        }
        _ => {}
    });
    let mut read = false;
    visit_exprs_in_statements(&body, &mut |expr| {
        if let Expr::Name(name) = expr {
            read |= asked.contains(&name.id.as_str()) && !dropped.contains(&name.range())
                || name.id.as_str() == "_" && name.ctx.is_load();
        }
    });
    !read
}

/// What a body names that may capture output.
struct Unknown {
    names: Vec<String>,
    /// The body holds code the scan does not follow.
    opaque: bool,
}

struct Reader<'a> {
    test: &'a PythonTest,
    owner: &'a PythonOwner,
    definitions: &'a Definitions,
    /// The owner's own class must be known not to capture output as well.
    strict: bool,
}

impl Reader<'_> {
    fn cannot_capture(&self) -> bool {
        let test = self.test;
        // Read as a possible capture like a name the scan cannot follow.
        let opaque = |text: &str| {
            ["getfixturevalue", "usefixtures", "popen", "subprocess"]
                .iter()
                .any(|word| text.contains(word))
        };
        !opaque(&test.body_text)
            && test.fixtures.iter().all(|fixture| {
                NON_CAPTURING_FIXTURES.contains(&fixture.as_str())
                    || test.takes_parametrize_value(fixture)
            })
            && test.decorators.iter().all(|decorator| {
                let root = decorator
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .next()
                    .unwrap_or_default();
                !opaque(decorator) && self.names_no_capture(root)
            })
            && std::iter::once(&test.body_text)
                .chain(&test.replacing_helpers)
                .all(|text| !opaque(text) && self.body_cannot_capture(text))
    }

    fn body_cannot_capture(&self, text: &str) -> bool {
        parse_test_function_scope(text).is_some_and(|(arguments, body)| {
            let unknown = self.unknown_names(arguments, &body);
            !unknown.opaque && unknown.names.is_empty()
        })
    }

    /// Whether something shows that the test captures output, rather than
    /// using a name this scan does not know: the test or a same-file helper
    /// spells a capture, an unknown name comes from a file that does, or the
    /// test reads an unknown `with` object after the block opened.
    fn shows_capture(&self) -> bool {
        let test = self.test;
        let texts = || std::iter::once(&test.body_text).chain(&test.replacing_helpers);
        let drops = drops_capture(test);
        !drops && texts().any(|text| captures_output(text))
            || test.fixtures.iter().any(|fixture| {
                !NON_CAPTURING_FIXTURES.contains(&fixture.as_str())
                    && !(drops && CAPTURE_FIXTURES.contains(&fixture.as_str()))
                    && !test.takes_parametrize_value(fixture)
                    && (self.helper_captures("conftest") || self.comes_from_a_capture(fixture))
            })
            || test.decorators.iter().any(|decorator| {
                let root = words(decorator).next().unwrap_or_default();
                !self.names_no_capture(root) && self.comes_from_a_capture(root)
            })
            || texts().any(|text| {
                parse_test_function_scope(text).is_some_and(|(arguments, body)| {
                    let names = self.unknown_names(arguments, &body).names;
                    if names.iter().any(|name| self.comes_from_a_capture(name)) {
                        return true;
                    }
                    let unread: Vec<String> = names
                        .into_iter()
                        .filter(|name| !self.file_is_read(name) && self.may_be_a_capture(name))
                        .collect();
                    reads_unknown_context(&body, &unread, &self.owner.name)
                })
            })
    }

    /// Whether the workspace file that defines an unknown name is read, so
    /// that its own words say whether it captures output
    /// ([`Self::comes_from_a_capture`]).
    fn file_is_read(&self, name: &str) -> bool {
        let rebinding = &self.test.constant_rebinding;
        rebinding.quiet_imports.iter().any(|quiet| quiet == name)
            || self
                .test
                .module_classes
                .iter()
                .any(|class| class.name == name)
                && rebinding.capturing_helpers.is_empty()
    }

    /// Whether a name whose maker's file is not in the workspace may be an
    /// object that captures output. An import from the standard library or an
    /// installed package is one only when it, or its module, speaks of output:
    /// `testfixtures.OutputCapture` is, `sqlite3.connect` is not. Any other
    /// name may be.
    fn may_be_a_capture(&self, name: &str) -> bool {
        let mut imports = self
            .test
            .imports
            .iter()
            .filter(|import| import.alias.split('.').next() == Some(name))
            .peekable();
        imports.peek().is_none()
            || imports.any(|import| {
                [&import.source_module, &import.imported, &import.alias]
                    .iter()
                    .any(|text| speaks_of_output(text))
            })
    }

    /// Whether the file that gives the test an unknown name captures output:
    /// the helper it is imported from, else the test file outside its tests.
    fn comes_from_a_capture(&self, name: &str) -> bool {
        let mut imports = self
            .test
            .imports
            .iter()
            .filter(|import| import.alias.split('.').next() == Some(name))
            .peekable();
        if imports.peek().is_some() {
            return imports.any(|import| {
                self.helper_captures(&import.source_module)
                    || self.helper_captures(&import.imported)
            });
        }
        self.test
            .constant_rebinding
            .outside_test_names
            .as_ref()
            .is_some_and(|names| names.iter().any(|name| captures_output(name)))
            || self
                .test
                .imports
                .iter()
                .any(|import| import.imported == "*" && self.helper_captures(&import.source_module))
    }

    /// Whether the test helper a dotted `module` path ends in captures output.
    fn helper_captures(&self, module: &str) -> bool {
        let word = module.rsplit('.').next().unwrap_or_default();
        self.test
            .constant_rebinding
            .capturing_helpers
            .iter()
            .any(|helper| module_word(helper) == word)
    }

    /// The names of a test or helper body that are not known to capture
    /// nothing.
    fn unknown_names(&self, arguments: Vec<String>, body: &[Stmt]) -> Unknown {
        let mut bound = arguments;
        // `import app.tool` is written `app.tool.check(...)`.
        let modules: Vec<&str> = self
            .test
            .imports
            .iter()
            .filter(|import| is_owner_module(import, self.owner, self.test))
            .map(|import| import.alias.as_str())
            .collect();
        let mut named: Vec<(TextRange, String)> = Vec::new();
        let mut through_module: Vec<TextRange> = Vec::new();
        let mut captures = false;
        visit_statements(body, &mut |statement| match statement {
            Stmt::Try(stmt) => {
                for handler in &stmt.handlers {
                    let ExceptHandler::ExceptHandler(handler) = handler;
                    bound.extend(handler.name.iter().map(ToString::to_string));
                }
            }
            // A nested scope, a pattern or a changed binding is not followed.
            Stmt::FunctionDef(_)
            | Stmt::AsyncFunctionDef(_)
            | Stmt::ClassDef(_)
            | Stmt::Match(_)
            | Stmt::Global(_) => captures = true,
            _ => {}
        });
        let mut state = false;
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(name) if name.ctx.is_store() => bound.push(name.id.to_string()),
            Expr::Name(name) => named.push((name.range(), name.id.to_string())),
            Expr::Lambda(lambda) => {
                let arguments = &lambda.args;
                bound.extend(
                    arguments
                        .posonlyargs
                        .iter()
                        .chain(&arguments.args)
                        .chain(&arguments.kwonlyargs)
                        .map(|argument| argument.def.arg.to_string()),
                );
            }
            Expr::Attribute(attribute) => {
                let name = attribute.attr.as_str();
                captures |= self.captures_as_attribute(name);
                if let Some(path) = dotted(&attribute.value) {
                    if path == "self" {
                        state |= !(name.starts_with("assert")
                            || matches!(name, "subTest" | "fail" | "skipTest")
                            || self.is_helper(name)
                            || name == self.owner.name);
                    } else if modules.contains(&path.as_str())
                        && let Some(root) = root_range(&attribute.value)
                        && self.definition_is_quiet(name)
                    {
                        through_module.push(root);
                    }
                }
            }
            _ => {}
        });
        let mut names: Vec<String> = named
            .into_iter()
            .filter(|(range, name)| {
                name != "self"
                    && !bound.contains(name)
                    && !through_module.contains(range)
                    && !self.names_no_capture(name)
            })
            .map(|(_, name)| name)
            .collect();
        // What setup code put on the test object.
        names.extend(state.then(|| "self".to_string()));
        Unknown {
            names,
            opaque: captures,
        }
    }

    /// A definition of the owner's module that may capture output, reached
    /// through any object.
    fn captures_as_attribute(&self, name: &str) -> bool {
        self.definitions.defined.contains(name) && !self.definition_is_quiet(name)
    }

    fn definition_is_quiet(&self, name: &str) -> bool {
        name == self.owner.name
            || !self.strict && name == self.owner.class_path
            || self.definitions.quiet.contains(name)
    }

    /// Whether the test calls a function or method of its own file by `name`;
    /// its text is read like the test's.
    fn is_helper(&self, name: &str) -> bool {
        self.test.replacing_helpers.iter().any(|helper| {
            helper
                .trim_start()
                .trim_start_matches("async ")
                .strip_prefix("def ")
                .and_then(|rest| rest.strip_prefix(name))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        })
    }

    /// Whether a name the test does not bind itself is known to capture
    /// nothing.
    fn names_no_capture(&self, name: &str) -> bool {
        let test = self.test;
        let rebinding = &test.constant_rebinding;
        let imports: Vec<&PythonImport> = test
            .imports
            .iter()
            .filter(|import| {
                import.alias == name
                    || import.source_module.is_empty()
                        && import.alias.split('.').next() == Some(name)
            })
            .collect();
        if !imports.is_empty() {
            return imports.iter().all(|import| self.import_is_quiet(import));
        }
        QUIET_BUILTINS.contains(&name)
            || is_builtin_class(name)
            || self.is_helper(name)
            || rebinding
                .module_constants
                .iter()
                .any(|constant| constant.name == name)
            // `from tool import *`, or a test beside the owner.
            || self.definition_is_quiet(name)
                && (test.file == self.owner.file
                    || test.imports.iter().any(|import| {
                        import.imported == "*"
                            && import_source_module_matches_owner(import, self.owner, &test.file)
                    }))
    }

    fn import_is_quiet(&self, import: &PythonImport) -> bool {
        let module = if import.source_module.is_empty() {
            &import.imported
        } else {
            &import.source_module
        };
        let root = module.split('.').next().unwrap_or_default();
        QUIET_MODULES.contains(&root)
            || matches!(
                root,
                "pytest" | "unittest" | "asyncio" | "types" | "warnings"
            )
            || self.definition_is_quiet(&import.imported)
                && import_source_module_matches_owner(import, self.owner, &self.test.file)
    }
}

/// Whether the body checks an object of a `with` statement whose maker is one
/// of the `unknown` names (`with Tape() as tape:` and `tape.text == ...`), or
/// a local (`with tape:`). An object only handed to the owner's own call is an
/// input, not a capture. A maker whose own file is read and captures nothing
/// (`with conn() as c:`) is not among the `unknown` names.
fn reads_unknown_context(body: &[Stmt], unknown: &[String], owner: &str) -> bool {
    let mut objects: HashSet<String> = HashSet::new();
    visit_statements(body, &mut |statement| {
        let items = match statement {
            Stmt::With(block) => &block.items,
            Stmt::AsyncWith(block) => &block.items,
            _ => return,
        };
        for item in items {
            let maker = match &item.context_expr {
                Expr::Call(call) => call.func.as_ref(),
                other => other,
            };
            let Some(root) = root_name(maker) else {
                continue;
            };
            let local = matches!(&item.context_expr, Expr::Name(_));
            if !local && !unknown.iter().any(|name| name == root) {
                continue;
            }
            match item.optional_vars.as_deref() {
                Some(Expr::Name(target)) => {
                    objects.insert(target.id.to_string());
                }
                _ if local => {
                    objects.insert(root.to_string());
                }
                _ => {}
            }
        }
    });
    if objects.is_empty() || unknown.is_empty() {
        return false;
    }
    let mut inputs: Vec<TextRange> = Vec::new();
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Call(call) = expr
            && match call.func.as_ref() {
                Expr::Name(name) => name.id.as_str() == owner,
                Expr::Attribute(attribute) => attribute.attr.as_str() == owner,
                _ => false,
            }
        {
            inputs.push(call.range());
        }
    });
    let mentions = |expr: &Expr, objects: &HashSet<String>| {
        let mut found = false;
        walk_expr(expr, &mut |inner| {
            found |= matches!(inner, Expr::Name(name) if objects.contains(name.id.as_str()))
                && !inputs.iter().any(|call| call.contains_range(inner.range()));
        });
        found
    };
    let mut read = false;
    visit_statements(body, &mut |statement| match statement {
        // `said = tape.text`, checked later.
        Stmt::Assign(assign) if mentions(&assign.value, &objects) => {
            for target in &assign.targets {
                if let Expr::Name(name) = target {
                    objects.insert(name.id.to_string());
                }
            }
        }
        Stmt::Assert(check) => read |= mentions(&check.test, &objects),
        // A same-file helper hands the text back.
        Stmt::Return(value) => {
            read |= value
                .value
                .as_ref()
                .is_some_and(|value| mentions(value, &objects));
        }
        Stmt::Expr(statement) => {
            if let Expr::Call(call) = statement.value.as_ref()
                && matches!(call.func.as_ref(), Expr::Attribute(method)
                    if method.attr.as_str().starts_with("assert"))
            {
                read |= mentions(&statement.value, &objects);
            }
        }
        _ => {}
    });
    read
}

/// The range of the name a dotted path starts from.
fn root_range(expr: &Expr) -> Option<TextRange> {
    root_name(expr)?;
    let mut node = expr;
    while let Expr::Attribute(attribute) = node {
        node = &attribute.value;
    }
    Some(node.range())
}

#[cfg(test)]
mod tests;
