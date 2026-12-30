//! Whether every way a test can reach a function is one that shows no test
//! checks what the function raises (#22006), and whether nothing uses a new
//! function at all (#21206).
//!
//! The answer is "no check" only for code this module reads completely.
//! Starting from the function, each definition that names it must do so in a
//! plain call that nothing around it can catch, and then its own name is
//! followed the same way. A reference that is anything else (a value handed to
//! a helper, a decorator, a table, a dunder method, a string) may lead to a
//! test that names nothing on the way, so a check may exist.

use super::super::module_constants::{
    mentions_identifier, visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::super::source_facts::parse_module_result;
use super::super::source_utils::{
    SourceText, is_test_file, line_for_range_end, line_for_range_start,
};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// How many names that lead to the function are followed before the search for
/// an existing check gives up.
const MAX_LEADING_NAMES: usize = 200;

/// How many directory entries are looked at for a Python file nobody read.
const MAX_ENTRIES: usize = 50_000;

/// The function whose raise changed.
pub(in super::super) struct Target<'a> {
    pub(in super::super) file: &'a Path,
    pub(in super::super) name: &'a str,
    /// The first line of its `def`.
    pub(in super::super) line: usize,
}

/// Whether some test may already check that a call of `owner` raises.
pub(super) fn exception_check_may_exist(
    owner: &Target<'_>,
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    unnamed: &UnnamedUses,
) -> bool {
    let Some(unread) = unnamed.unread_files(root, sources) else {
        return true;
    };
    if is_hook(owner.name) {
        return true;
    }
    let mut leading: BTreeSet<String> = BTreeSet::from([owner.name.to_string()]);
    let mut frontier = vec![owner.name.to_string()];
    let mut modules: BTreeMap<&Path, Option<Module<'_>>> = BTreeMap::new();
    let mut called: BTreeSet<String> = BTreeSet::new();
    let mut needs_a_call: BTreeSet<String> = BTreeSet::new();
    let mut files: BTreeSet<&Path> = BTreeSet::from([owner.file]);
    while let Some(name) = frontier.pop() {
        if leading.len() > MAX_LEADING_NAMES {
            return true;
        }
        for (file, source) in sources {
            if !mentions_identifier(source, &name) {
                continue;
            }
            let Some(module) = modules
                .entry(file.as_path())
                .or_insert_with(|| Module::parse(file, source))
            else {
                return true;
            };
            let Some(leads) = module.leads_from(&name, owner, sources) else {
                return true;
            };
            // A file that only exports the name hands it on just as well.
            if !module.test_file {
                files.insert(file.as_path());
            }
            for lead in leads {
                if lead.name != name {
                    called.insert(name.clone());
                }
                if !lead.run_by_pytest {
                    needs_a_call.insert(lead.name.clone());
                }
                if !module.test_file && is_hook(&lead.name) {
                    return true;
                }
                if leading.insert(lead.name.clone()) {
                    frontier.push(lead.name);
                }
            }
        }
    }
    // Nothing ripr reads calls it, yet it calls the function: a plugin hook
    // (`pytest_configure`, `includeme`), or an entry point from outside.
    if !needs_a_call.is_subset(&called) {
        return true;
    }
    // A template or a table handed the whole module can call any function in it.
    let module_names: BTreeSet<&str> = files
        .iter()
        .flat_map(|file| file.iter().chain(file.file_stem()))
        .filter_map(|name| name.to_str())
        .collect();
    for (file, source) in sources {
        if !module_names
            .iter()
            .any(|name| mentions_identifier(source, name))
        {
            continue;
        }
        let read = modules
            .entry(file.as_path())
            .or_insert_with(|| Module::parse(file, source));
        if read
            .as_ref()
            .is_none_or(|module| module.hands_over_a_module(&module_names))
        {
            return true;
        }
    }
    // Pytest may still run what the analysis left out, so it may not name the
    // function.
    unread.iter().any(|file| {
        crate::bounded_input::read_repository_file_bytes(file).map_or(true, |bytes| {
            mentions_identifier(&String::from_utf8_lossy(&bytes), owner.name)
        })
    })
}

