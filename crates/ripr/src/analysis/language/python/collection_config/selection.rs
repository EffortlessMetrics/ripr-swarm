//! Deselection by `addopts` marker and keyword expressions and by a
//! `pytest_collection_modifyitems` hook (#17966).
//!
//! `addopts = -m "not slow"` deselects every test marked `slow` on the
//! project's default invocation, `-k` does the same by name, and the
//! `--runslow` recipe from the pytest documentation skips marked tests from a
//! conftest hook. A deselected test does not run, so its assertion is no
//! evidence about the changed behavior.
//!
//! The reading is three-valued. An expression is evaluated against what the
//! test file states: the marks on the test function, on its classes and in
//! `pytestmark`, and the names pytest matches `-k` against. A test the
//! expression rejects is deselected; one it selects keeps its reading; and
//! one whose answer depends on something this pass cannot read (a computed
//! `pytestmark`, a parametrize id, a directory name, a mark a conftest adds
//! at run time) is unevaluated, which withholds credit like any other
//! configuration form that is not understood.
//!
//! Limits: a mark applied through an imported alias counts only when the
//! decorator's last name is the mark name (`@slow`, `@marks.slow`); plugins
//! and hooks outside a `conftest.py` on the test's directory chain are not
//! read.

use super::super::{PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) const MARKER_EXPRESSION: &str = "pytest.collection(-m)";
pub(super) const KEYWORD_EXPRESSION: &str = "pytest.collection(-k)";
pub(super) const MODIFY_ITEMS: &str = "pytest.collection(pytest_collection_modifyitems)";

/// What an expression says about one test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Selected,
    Deselected,
    Unknown,
}

impl Verdict {
    fn not(self) -> Self {
        match self {
            Self::Selected => Self::Deselected,
            Self::Deselected => Self::Selected,
            Self::Unknown => Self::Unknown,
        }
    }

    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Deselected, _) | (_, Self::Deselected) => Self::Deselected,
            (Self::Selected, Self::Selected) => Self::Selected,
            _ => Self::Unknown,
        }
    }

    fn or(self, other: Self) -> Self {
        self.not().and(other.not()).not()
    }
}

/// A parsed `-m` / `-k` expression: names joined by `not`, `and`, `or` and
/// parentheses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Expression {
    Name(String),
    Not(Box<Expression>),
    And(Box<Expression>, Box<Expression>),
    Or(Box<Expression>, Box<Expression>),
}

impl Expression {
    /// None for a form this reader does not evaluate (`mark(arg=1)`, an
    /// unbalanced parenthesis, an empty expression).
    pub(super) fn parse(text: &str) -> Option<Self> {
        let tokens = tokens(text)?;
        let mut parser = Parser {
            tokens: &tokens,
            at: 0,
            depth: 0,
        };
        let expression = parser.or()?;
        (parser.at == tokens.len()).then_some(expression)
    }