/// Whether nothing in the workspace uses `owner`, a function that no test calls
/// (#21206): the Python code names it only where it is defined and where a
/// module exports it, no test file names it, and no other file that a program
/// or a test runner reads does. The function ends on line `end`.
pub(in super::super) fn nothing_uses(
    owner: &Target<'_>,
    end: usize,
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    unnamed: &UnnamedUses,
) -> bool {
    // Tests outside `--root` could use the function, so it is the top of the
    // repository.
    root.join(".git").exists()
        // mypy calls a function of this name.
        && owner.name != "plugin"
        && !builds_a_name_like(owner.name, sources)
        && !sources.values().any(|source| looks_functions_up(source))
        && !unnamed.text_names(owner, end, sources)
        && !sources.iter().any(|(file, source)| {
            is_test_source(file)
                && (names(source, owner.name)
                    || source.contains(owner.name)
                        && unescaped(source).is_some_and(|text| names(&text, owner.name)))
        })
        && sources
            .iter()
            .filter(|(_, source)| mentions_identifier(source, owner.name))
            .all(|(file, source)| {
                !is_test_source(file)
                    && Module::parse(file, source)
                        .and_then(|module| module.leads_from(owner.name, owner, sources))
                        .is_some_and(|leads| leads.is_empty())
            })
        && !exception_check_may_exist(owner, root, sources, unnamed)
        && unnamed.other_files(root).is_some_and(|texts| {
            // `python_functions` makes pytest collect functions of any name.
            !texts.iter().any(|text| {
                names(text, owner.name) || text.contains("python_functions")
            })
        })
}

/// The marks of code that a test tool can run from documentation: a doctest, a
/// Markdown fence or a reStructuredText directive.
pub(in super::super) fn holds_code(text: &str) -> bool {
    [">>>", "```", "~~~", "::"]
        .iter()
        .any(|mark| text.contains(mark))
}

/// Whether a text names the function, also as a command line spells it
/// (`python -m fire shop.core pct-of`).
fn names(text: &str, name: &str) -> bool {
    mentions_identifier(text, name)
        || name.contains('_') && mentions_identifier(text, &name.replace('_', "-"))
}

/// The text without the escapes that glue their letter to a name
/// (`"\npct_of(1, 4)"`), or `None` when it has none.
fn unescaped(text: &str) -> Option<String> {
    text.contains('\\').then(|| {
        ["\\n", "\\t", "\\r"]
            .iter()
            .fold(text.to_string(), |text, escape| text.replace(escape, " "))
    })
}

/// Whether the code finds functions in a way that need not name them, besides
/// those [`changes_how_tests_run`] knows.
fn looks_functions_up(source: &str) -> bool {
    [
        "locals",
        "getmembers_static",
        "_getframe",
        "locate",
        "run_path",
        "run_module",
        "import_string",
        "load_object",
    ]
    .iter()
    .any(|word| arguments_of(source, word).next().is_some())
        // `patch.dict(sys.modules, ..)` replaces a module and finds nothing.
        || source
            .replace("patch.dict(sys.modules", "")
            .contains("sys.modules")
}

/// Whether some code holds the start of the name as a text of its own, as a
/// table of commands does (`f"do_{command}"`, `name.startswith("cmd_")`).
fn builds_a_name_like(name: &str, sources: &HashMap<PathBuf, String>) -> bool {
    let starts: Vec<&str> = name
        .match_indices('_')
        .filter_map(|(at, _)| name.get(..=at))
        .filter(|start| start.len() > 1)
        .collect();
    sources.values().any(|source| {
        starts.iter().any(|start| {
            source.match_indices(start).any(|(at, _)| {
                let before = source.get(..at).and_then(|text| text.chars().next_back());
                let after = source
                    .get(at + start.len()..)
                    .and_then(|text| text.chars().next());
                matches!(before, Some('"' | '\'' | '.' | ':'))
                    && matches!(after, Some('"' | '\'' | '{' | '%' | '*'))
            })
        })
    })
}

/// A name that a tool calls by convention, without a mention in the workspace.
fn is_hook(name: &str) -> bool {
    name.starts_with("pytest_") || matches!(name, "includeme" | "setup" | "load_ipython_extension")
}

/// What the workspace says about uses that no name shows. It is the same for
/// every function, so a run reads it once.
#[derive(Default)]
pub(in super::super) struct UnnamedUses {
    unread: OnceCell<Option<Vec<PathBuf>>>,
    texts: OnceCell<Texts>,
    others: OnceCell<Option<Vec<String>>>,
}

/// The texts the Python code holds, each with its file and first line, and
/// the files that could not be parsed.
#[derive(Default)]
struct Texts {
    texts: Vec<(PathBuf, usize, String)>,
    unparsed: Vec<PathBuf>,
}

impl UnnamedUses {
    /// Whether a text other than the one on `line` of `file` may read as
    /// `shows` wants. The code can spell it in another way than the raise: in
    /// two literals, one an f-string or a comment between them, or with an
    /// escape.
    pub(super) fn another_text(
        &self,
        sources: &HashMap<PathBuf, String>,
        (file, line): (&Path, usize),
        message: &str,
        shows: impl Fn(&str) -> bool,
    ) -> bool {
        let read = self.texts.get_or_init(|| Texts::read(sources));
        let longest_word = message
            .split(|ch: char| !ch.is_alphanumeric())
            .max_by_key(|word| word.len())
            .unwrap_or_default();
        read.texts
            .iter()
            .any(|(at, start, text)| (at != file || *start != line) && shows(text))
            || read.unparsed.iter().any(|file| {
                sources
                    .get(file)
                    .is_none_or(|source| source.contains(longest_word))
            })
    }

    /// Whether a text of the Python code names `owner`: the documentation of a
    /// module may hold an example that a test runs. The function's own texts,
    /// up to line `end`, and an entry of `__all__` do not count.
    fn text_names(
        &self,
        owner: &Target<'_>,
        end: usize,
        sources: &HashMap<PathBuf, String>,
    ) -> bool {
        let read = self.texts.get_or_init(|| Texts::read(sources));
        read.texts.iter().any(|(file, line, text)| {
            !(file == owner.file && (owner.line..=end).contains(line))
                && (text != owner.name || is_test_source(file))
                && names(text, owner.name)
        })
    }

    /// What the files that are not Python say, or `None` when they are too
    /// large to read or one cannot be read.
    fn other_files(&self, root: &Path) -> Option<&[String]> {
        self.others.get_or_init(|| other_texts(root)).as_deref()
    }

    /// The Python files that were not analyzed, or `None` when a use may exist
    /// that names no function.
    fn unread_files(&self, root: &Path, sources: &HashMap<PathBuf, String>) -> Option<&[PathBuf]> {
        self.unread
            .get_or_init(|| {
                let unnamed = sources
                    .iter()
                    .any(|(file, source)| changes_how_tests_run(file, source));
                if unnamed {
                    return None;
                }
                unread_python(root, sources)
            })
            .as_deref()
    }
}

impl Texts {
    fn read(sources: &HashMap<PathBuf, String>) -> Self {
        let mut read = Self::default();
        for (file, source) in sources {
            let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
                read.unparsed.push(file.clone());
                continue;
            };
            let lines = SourceText::new(source);
            visit_exprs_in_statements(&module.body, &mut |expr| {
                if let Some(text) = text_of(expr) {
                    let line = line_for_range_start(&lines, expr.range());
                    read.texts.push((file.clone(), line, text));
                }
            });
        }
        read
    }
}

/// The text `expr` spells, with nothing where an f-string or a sum puts a
/// value.
fn text_of(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text) => Some(text.clone()),
            _ => None,
        },
        Expr::JoinedStr(joined) => Some(joined.values.iter().filter_map(text_of).collect()),
        Expr::BinOp(sum) if matches!(sum.op, ast::Operator::Add) => {
            match (text_of(&sum.left), text_of(&sum.right)) {
                (Some(left), Some(right)) => Some(left + &right),
                (left, right) => left.or(right),
            }
        }
        _ => None,
    }
}

/// Whether the file finds functions by a name it computes, or can change how a
/// test ends without naming what the test calls.
fn changes_how_tests_run(file: &Path, source: &str) -> bool {
    is_test_source(file) && (source.contains("xfail") || source.contains("add_marker"))
        || source.contains("pytest_runtest_")
        || source.contains("pytest_pyfunc_call")
        || mentions_identifier(source, "__dict__")
        || mentions_identifier(source, "__getattribute__")
        || [
            "globals",
            "vars",
            "dir",
            "eval",
            "exec",
            "getmembers",
            "attrgetter",
            "methodcaller",
            "resolve_name",
            "entry_points",
            "__import__",
            "Fire",
        ]
        .iter()
        .any(|word| arguments_of(source, word).next().is_some())
        // `getattr(value, "name")` writes the name, so the search sees it.
        || arguments_of(source, "getattr").any(|rest| {
            !rest.split_once(',').is_some_and(|(value, name)| {
                !value.contains(['(', '[', '{', '"', '\'']) && is_one_literal(name)
            })
        })
        || arguments_of(source, "import_module").any(|rest| !is_one_literal(rest))
}

/// Whether the first argument in `arguments` is one plain string.
fn is_one_literal(arguments: &str) -> bool {
    let arguments = arguments.trim_start();
    arguments
        .chars()
        .next()
        .filter(|quote| matches!(quote, '"' | '\''))
        .and_then(|quote| arguments.get(1..)?.split_once(quote))
        .is_some_and(|(_, rest)| rest.trim_start().starts_with([',', ')']))
}