    fn evaluate(&self, name: &mut impl FnMut(&str) -> Verdict) -> Verdict {
        match self {
            Self::Name(text) => name(text),
            Self::Not(inner) => inner.evaluate(name).not(),
            Self::And(left, right) => left.evaluate(name).and(right.evaluate(name)),
            Self::Or(left, right) => left.evaluate(name).or(right.evaluate(name)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    Word(String),
}

/// Deepest parenthesis or `not` nesting an expression may have.
const MAX_EXPRESSION_DEPTH: usize = 32;

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut found = Vec::new();
    let mut word = String::new();
    for ch in text.chars() {
        let in_word = ch.is_alphanumeric() || "_:+-.[]/".contains(ch);
        if in_word {
            word.push(ch);
            continue;
        }
        if !word.is_empty() {
            found.push(Token::Word(std::mem::take(&mut word)));
        }
        match ch {
            '(' => found.push(Token::Open),
            ')' => found.push(Token::Close),
            ch if ch.is_whitespace() => {}
            _ => return None,
        }
    }
    if !word.is_empty() {
        found.push(Token::Word(word));
    }
    Some(found)
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn word(&self) -> Option<&str> {
        match self.tokens.get(self.at) {
            Some(Token::Word(word)) => Some(word.as_str()),
            _ => None,
        }
    }

    fn or(&mut self) -> Option<Expression> {
        let mut left = self.and()?;
        while self.word() == Some("or") {
            self.at += 1;
            left = Expression::Or(Box::new(left), Box::new(self.and()?));
        }
        Some(left)
    }

    fn and(&mut self) -> Option<Expression> {
        let mut left = self.not()?;
        while self.word() == Some("and") {
            self.at += 1;
            left = Expression::And(Box::new(left), Box::new(self.not()?));
        }
        Some(left)
    }

    fn not(&mut self) -> Option<Expression> {
        self.depth += 1;
        if self.depth > MAX_EXPRESSION_DEPTH {
            return None;
        }
        let found = match self.tokens.get(self.at)? {
            Token::Word(word) if word == "not" => {
                self.at += 1;
                Some(Expression::Not(Box::new(self.not()?)))
            }
            Token::Open => {
                self.at += 1;
                let inner = self.or()?;
                if self.tokens.get(self.at) != Some(&Token::Close) {
                    return None;
                }
                self.at += 1;
                Some(inner)
            }
            Token::Word(word) if word != "and" && word != "or" => {
                let name = word.clone();
                self.at += 1;
                // `mark(arg=1)` is a call form this reader does not evaluate.
                if self.tokens.get(self.at) == Some(&Token::Open) {
                    return None;
                }
                Some(Expression::Name(name))
            }
            _ => None,
        };
        self.depth -= 1;
        found
    }
}

/// The marks one test file states, per test.
#[derive(Default)]
pub(super) struct FileMarks {
    /// Marks by the test's qualified name (`Class.test_name`).
    by_test: BTreeMap<String, TestMarks>,
    /// Marks a class carries, own and inherited, by qualified name, for the
    /// classes that derive from it.
    by_class: BTreeMap<String, TestMarks>,
    /// The file could not be read or parsed: every answer is unknown.
    unread: bool,
}

/// The marks stated for one test.
#[derive(Clone, Default)]
struct TestMarks {
    /// Names from `pytest.mark.<name>` on the function, its classes and
    /// `pytestmark`.
    marks: Vec<String>,
    /// Last names of the other decorators (`slow` for `@slow`, `@marks.slow`),
    /// which may be an alias of a mark.
    other_decorators: Vec<String>,
    /// A `pytestmark` this reader finds no mark name in.
    computed: bool,
}

impl FileMarks {
    pub(super) fn unread() -> Self {
        Self {
            unread: true,
            ..Self::default()
        }
    }

    pub(super) fn parse(file: &Path, source: &str) -> Self {
        let Ok(Mod::Module(module)) = super::super::source_facts::parse_module_result(file, source)
        else {
            return Self::unread();
        };
        let mut found = Self::default();
        let mut inherited = TestMarks::default();
        scope_marks(&module.body, source, &mut inherited);
        found.collect(&module.body, source, "", &inherited);
        found
    }

    fn collect(&mut self, body: &[Stmt], source: &str, prefix: &str, inherited: &TestMarks) {
        for stmt in body {
            let (name, decorators) = match stmt {
                Stmt::FunctionDef(def) => (def.name.as_str(), &def.decorator_list),
                Stmt::AsyncFunctionDef(def) => (def.name.as_str(), &def.decorator_list),
                Stmt::ClassDef(class) => {
                    let mut marks = inherited.clone();
                    self.base_marks(&class.bases, prefix, &mut marks);
                    decorator_marks(&class.decorator_list, source, &mut marks);
                    scope_marks(&class.body, source, &mut marks);
                    self.by_class
                        .insert(format!("{prefix}{}", class.name), marks.clone());
                    let prefix = format!("{prefix}{}.", class.name);
                    self.collect(&class.body, source, &prefix, &marks);
                    continue;
                }
                _ => continue,
            };
            let mut marks = inherited.clone();
            decorator_marks(decorators, source, &mut marks);
            self.by_test.insert(format!("{prefix}{name}"), marks);
        }
    }

    /// Adds the marks pytest applies from a class's bases: a same-file class
    /// defined earlier contributes its own; `object` and `TestCase` carry
    /// none; any other base may carry marks this pass cannot read.
    fn base_marks(&self, bases: &[Expr], prefix: &str, marks: &mut TestMarks) {
        for base in bases {
            let name = expr_full_name(base).unwrap_or_default();
            if matches!(name.as_str(), "object" | "TestCase" | "unittest.TestCase") {
                continue;
            }
            let known = [format!("{prefix}{name}"), name.clone()]
                .into_iter()
                .find_map(|key| self.by_class.get(&key));
            match known {
                Some(base) => {
                    marks.marks.extend(base.marks.iter().cloned());
                    marks
                        .other_decorators
                        .extend(base.other_decorators.iter().cloned());
                    marks.computed |= base.computed;
                }
                None => marks.computed = true,
            }
        }
    }

    fn marks(&self, test: &PythonTest) -> Option<&TestMarks> {
        if self.unread {
            return None;
        }
        self.by_test.get(&test.qualified_name)
    }
}

/// Adds the marks of a module's or class's `pytestmark` binding.
fn scope_marks(body: &[Stmt], source: &str, marks: &mut TestMarks) {
    for stmt in body {
        let (binds, range) = match stmt {
            Stmt::Assign(assign) => (
                assign.targets.iter().any(
                    |target| matches!(target, Expr::Name(name) if name.id.as_str() == "pytestmark"),
                ),
                assign.value.range(),
            ),
            Stmt::AnnAssign(assign) => match &assign.value {
                Some(value) => (
                    matches!(assign.target.as_ref(), Expr::Name(name) if name.id.as_str() == "pytestmark"),
                    value.range(),
                ),
                None => continue,
            },
            // A `pytestmark` bound any other way is not read.
            other => {
                let text = slice(source, other.range());
                if !matches!(
                    other,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                ) && text.contains("pytestmark")
                {
                    marks.computed = true;
                }
                continue;
            }
        };
        if !binds {
            continue;
        }
        let names = mark_names(slice(source, range));
        if names.is_empty() {
            marks.computed = true;
        }
        marks.marks.extend(names);
    }
}

fn decorator_marks(decorators: &[Expr], source: &str, marks: &mut TestMarks) {
    for decorator in decorators {
        let text = slice(source, decorator.range());
        // A parametrize decorator can mark single rows (`marks=`); the
        // other rows still run, so only its own name counts.
        let name = expr_full_name(decorator).unwrap_or_default();
        if let Some((holder, mark)) = name.rsplit_once('.')
            && (holder == "mark" || holder.ends_with(".mark"))
        {
            marks.marks.push(mark.to_string());
            continue;
        }
        let names = mark_names(text);
        if !names.is_empty() {
            marks.marks.extend(names);
        } else if let Some(last) = name.rsplit('.').next().filter(|last| !last.is_empty()) {
            marks.other_decorators.push(last.to_string());
        } else {
            marks.computed = true;
        }
    }
}

fn slice(source: &str, range: rustpython_parser::text_size::TextRange) -> &str {
    source
        .get(usize::from(range.start())..usize::from(range.end()))
        .unwrap_or_default()
}

/// Every `<name>` of a `mark.<name>` spelling in `text`.
fn mark_names(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices("mark.") {
        if text[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
        {
            continue;
        }
        let name: String = text[at + "mark.".len()..]
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        if !name.is_empty() {
            found.push(name);
        }
    }
    found
}

/// What a test's conftest chain can add at run time.
#[derive(Default)]
pub(super) struct ChainFacts<'a> {
    /// Mark names a chain `conftest.py` that calls `add_marker` spells.
    pub(super) added_marks: Vec<&'a str>,
}

/// Evaluate a `-m` expression for `test`.
pub(super) fn marker_verdict(
    expression: &Expression,
    test: &PythonTest,
    file: &FileMarks,
    chain: &ChainFacts<'_>,
) -> Verdict {
    let Some(marks) = file.marks(test) else {
        return Verdict::Unknown;
    };
    expression.evaluate(&mut |name| mark_state(name, marks, chain))
}

fn mark_state(name: &str, marks: &TestMarks, chain: &ChainFacts<'_>) -> Verdict {
    if marks.marks.iter().any(|mark| mark == name)
        || marks.other_decorators.iter().any(|last| last == name)
    {
        Verdict::Selected
    } else if marks.computed || chain.added_marks.contains(&name) {
        Verdict::Unknown
    } else {
        Verdict::Deselected
    }
}

/// Evaluate a `-k` expression for `test`. pytest matches each name, ignoring
/// case, as a substring of the test's name, of its classes and module file,
/// and of its marks; a parametrize id or a directory name may also match.
pub(super) fn keyword_verdict(
    expression: &Expression,
    test: &PythonTest,
    relative: &str,
    file: &FileMarks,
    chain: &ChainFacts<'_>,
) -> Verdict {
    let Some(marks) = file.marks(test) else {
        return Verdict::Unknown;
    };
    let (directories, file_name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let directories = directories.to_lowercase();
    let stated: Vec<String> = test
        .qualified_name
        .split('.')
        .chain([file_name])
        .chain(marks.marks.iter().map(String::as_str))
        .chain(marks.other_decorators.iter().map(String::as_str))
        .map(str::to_lowercase)
        .collect();
    expression.evaluate(&mut |name| {
        let name = name.to_lowercase();
        if stated.iter().any(|known| known.contains(&name)) {
            Verdict::Selected
        } else if test.parametrized
            || marks.computed
            || directories.contains(&name)
            || chain
                .added_marks
                .iter()
                .any(|mark| mark.to_lowercase().contains(&name))
        {
            Verdict::Unknown
        } else {
            Verdict::Deselected
        }
    })
}

/// A `pytest_collection_modifyitems` hook of one `conftest.py` that can
/// deselect or skip items.
pub(super) struct ModifyItems {
    /// The string literals the hook compares or looks a mark up by: the
    /// tests it singles out. Empty when it names none, so every test below
    /// the conftest may be affected.
    selectors: Vec<String>,
}

/// Spellings in a hook body that remove, skip or xfail an item. A hook with
/// none of them, and no added mark [`adds_unread_mark`] cannot name, only
/// reorders or adds ordinary marks; an added mark matters only to a `-m`
/// expression, which `conftest_added_marks` already reads.
const ITEM_MUTATIONS: [&str; 8] = [
    "xfail", "deselect", "items[", ".remove(", ".pop(", ".clear(", "del ", "skip",
];

impl ModifyItems {
    /// The hook of `source`, when it has one that can change which tests run.
    pub(super) fn parse(source: &str) -> Option<Self> {
        if !source.contains("pytest_collection_modifyitems") {
            return None;
        }
        let Ok(Mod::Module(module)) =
            super::super::source_facts::parse_module_result(Path::new("conftest.py"), source)
        else {
            return Some(Self {
                selectors: Vec::new(),
            });
        };
        let mut hooks = module.body.iter().filter_map(|stmt| match stmt {
            Stmt::FunctionDef(def) if def.name.as_str() == "pytest_collection_modifyitems" => {
                Some((&def.body, def.range()))
            }
            Stmt::AsyncFunctionDef(def) if def.name.as_str() == "pytest_collection_modifyitems" => {
                Some((&def.body, def.range()))
            }
            _ => None,
        });
        let Some((body, range)) = hooks.next() else {
            // Named outside comments but not a plain top-level def (an
            // alias, a hookimpl `specname=`, a nested def): not read. A name
            // only in a comment between statements is no hook.
            let named_in_code = module
                .body
                .iter()
                .any(|stmt| slice(source, stmt.range()).contains("pytest_collection_modifyitems"));
            return named_in_code.then(|| Self {
                selectors: Vec::new(),
            });
        };
        let text = slice(source, range);
        if !ITEM_MUTATIONS
            .iter()
            .any(|spelling| text.contains(spelling))
            && !adds_unread_mark(text)
        {
            return None;
        }
        let mut read = HookSelectors::default();
        for stmt in body {
            read.statement(stmt, 0);
        }
        // An unread selector leaves every test below the conftest affected.
        let selectors = if read.unread { Vec::new() } else { read.found };
        Some(Self { selectors })
    }

    /// Whether the hook may deselect or skip `test`.
    pub(super) fn affects(&self, test: &PythonTest, relative: &str, file: &FileMarks) -> bool {
        if self.selectors.is_empty() {
            return true;
        }
        let Some(marks) = file.marks(test) else {
            return true;
        };
        marks.computed
            || self.selectors.iter().any(|selector| {
                marks.marks.iter().any(|mark| mark == selector)
                    || marks.other_decorators.iter().any(|last| last == selector)
                    || test.qualified_name.contains(selector.as_str())
                    || relative.contains(selector.as_str())
            })
    }
}

/// Whether a hook adds a mark this reader cannot name: an `add_marker` or
/// `applymarker` call whose argument is anything but a literal
/// `pytest.mark.<name>` or `pytest.mark.<name>(...)` of an ordinary mark. A
/// mark bound outside the hook (`OFF = pytest.mark.skip(...)`) or built at run
/// time (`getattr(pytest.mark, kind)`) may skip the item.
fn adds_unread_mark(hook: &str) -> bool {
    ["add_marker", "applymarker"].iter().any(|method| {
        hook.match_indices(method).any(|(at, _)| {
            // `add_marker (OFF)` is the same call; a reference that is not
            // called here (`mark = item.add_marker`) is not read either.
            hook[at + method.len()..]
                .trim_start()
                .strip_prefix('(')
                .and_then(call_argument)
                .is_none_or(|argument| !ordinary_mark_literal(argument))
        })
    })
}

/// The text up to the parenthesis that closes a call opened just before
/// `rest`, or None when it is not closed.
fn call_argument(rest: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(&rest[..at]),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// `pytest.mark.<name>` or `pytest.mark.<name>(...)`, with a mark name that
/// does not skip or xfail the item.
fn ordinary_mark_literal(argument: &str) -> bool {
    let Some(rest) = argument.trim().strip_prefix("pytest.mark.") else {
        return false;
    };
    let name_end = rest
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(rest.len());
    let (name, tail) = rest.split_at(name_end);
    let tail = tail.trim();
    let call_closes_at_end = tail.strip_prefix('(').is_some_and(|inner| {
        call_argument(inner).is_some_and(|args| args.len() + 1 == inner.len())
    });
    !name.is_empty()
        && !matches!(name, "skip" | "skipif" | "xfail")
        && (tail.is_empty() || call_closes_at_end)
}

/// Deepest statement or expression nesting read in a hook body.
const MAX_HOOK_DEPTH: usize = 48;

/// What the hook body says about which items it singles out. `found` is
/// trusted as the complete set only while `unread` stays false: a condition
/// that is not about the item (`if sys.platform != "x":`, `"CI" in
/// os.environ`), a comparison of the item with something other than string
/// literals, or an item method this reader does not know (`.startswith(..)`)
/// may gate a skip of any test (Graphite review on #18887).
#[derive(Default)]
struct HookSelectors {
    found: Vec<String>,
    unread: bool,
    /// Names bound to an item: `for` and comprehension targets.
    item_names: Vec<String>,
}

impl HookSelectors {
    fn statement(&mut self, stmt: &Stmt, depth: usize) {
        if depth > MAX_HOOK_DEPTH {
            self.unread = true;
            return;
        }
        let (tests, bodies): (Vec<&Expr>, Vec<&[Stmt]>) = match stmt {
            Stmt::If(node) => {
                // A guard about the run, not the item, may gate a skip of
                // every test; only one whose body just returns skips nothing
                // (the `--runslow` recipe's `if config.getoption(..): return`).
                let returns_only = node
                    .body
                    .iter()
                    .all(|inner| matches!(inner, Stmt::Return(_)));
                if !returns_only && !self.mentions_item(&node.test, depth + 1) {
                    self.unread = true;
                }
                (vec![&node.test], vec![&node.body, &node.orelse])
            }
            Stmt::While(node) => (vec![&node.test], vec![&node.body, &node.orelse]),
            Stmt::For(node) => {
                self.bind_targets(&node.target);
                (vec![&node.iter], vec![&node.body, &node.orelse])
            }
            Stmt::With(node) => (Vec::new(), vec![&node.body]),
            Stmt::Try(node) => (Vec::new(), vec![&node.body, &node.orelse, &node.finalbody]),
            Stmt::Expr(node) => (vec![&node.value], Vec::new()),
            Stmt::Assign(node) => (vec![&node.value], Vec::new()),
            Stmt::Return(node) => (node.value.iter().map(Box::as_ref).collect(), Vec::new()),
            _ => (Vec::new(), Vec::new()),
        };
        for test in tests {
            self.expression(test, depth + 1);
        }
        for body in bodies {
            for inner in body {
                self.statement(inner, depth + 1);
            }
        }
    }

    fn bind_targets(&mut self, target: &Expr) {
        match target {
            Expr::Name(name) => self.item_names.push(name.id.to_string()),
            Expr::Tuple(tuple) => {
                for element in &tuple.elts {
                    self.bind_targets(element);
                }
            }
            _ => {}
        }
    }

    /// Whether `expr` reads a name bound to an item.
    fn mentions_item(&self, expr: &Expr, depth: usize) -> bool {
        if depth > MAX_HOOK_DEPTH {
            return true;
        }
        let next = depth + 1;
        match expr {
            Expr::Name(name) => self.item_names.iter().any(|item| item == name.id.as_str()),
            Expr::Attribute(node) => self.mentions_item(&node.value, next),
            Expr::Subscript(node) => {
                self.mentions_item(&node.value, next) || self.mentions_item(&node.slice, next)
            }
            Expr::Call(node) => {
                self.mentions_item(&node.func, next)
                    || node.args.iter().any(|arg| self.mentions_item(arg, next))
            }
            Expr::Compare(node) => std::iter::once(node.left.as_ref())
                .chain(&node.comparators)
                .any(|side| self.mentions_item(side, next)),
            Expr::BoolOp(node) => node
                .values
                .iter()
                .any(|value| self.mentions_item(value, next)),
            Expr::UnaryOp(node) => self.mentions_item(&node.operand, next),
            Expr::BinOp(node) => {
                self.mentions_item(&node.left, next) || self.mentions_item(&node.right, next)
            }
            _ => false,
        }
    }

    fn expression(&mut self, expr: &Expr, depth: usize) {
        if depth > MAX_HOOK_DEPTH {
            self.unread = true;
            return;
        }
        let next = depth + 1;
        match expr {
            Expr::Compare(compare) => {
                let sides: Vec<&Expr> = std::iter::once(compare.left.as_ref())
                    .chain(&compare.comparators)
                    .collect();
                if !sides.iter().any(|side| self.mentions_item(side, next)) {
                    // A comparison about the run, not the item.
                    self.unread = true;
                    return;
                }
                for side in sides {
                    if self.mentions_item(side, next) {
                        self.expression(side, next);
                    } else if let Some(text) = string_constant(side) {
                        self.found.push(text);
                    } else if let Some(texts) = string_collection(side) {
                        self.found.extend(texts);
                    } else {
                        self.unread = true;
                    }
                }
            }
            Expr::Call(call) => {
                let method = match call.func.as_ref() {
                    Expr::Attribute(attribute) => attribute.attr.as_str(),
                    _ => "",
                };
                let on_item = match call.func.as_ref() {
                    Expr::Attribute(attribute) => self.mentions_item(&attribute.value, next),
                    _ => false,
                };
                if matches!(method, "get_closest_marker" | "iter_markers") {
                    let arguments: Vec<&Expr> = call
                        .args
                        .iter()
                        .chain(call.keywords.iter().map(|keyword| &keyword.value))
                        .collect();
                    match arguments
                        .iter()
                        .map(|argument| string_constant(argument))
                        .collect::<Option<Vec<_>>>()
                    {
                        Some(names) if !names.is_empty() => self.found.extend(names),
                        _ => self.unread = true,
                    }
                } else if on_item && !matches!(method, "add_marker" | "applymarker") {
                    // `item.name.startswith("x")` and the like select items
                    // by a test this reader does not evaluate.
                    self.unread = true;
                }
                self.expression(call.func.as_ref(), next);
                for arg in &call.args {
                    self.expression(arg, next);
                }
            }
            Expr::Attribute(attribute) => self.expression(&attribute.value, next),
            Expr::BoolOp(node) => {
                for value in &node.values {
                    self.expression(value, next);
                }
            }
            Expr::UnaryOp(node) => self.expression(&node.operand, next),
            Expr::ListComp(node) => self.comprehension(&node.elt, &node.generators, depth),
            Expr::GeneratorExp(node) => self.comprehension(&node.elt, &node.generators, depth),
            Expr::IfExp(node) => self.expression(&node.test, next),
            _ => {}
        }
    }

    fn comprehension(&mut self, element: &Expr, generators: &[ast::Comprehension], depth: usize) {
        for generator in generators {
            self.bind_targets(&generator.target);
        }
        self.expression(element, depth + 1);
        for generator in generators {
            for condition in &generator.ifs {
                self.expression(condition, depth + 1);
            }
        }
    }
}

/// The strings of a tuple, list or set literal that holds only strings.
fn string_collection(expr: &Expr) -> Option<Vec<String>> {
    let elements = match expr {
        Expr::Tuple(node) => &node.elts,
        Expr::List(node) => &node.elts,
        Expr::Set(node) => &node.elts,
        _ => return None,
    };
    elements.iter().map(string_constant).collect()
}

fn string_constant(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text) if !text.is_empty() => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The mark names of a conftest that adds marks at run time.
pub(super) fn conftest_added_marks(source: &str) -> Vec<String> {
    if source.contains("add_marker") {
        mark_names(source)
    } else {
        Vec::new()
    }
}