/// What follows `word(` at each place the whole word stands before a bracket.
fn arguments_of<'a>(source: &'a str, word: &'a str) -> impl Iterator<Item = &'a str> {
    source.match_indices(word).filter_map(move |(at, _)| {
        let before = source.get(..at)?.chars().next_back();
        if before.is_some_and(|ch| ch == '_' || ch.is_alphanumeric()) {
            return None;
        }
        source
            .get(at + word.len()..)?
            .trim_start()
            .strip_prefix('(')
    })
}

/// The Python files the analysis left out (generated, vendored, ignored or
/// excluded by configuration), or `None` when one of them is a test or a
/// script a test could start by its path.
fn unread_python(root: &Path, sources: &HashMap<PathBuf, String>) -> Option<Vec<PathBuf>> {
    let mut unread = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    let mut seen = 0;
    while let Some(directory) = directories.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return None;
        };
        for entry in entries {
            seen += 1;
            let Ok(entry) = entry else {
                return None;
            };
            let Ok(kind) = entry.file_type() else {
                return None;
            };
            if seen > MAX_ENTRIES {
                return None;
            }
            let path = entry.path();
            if kind.is_dir() {
                let directory_name = entry.file_name();
                let directory_name = directory_name.to_string_lossy();
                let installed = directory_name.starts_with('.')
                    || matches!(
                        directory_name.as_ref(),
                        "node_modules" | "site-packages" | "__pycache__"
                    )
                    || path.join("pyvenv.cfg").exists();
                if !installed {
                    directories.push(path);
                }
                continue;
            }
            // A linked directory may hold tests under another path.
            if kind.is_symlink() && path.is_dir() {
                return None;
            }
            if matches!(path.extension(), Some(extension) if extension != "py") {
                continue;
            }
            // Only a file of this checkout is opened: a link may lead out of
            // it, and a pipe never ends.
            if !kind.is_file() && !(kind.is_symlink() && links_to_a_file_in(root, &path)) {
                return None;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            match path.extension() {
                None if starts_python(&path) => return None,
                Some(extension) if extension == "py" => {}
                _ => continue,
            }
            if sources.contains_key(&relative) {
                continue;
            }
            if is_test_source(&relative) {
                return None;
            }
            unread.push(path);
        }
    }
    Some(unread)
}

/// The most bytes read of files that are not Python.
const MAX_OTHER_BYTES: u64 = 16 * 1024 * 1024;

/// The files in which something other than Python code can name a function to
/// call: settings (a console script), templates, notebooks, test tables and
/// scripts. Prose outside the tests counts only when it holds code. A
/// report that ripr wrote does not count, wherever it was saved.
fn other_texts(root: &Path) -> Option<Vec<String>> {
    let mut texts = Vec::new();
    let mut left = MAX_OTHER_BYTES;
    let mut directories = vec![root.to_path_buf()];
    let mut seen = 0;
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory).ok()? {
            seen += 1;
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            if seen > MAX_ENTRIES {
                return None;
            }
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !holds_no_source(&directory, &path, &name) {
                    directories.push(path);
                }
                continue;
            }
            let extension = path
                .extension()
                .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
            // A test may read its cases from a text file beside it.
            let prose = matches!(extension.as_deref(), Some("md" | "rst" | "txt"))
                && !path.strip_prefix(root).unwrap_or(&path).iter().any(|part| {
                    let part = part.to_string_lossy();
                    part.contains("test") || matches!(part.as_ref(), "fixtures" | "data" | "cases")
                });
            if extension.as_deref().is_some_and(names_no_call) {
                continue;
            }
            // As for Python: a link may lead out of the checkout.
            if !kind.is_file() && !(kind.is_symlink() && links_to_a_file_in(root, &path)) {
                return None;
            }
            left = left.checked_sub(std::fs::metadata(&path).ok()?.len())?;
            let bytes = crate::bounded_input::read_repository_file_bytes(&path).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            if (!prose || holds_code(&text)) && !text.contains("\"canonical_gap_id\"") {
                if let Some(unescaped) = unescaped(&text) {
                    texts.push(unescaped);
                }
                texts.push(text.into_owned());
            }
        }
    }
    Some(texts)
}

/// Whether a directory holds installed packages, caches, or what ripr wrote
/// itself: its reports name every changed function.
fn holds_no_source(parent: &Path, directory: &Path, name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".ripr"
            | "htmlcov"
            | ".tox"
            | ".nox"
            | "node_modules"
            | "site-packages"
            | "__pycache__"
    ) || name.ends_with("_cache")
        || name.ends_with(".egg-info")
        || name == "ripr" && parent.file_name().is_some_and(|parent| parent == "target")
        || directory.join("pyvenv.cfg").exists()
}

/// Whether files with this extension hold no name of a function to call:
/// Python is read elsewhere, and a stub, translation or image calls nothing.
fn names_no_call(extension: &str) -> bool {
    matches!(
        extension,
        "py" | "pyi"
            | "pyc"
            | "so"
            | "pyd"
            | "po"
            | "pot"
            | "mo"
            | "lock"
            | "log"
            | "css"
            | "map"
            | "whl"
            | "gz"
            | "zip"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "ico"
            | "pdf"
            | "woff"
            | "woff2"
            | "ttf"
    )
}

fn links_to_a_file_in(root: &Path, link: &Path) -> bool {
    match (root.canonicalize(), link.canonicalize()) {
        (Ok(root), Ok(target)) => target.starts_with(root) && target.is_file(),
        _ => false,
    }
}

/// Whether the file is a script that Python runs (`#!/usr/bin/env python3`).
fn starts_python(path: &Path) -> bool {
    use std::io::Read;
    let mut start = Vec::new();
    crate::bounded_input::open_repository_file(path)
        .and_then(|file| file.take(80).read_to_end(&mut start))
        .map_or(true, |_| {
            let line = String::from_utf8_lossy(&start);
            line.starts_with("#!") && (line.contains("python") || line.contains("uv run"))
        })
}

pub(super) fn is_test_source(file: &Path) -> bool {
    is_test_file(file) || file.ends_with("conftest.py")
}

fn names_exception_check(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "raise",
        "except",
        "xfail",
        "exit_code",
        "returncode",
        "error",
        "stderr",
        "fail",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

struct Module<'a> {
    file: PathBuf,
    body: Vec<Stmt>,
    source: &'a str,
    text: SourceText<'a>,
    test_file: bool,
}

/// Where a function is defined, as far as it decides who can call it.
struct Place<'a> {
    class: Option<&'a ast::StmtClassDef>,
}

/// A definition that passes the raise on to whatever calls it.
struct Lead {
    name: String,
    /// pytest calls a test, a fixture or a setup function by itself.
    run_by_pytest: bool,
}

impl<'a> Module<'a> {
    fn parse(file: &Path, source: &'a str) -> Option<Self> {
        let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
            return None;
        };
        Some(Self {
            file: file.to_path_buf(),
            body: module.body,
            source,
            text: SourceText::new(source),
            test_file: is_test_source(file),
        })
    }

    /// The names under which this file's definitions pass a raise of `name`
    /// on, or `None` when a use of `name` here cannot be read completely.
    fn leads_from(
        &self,
        name: &str,
        owner: &Target<'_>,
        sources: &HashMap<PathBuf, String>,
    ) -> Option<Vec<Lead>> {
        let mut leads = Vec::new();
        for stmt in &self.body {
            if !self.mentions(stmt, name) {
                continue;
            }
            match stmt {
                Stmt::ClassDef(class) => {
                    let header: usize = class
                        .bases
                        .iter()
                        .chain(class.keywords.iter().map(|keyword| &keyword.value))
                        .chain(&class.decorator_list)
                        .map(|expr| self.mention_count(expr, name))
                        .sum();
                    if header > 0 || class.name.as_str() == name {
                        return None;
                    }
                    for member in &class.body {
                        if self.mentions(member, name) {
                            leads.extend(self.member_lead(
                                member,
                                &Place { class: Some(class) },
                                name,
                                owner,
                                sources,
                            )?);
                        }
                    }
                }
                Stmt::Assign(assign)
                    if !self.test_file
                        && matches!(assign.targets.as_slice(),
                            [Expr::Name(target)] if target.id.as_str() == "__all__") => {}
                // Runs on import, so a raise there fails every test.
                Stmt::Assign(_) | Stmt::Assert(_) | Stmt::Expr(_) if self.test_file => {
                    self.every_use_is_a_call(stmt, name, sources)?;
                }
                _ => leads.extend(self.member_lead(
                    stmt,
                    &Place { class: None },
                    name,
                    owner,
                    sources,
                )?),
            }
        }
        Some(leads)
    }

    fn member_lead(
        &self,
        stmt: &Stmt,
        place: &Place<'_>,
        name: &str,
        owner: &Target<'_>,
        sources: &HashMap<PathBuf, String>,
    ) -> Option<Option<Lead>> {
        let Stmt::FunctionDef(function) = stmt else {
            let read = is_docstring(stmt)
                || self.only_imports(stmt, name)
                    && self.uses(stmt, name) == imported(stmt, name)
                    && (name != owner.name || imports_from(stmt, owner));
            return read.then_some(None);
        };
        let own_name = function.name.as_str();
        if self.file == owner.file
            && owner.name == name
            && own_name == name
            && line_for_range_start(&self.text, function.range) == owner.line
        {
            // The function itself: it may not call itself, nor show the raise
            // in a doctest. Its other examples show returned values.
            let text = self.lines(stmt);
            let examples = match function.body.first() {
                Some(first @ Stmt::Expr(shown))
                    if matches!(shown.value.as_ref(), Expr::Constant(_)) =>
                {
                    self.uses(first, name)
                }
                _ => 0,
            };
            return (count(&text, name) == 1 + examples
                && !text.contains("Traceback")
                && needs_an_argument(function))
            .then_some(None);
        }
        // Another function of the same name that does not use it. A second one
        // in production may be the one the package exports.
        if own_name == name && self.uses(stmt, name) == 1 {
            let rival = name == owner.name && !self.test_file && place.class.is_none();
            return (!rival).then_some(None);
        }
        let dunder = own_name.starts_with("__");
        let decorated = if self.test_file {
            !function.decorator_list.iter().all(pytest_decorator)
        } else {
            !function.decorator_list.is_empty()
        };
        // A library may call a method that nothing in the workspace names
        // (`csv.writer(value)` calls `value.write`), and a base class may call
        // one it declares under another name. pytest calls those of a test
        // class.
        let called_unseen = place.class.is_some_and(|class| {
            let bases = |name| class.bases.iter().all(|base| refers_to(base, name));
            !self.test_file
                || !class.decorator_list.iter().all(pytest_decorator)
                || !class.keywords.is_empty()
                || !(class.name.starts_with("Test") && bases("object")
                    || !class.bases.is_empty() && bases("TestCase"))
        });
        // A console script calls such a function without a name in Python.
        let entry = !self.test_file && place.class.is_none() && !needs_an_argument(function);
        if dunder
            || entry
            || decorated
            || called_unseen
            || self.test_file && names_exception_check(&self.lines(stmt))
        {
            return None;
        }
        self.every_use_is_a_call(stmt, name, sources)?;
        let by_name = ["test", "setup", "setUp", "teardown", "tearDown"]
            .iter()
            .any(|prefix| own_name.starts_with(prefix));
        let fixture = function.decorator_list.iter().any(|decorator| {
            let named = match decorator {
                Expr::Call(call) => call.func.as_ref(),
                other => other,
            };
            refers_to(named, "fixture")
        });
        Some(Some(Lead {
            name: own_name.to_string(),
            run_by_pytest: self.test_file && (by_name || fixture),
        }))
    }

    /// Whether the file uses one of these modules, imported under a name of its
    /// own, in another way than to read an attribute or to patch one.
    fn hands_over_a_module(&self, modules: &BTreeSet<&str>) -> bool {
        let mut bound: BTreeSet<String> = BTreeSet::new();
        visit_statements(&self.body, &mut |stmt| {
            let names = match stmt {
                Stmt::Import(import) => &import.names,
                Stmt::ImportFrom(import) => &import.names,
                _ => return,
            };
            for alias in names {
                let path = alias.name.as_str();
                let (whole, first) = (path.rsplit('.').next(), path.split('.').next());
                let (module, name) = match &alias.asname {
                    Some(asname) => (whole, Some(asname.as_str())),
                    None => (first, first),
                };
                if module.is_some_and(|module| modules.contains(module)) {
                    bound.extend(name.map(str::to_string));
                }
            }
        });
        if bound.is_empty() {
            return false;
        }
        // `import pkg.m` reads the module as `pkg.m`.
        fn is_module(expr: &Expr, bound: &BTreeSet<String>, modules: &BTreeSet<&str>) -> bool {
            match expr {
                Expr::Name(name) => bound.contains(name.id.as_str()),
                Expr::Attribute(attribute) => {
                    modules.contains(attribute.attr.as_str())
                        && is_module(&attribute.value, bound, modules)
                }
                _ => false,
            }
        }
        let is_bound = |expr: &Expr| is_module(expr, &bound, modules);
        let (mut all, mut read) = (0, 0);
        visit_exprs_in_statements(&self.body, &mut |expr| {
            all += usize::from(is_bound(expr));
            read += match expr {
                Expr::Attribute(attribute) => usize::from(is_bound(&attribute.value)),
                Expr::Call(call) => {
                    let patches = [
                        "setattr", "delattr", "getattr", "hasattr", "reload", "object",
                    ]
                    .iter()
                    .any(|name| refers_to(&call.func, name));
                    usize::from(is_bound(&call.func))
                        + usize::from(patches && call.args.first().is_some_and(is_bound))
                }
                _ => 0,
            };
        });
        all > read
    }

    /// `Some` when every mention of `name` in `stmt` is a plain call that
    /// nothing in `stmt` can catch, an import under the same name, or prose.
    fn every_use_is_a_call(
        &self,
        stmt: &Stmt,
        name: &str,
        sources: &HashMap<PathBuf, String>,
    ) -> Option<()> {
        let body = std::slice::from_ref(stmt);
        let mut calls = 0;
        let mut lazy = false;
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Call(call) if refers_to(&call.func, name) => calls += 1,
            Expr::Lambda(lambda) => {
                walk_expr(&lambda.body, &mut |inner| lazy |= refers_to(inner, name));
            }
            Expr::Yield(_) | Expr::YieldFrom(_) | Expr::Await(_) | Expr::GeneratorExp(_) => {
                lazy = true;
            }
            _ => {}
        });
        let mut other = 0;
        visit_statements(body, &mut |inner| {
            let enclosed = matches!(
                inner,
                Stmt::Try(_) | Stmt::TryStar(_) | Stmt::With(_) | Stmt::AsyncWith(_)
            ) || !std::ptr::eq(inner, stmt)
                && matches!(
                    inner,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                );
            lazy |= enclosed && self.mentions(inner, name);
            if self.only_imports(inner, name) && !matches!(inner, Stmt::If(_)) {
                other += imported(inner, name);
            }
            // `benchmark(area, 2, 3)` of pytest-benchmark: a raise fails it.
            if self.test_file
                && let Stmt::Expr(statement) = inner
                && let Expr::Call(call) = statement.value.as_ref()
                && matches!(call.func.as_ref(), Expr::Name(run) if run.id.as_str() == "benchmark")
                && plugin_benchmark(stmt, sources)
            {
                other += call
                    .args
                    .iter()
                    .filter(|argument| refers_to(argument, name))
                    .count();
            }
        });
        if let Stmt::FunctionDef(function) = stmt {
            other += self.docstring_mentions(&function.body, name);
        }
        (!lazy && self.uses(stmt, name) == calls + other).then_some(())
    }

    /// An import that keeps the name, also under `if TYPE_CHECKING:`.
    fn only_imports(&self, stmt: &Stmt, name: &str) -> bool {
        let keeps = |names: &[ast::Alias]| {
            names.iter().all(|alias| {
                alias.asname.as_ref().is_none_or(|given| {
                    given == &alias.name
                        || !mentions_identifier(&alias.name, name) && given.as_str() != name
                })
            })
        };
        match stmt {
            Stmt::Import(import) => keeps(&import.names),
            Stmt::ImportFrom(import) => keeps(&import.names),
            Stmt::If(node) => {
                node.orelse.is_empty()
                    && self.mention_count(&node.test, name) == 0
                    && node.body.iter().all(|inner| {
                        matches!(inner, Stmt::Import(_) | Stmt::ImportFrom(_))
                            && self.only_imports(inner, name)
                    })
            }
            _ => false,
        }
    }

    /// Mentions of `name` in a docstring that holds no example.
    fn docstring_mentions(&self, body: &[Stmt], name: &str) -> usize {
        match body.first() {
            Some(first) if is_docstring(first) => count(&self.lines(first), name),
            _ => 0,
        }
    }

    /// The mentions of `name` in a definition or statement.
    fn uses(&self, stmt: &Stmt, name: &str) -> usize {
        count(&self.lines(stmt), name)
    }

    fn mentions(&self, stmt: &Stmt, name: &str) -> bool {
        self.uses(stmt, name) > 0
    }

    fn mention_count(&self, expr: &Expr, name: &str) -> usize {
        let start = line_for_range_start(&self.text, expr.range());
        let end = line_for_range_end(&self.text, expr.range());
        count(&self.line_range(start, end), name)
    }

    fn lines(&self, stmt: &Stmt) -> String {
        let decorators = match stmt {
            Stmt::FunctionDef(function) => function.decorator_list.as_slice(),
            Stmt::AsyncFunctionDef(function) => function.decorator_list.as_slice(),
            Stmt::ClassDef(class) => class.decorator_list.as_slice(),
            _ => &[],
        };
        let start = decorators
            .iter()
            .map(|decorator| line_for_range_start(&self.text, decorator.range()))
            .chain([line_for_range_start(&self.text, stmt.range())])
            .min()
            .unwrap_or_default();
        self.line_range(start, line_for_range_end(&self.text, stmt.range()))
    }

    fn line_range(&self, start: usize, end: usize) -> String {
        self.source
            .lines()
            .skip(start.saturating_sub(1))
            .take((end + 1).saturating_sub(start))
            .map(|line| format!("{}\n", without_comment(line)))
            .collect()
    }
}

/// The line up to a `#` that starts a comment. A line whose comment could be
/// code after a string that closes there is kept whole.
fn without_comment(line: &str) -> &str {
    line.split_once('#')
        .filter(|(code, comment)| {
            code.matches('"').count() % 2 == 0
                && code.matches('\'').count() % 2 == 0
                && !comment.contains(['"', '\'', '('])
        })
        .map_or(line, |(code, _)| code)
}

/// The mentions of `name` that are what an import takes.
fn imported(stmt: &Stmt, name: &str) -> usize {
    let named = |names: &[ast::Alias]| {
        names
            .iter()
            .map(|alias| {
                count(&alias.name, name)
                    + alias.asname.as_ref().map_or(0, |given| count(given, name))
            })
            .sum::<usize>()
    };
    match stmt {
        Stmt::Import(import) => named(&import.names),
        Stmt::ImportFrom(import) => {
            named(&import.names) + import.module.as_ref().map_or(0, |path| count(path, name))
        }
        Stmt::If(node) => node.body.iter().map(|inner| imported(inner, name)).sum(),
        _ => 0,
    }
}

/// Whether a call must give the function something.
fn needs_an_argument(function: &ast::StmtFunctionDef) -> bool {
    let args = &function.args;
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .any(|arg| arg.default.is_none())
}

/// Whether an import that takes the function names its module or a package
/// around it, so it is not another function of that name.
fn imports_from(stmt: &Stmt, owner: &Target<'_>) -> bool {
    match stmt {
        Stmt::ImportFrom(import) => {
            !import
                .names
                .iter()
                .any(|alias| alias.name.as_str() == owner.name)
                || import.module.as_ref().is_none_or(|module| {
                    let last = module.rsplit('.').next().unwrap_or_default();
                    owner
                        .file
                        .with_extension("")
                        .components()
                        .any(|part| part.as_os_str() == last)
                })
        }
        Stmt::If(node) => node.body.iter().all(|inner| imports_from(inner, owner)),
        _ => true,
    }
}

/// Whether `benchmark` in the test is the fixture of the plugin: a parameter
/// that nothing in the workspace defines, renames or parametrizes.
fn plugin_benchmark(test: &Stmt, sources: &HashMap<PathBuf, String>) -> bool {
    let Stmt::FunctionDef(function) = test else {
        return false;
    };
    function
        .args
        .args
        .iter()
        .any(|arg| arg.def.arg.as_str() == "benchmark")
        && !sources.values().any(|source| {
            [
                "def benchmark(",
                "\"benchmark\"",
                "'benchmark'",
                "benchmark =",
            ]
            .iter()
            .any(|binding| source.contains(binding))
        })
}

fn count(text: &str, name: &str) -> usize {
    text.split(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
        .filter(|word| *word == name)
        .count()
}

fn refers_to(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Name(found) => found.id.as_str() == name,
        Expr::Attribute(found) => found.attr.as_str() == name,
        _ => false,
    }
}

/// A string on its own that is no doctest.
fn is_docstring(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(text) if matches!(text.value.as_ref(),
        Expr::Constant(constant) if matches!(&constant.value, Constant::Str(text) if !text.contains(">>>"))))
}

/// `@pytest.fixture` or `@pytest.mark.<name>`, called or not.
fn pytest_decorator(decorator: &Expr) -> bool {
    let named = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let Expr::Attribute(outer) = named else {
        return false;
    };
    match outer.value.as_ref() {
        Expr::Name(module) => module.id.as_str() == "pytest" && outer.attr.as_str() == "fixture",
        Expr::Attribute(mark) => {
            mark.attr.as_str() == "mark"
                && matches!(mark.value.as_ref(), Expr::Name(module) if module.id.as_str() == "pytest")
        }
        _ => false,
    }
}
