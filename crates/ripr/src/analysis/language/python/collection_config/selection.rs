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
//! one whose answer depends on something this pass cannot read (a parametrize
//! id, a directory name, a mark a conftest adds at run time) is unevaluated,
//! which withholds credit like any other configuration form that is not
//! understood.
//!
//! A decorator, base class, `pytestmark` element or parametrize row other
//! than a literal one is followed through the project by [`Carriers`], which
//! says whether it may carry the name in question. A name no followed text
//! gives a sign of is absent.
//!
//! Limits: plugins, marks a third-party decorator or base class applies, and
//! hooks outside a `conftest.py` on the test's directory chain are not read.

use super::super::collection_item_keywords::Carriers;
use super::super::{PythonTest, expr_full_name};
use super::off_options::OffOptions;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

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
        if tokens.len() > MAX_EXPRESSION_TOKENS {
            return None;
        }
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

/// Most tokens an expression may have. `and` / `or` chains nest one level
/// per operand in the parsed tree, so this also bounds the recursion of
/// evaluating and dropping it (CodeRabbit review on #18887).
const MAX_EXPRESSION_TOKENS: usize = 256;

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
    /// Names the file binds more than once or other than by one `class`
    /// statement: a base spelled with one may not be the class read under it.
    rebound: BTreeSet<String>,
    /// Names the file binds other than by one import: a decorator spelled
    /// with one (`def dict(f): ...`) is the file's own, never inert.
    own_names: BTreeSet<String>,
    /// Module names bound once to a literal mark (`slow = pytest.mark.slow`).
    aliases: BTreeMap<String, String>,
    /// Attribute names assigned onto a function (`test_p.billing = True`),
    /// which `-k` matches, by the function's dotted name.
    attributes: BTreeMap<String, Vec<String>>,
    /// The file sets attributes in a way this pass does not name (`setattr`,
    /// `__dict__`): a `-k` name may match any test.
    dynamic_attributes: bool,
    /// Attribute names it sets by `setattr` on an object this pass does not
    /// follow, so any test may have one.
    set_attributes: Vec<String>,
    /// The file could not be read or parsed: every answer is unknown.
    unread: bool,
    /// The workspace root and the file's path in it.
    root: PathBuf,
    file: PathBuf,
    /// Per name, the tests that may carry it by what [`Carriers`] follows:
    /// the exact name, or a longer one that contains it.
    carriers: RefCell<BTreeMap<(String, Reading), Carriers>>,
}

/// How a name must match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Reading {
    /// `-m slow`, `"slow" in item.keywords`.
    Exact,
    /// `-k slow`, `"slow" in item.name`.
    Contains,
}

/// The marks stated for one test.
#[derive(Clone, Default)]
struct TestMarks {
    /// Names from `pytest.mark.<name>` (or a verified alias of one) on the
    /// function, its classes and `pytestmark`, each once.
    marks: Vec<String>,
    /// Last names of the other decorators (`slow` for `@slow` when `slow` is
    /// not a verified mark alias), which may apply any mark or set attributes.
    other_decorators: Vec<String>,
    /// A `pytestmark` element, base class or parametrize row that is not a
    /// literal one: [`Carriers`] says what it may carry.
    followed: bool,
    /// A `pytestmark` bound or changed in a way this reader does not name.
    computed: bool,
}

impl TestMarks {
    /// Whether something other than the stated marks may name the test.
    fn may_carry_more(&self) -> bool {
        self.followed || !self.other_decorators.is_empty()
    }
}

/// Decorators known to apply no mark and set no attribute `-k` reads.
const INERT_DECORATORS: [&str; 9] = [
    "patch",
    "object",
    "dict",
    "multiple",
    "staticmethod",
    "classmethod",
    "usefixtures",
    "skipIf",
    "skipUnless",
];

fn push_unique(list: &mut Vec<String>, name: String) {
    if !list.contains(&name) {
        list.push(name);
    }
}

impl FileMarks {
    pub(super) fn unread() -> Self {
        Self {
            unread: true,
            ..Self::default()
        }
    }

    pub(super) fn parse(root: &Path, file: &Path, source: &str) -> Self {
        let Ok(Mod::Module(module)) = super::super::source_facts::parse_module_result(file, source)
        else {
            return Self::unread();
        };
        let mut found = Self {
            root: root.to_path_buf(),
            file: file.to_path_buf(),
            ..Self::default()
        };
        let mut bindings = BTreeMap::new();
        let mut imported = BTreeSet::new();
        count_bindings(
            &module.body,
            &mut bindings,
            &mut found.attributes,
            &mut imported,
        );
        found.own_names = bindings
            .iter()
            .filter(|(name, count)| **count > 1 || !imported.contains(*name))
            .map(|(name, _)| name.clone())
            .collect();
        found.rebound = bindings
            .into_iter()
            .filter(|(_, count)| *count > 1)
            .map(|(name, _)| name)
            .collect();
        match set_attribute_names(source) {
            Some(names) => found.set_attributes = names,
            None => found.dynamic_attributes = true,
        }
        for stmt in &module.body {
            if let Stmt::Assign(assign) = stmt
                && let [Expr::Name(target)] = assign.targets.as_slice()
                && !found.rebound.contains(target.id.as_str())
                && let Some(mark) = mark_expr_name(&assign.value)
            {
                found.aliases.insert(target.id.to_string(), mark);
            }
        }
        let mut inherited = TestMarks::default();
        found.scope_marks(&module.body, source, &mut inherited);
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
                    self.decorator_marks(&class.decorator_list, source, &mut marks);
                    self.scope_marks(&class.body, source, &mut marks);
                    self.by_class
                        .insert(format!("{prefix}{}", class.name), marks.clone());
                    let prefix = format!("{prefix}{}.", class.name);
                    self.collect(&class.body, source, &prefix, &marks);
                    continue;
                }
                _ => continue,
            };
            let mut marks = inherited.clone();
            self.decorator_marks(decorators, source, &mut marks);
            self.by_test.insert(format!("{prefix}{name}"), marks);
        }
    }

    /// Adds the marks pytest applies from a class's bases: a same-file class
    /// defined earlier, whose name nothing rebinds, contributes its own;
    /// `object` and `TestCase` carry none; any other base is followed.
    fn base_marks(&self, bases: &[Expr], prefix: &str, marks: &mut TestMarks) {
        for base in bases {
            let name = expr_full_name(base).unwrap_or_default();
            if matches!(name.as_str(), "object" | "TestCase" | "unittest.TestCase") {
                continue;
            }
            let rebound = name.split('.').any(|part| self.rebound.contains(part));
            let known = [format!("{prefix}{name}"), name.clone()]
                .into_iter()
                .find_map(|key| self.by_class.get(&key))
                .filter(|_| !rebound);
            match known {
                Some(base) => {
                    for mark in &base.marks {
                        push_unique(&mut marks.marks, mark.clone());
                    }
                    for last in &base.other_decorators {
                        push_unique(&mut marks.other_decorators, last.clone());
                    }
                    marks.computed |= base.computed;
                    marks.followed |= base.followed;
                }
                None => marks.followed = true,
            }
        }
    }

    /// Adds the marks of a module's or class's `pytestmark` binding. A later
    /// assignment replaces an earlier one; each element of the bound list
    /// that is not a literal mark or a verified alias is followed.
    fn scope_marks(&self, body: &[Stmt], source: &str, marks: &mut TestMarks) {
        let mut binding: Option<(Vec<String>, bool)> = None;
        for stmt in body {
            let value = match stmt {
                Stmt::Assign(assign)
                    if assign.targets.iter().any(
                        |target| matches!(target, Expr::Name(name) if name.id.as_str() == "pytestmark"),
                    ) =>
                {
                    assign.value.as_ref()
                }
                Stmt::AnnAssign(assign)
                    if matches!(assign.target.as_ref(), Expr::Name(name) if name.id.as_str() == "pytestmark") =>
                {
                    match &assign.value {
                        Some(value) => value.as_ref(),
                        None => continue,
                    }
                }
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => continue,
                // A `pytestmark` bound or changed any other way is not read.
                other => {
                    if slice(source, other.range()).contains("pytestmark") {
                        marks.computed = true;
                    }
                    continue;
                }
            };
            binding = Some(self.binding_marks(value));
        }
        if let Some((names, followed)) = binding {
            for name in names {
                push_unique(&mut marks.marks, name);
            }
            marks.followed |= followed;
        }
    }

    fn binding_marks(&self, value: &Expr) -> (Vec<String>, bool) {
        let elements: Vec<&Expr> = match value {
            Expr::List(list) => list.elts.iter().collect(),
            Expr::Tuple(tuple) => tuple.elts.iter().collect(),
            other => vec![other],
        };
        let mut names = Vec::new();
        let mut followed = false;
        for element in elements {
            match self.mark_of(element) {
                Some(name) => {
                    // Its rows are read by `Carriers`.
                    followed |= name == "parametrize";
                    names.push(name);
                }
                None => followed = true,
            }
        }
        (names, followed)
    }

    /// The mark `expr` applies: a literal `pytest.mark.<name>` (called or
    /// not) or a verified module alias of one.
    fn mark_of(&self, expr: &Expr) -> Option<String> {
        mark_expr_name(expr).or_else(|| {
            let name = expr_full_name(expr)?;
            self.aliases.get(&name).cloned()
        })
    }

    fn decorator_marks(&self, decorators: &[Expr], source: &str, marks: &mut TestMarks) {
        for decorator in decorators {
            if let Some(mark) = self.mark_of(decorator) {
                // A parametrize row can carry its own marks (`marks=`), and
                // rows read from a name may.
                if mark == "parametrize" && !plain_parametrize(decorator, source) {
                    marks.followed = true;
                }
                push_unique(&mut marks.marks, mark);
                continue;
            }
            let name = expr_full_name(decorator).unwrap_or_default();
            if !mark_names(slice(source, decorator.range())).is_empty() {
                // A mark passed through another decorator.
                marks.followed = true;
            }
            match name.rsplit('.').next().filter(|last| !last.is_empty()) {
                Some(last)
                    if INERT_DECORATORS.contains(&last)
                        && !name.split('.').any(|part| self.own_names.contains(part)) => {}
                Some(last) => push_unique(&mut marks.other_decorators, last.to_string()),
                None => marks.followed = true,
            }
        }
    }

    /// Whether a decorator, base class, `pytestmark` or parametrize row of
    /// `test` may carry `name`.
    fn may_carry(&self, test: &PythonTest, name: &str, reading: Reading) -> bool {
        // An id joins its parts by `-` and may add a number (`2-3`, `n0`).
        if reading == Reading::Contains
            && test.parametrized
            && !name.chars().all(|ch| ch.is_ascii_alphabetic() || ch == '_')
        {
            return true;
        }
        self.carriers
            .borrow_mut()
            .entry((name.to_owned(), reading))
            .or_insert_with(|| match reading {
                Reading::Exact => Carriers::read(&self.root, &self.file, name),
                Reading::Contains => Carriers::read_containing(&self.root, &self.file, name),
            })
            .contains(&test.qualified_name)
    }

    fn marks(&self, test: &PythonTest) -> Option<&TestMarks> {
        if self.unread {
            return None;
        }
        self.by_test.get(&test.qualified_name)
    }
}

/// `<name>` of a literal `pytest.mark.<name>` or `mark.<name>`, called or not.
fn mark_expr_name(expr: &Expr) -> Option<String> {
    let target = match expr {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let Expr::Attribute(attribute) = target else {
        return None;
    };
    let holder = expr_full_name(&attribute.value)?;
    (holder == "pytest.mark" || holder == "mark").then(|| attribute.attr.to_string())
}

/// A `parametrize` call whose rows are a literal list or tuple of literal
/// values (or `pytest.param` calls of them) and whose text spells no row
/// mark. A row read from a name (`[ROW]`) may carry marks.
fn plain_parametrize(decorator: &Expr, source: &str) -> bool {
    let Expr::Call(call) = decorator else {
        return false;
    };
    let rows = call.args.get(1).or_else(|| {
        call.keywords
            .iter()
            .find(|keyword| keyword.arg.as_deref() == Some("argvalues"))
            .map(|keyword| &keyword.value)
    });
    let elements = match rows {
        Some(Expr::List(list)) => &list.elts,
        Some(Expr::Tuple(tuple)) => &tuple.elts,
        _ => return false,
    };
    elements.iter().all(|row| literal_row(row, 0))
        && !slice(source, decorator.range()).contains("marks")
}

/// A constant, a tuple or list of them, or a `pytest.param(...)` of them.
fn literal_row(expr: &Expr, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    match expr {
        Expr::Constant(_) => true,
        Expr::UnaryOp(node) => matches!(node.operand.as_ref(), Expr::Constant(_)),
        Expr::Tuple(node) => node.elts.iter().all(|e| literal_row(e, depth + 1)),
        Expr::List(node) => node.elts.iter().all(|e| literal_row(e, depth + 1)),
        Expr::Call(call) => {
            expr_full_name(&call.func).is_some_and(|name| name == "pytest.param" || name == "param")
                && call.args.iter().all(|e| literal_row(e, depth + 1))
                && call.keywords.iter().all(|keyword| {
                    keyword.arg.as_deref() != Some("marks")
                        && literal_row(&keyword.value, depth + 1)
                })
        }
        _ => false,
    }
}

/// Counts every name binding in `body` and below, and records attribute
/// assignments onto dotted names (`test_p.billing = True`).
fn count_bindings(
    body: &[Stmt],
    counts: &mut BTreeMap<String, usize>,
    attributes: &mut BTreeMap<String, Vec<String>>,
    imported: &mut BTreeSet<String>,
) {
    fn bind(target: &Expr, counts: &mut BTreeMap<String, usize>, weight: usize) {
        match target {
            Expr::Name(name) => *counts.entry(name.id.to_string()).or_default() += weight,
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|e| bind(e, counts, weight)),
            Expr::List(list) => list.elts.iter().for_each(|e| bind(e, counts, weight)),
            Expr::Starred(starred) => bind(&starred.value, counts, weight),
            _ => {}
        }
    }
    fn attribute(target: &Expr, attributes: &mut BTreeMap<String, Vec<String>>) {
        if let Expr::Attribute(node) = target
            && let Some(owner) = expr_full_name(&node.value)
        {
            push_unique(attributes.entry(owner).or_default(), node.attr.to_string());
        }
    }
    for stmt in body {
        let mut bodies: Vec<&[Stmt]> = Vec::new();
        match stmt {
            Stmt::ClassDef(node) => {
                bind_name(node.name.as_str(), counts, 1);
                bodies.push(&node.body);
            }
            Stmt::FunctionDef(node) => {
                bind_name(node.name.as_str(), counts, 1);
                bodies.push(&node.body);
            }
            Stmt::AsyncFunctionDef(node) => {
                bind_name(node.name.as_str(), counts, 1);
                bodies.push(&node.body);
            }
            Stmt::Assign(node) => {
                for target in &node.targets {
                    bind(target, counts, 1);
                    attribute(target, attributes);
                }
            }
            Stmt::AnnAssign(node) => {
                bind(&node.target, counts, 1);
                attribute(&node.target, attributes);
            }
            Stmt::AugAssign(node) => {
                bind(&node.target, counts, 2);
                attribute(&node.target, attributes);
            }
            Stmt::Delete(node) => node.targets.iter().for_each(|t| bind(t, counts, 2)),
            Stmt::Import(node) => {
                for alias in &node.names {
                    let name = alias.asname.as_ref().unwrap_or(&alias.name);
                    let first = name.split('.').next().unwrap_or_default();
                    bind_name(first, counts, 1);
                    imported.insert(first.to_string());
                }
            }
            Stmt::ImportFrom(node) => {
                for alias in &node.names {
                    let name = alias.asname.as_ref().unwrap_or(&alias.name);
                    bind_name(name, counts, 1);
                    imported.insert(name.to_string());
                }
            }
            Stmt::Global(node) => node.names.iter().for_each(|n| bind_name(n, counts, 2)),
            Stmt::Nonlocal(node) => node.names.iter().for_each(|n| bind_name(n, counts, 2)),
            Stmt::For(node) => {
                bind(&node.target, counts, 1);
                bodies.extend([&node.body[..], &node.orelse[..]]);
            }
            Stmt::AsyncFor(node) => {
                bind(&node.target, counts, 1);
                bodies.extend([&node.body[..], &node.orelse[..]]);
            }
            Stmt::While(node) => bodies.extend([&node.body[..], &node.orelse[..]]),
            Stmt::If(node) => bodies.extend([&node.body[..], &node.orelse[..]]),
            Stmt::With(node) => {
                for item in &node.items {
                    if let Some(vars) = &item.optional_vars {
                        bind(vars, counts, 1);
                    }
                }
                bodies.push(&node.body);
            }
            Stmt::AsyncWith(node) => {
                for item in &node.items {
                    if let Some(vars) = &item.optional_vars {
                        bind(vars, counts, 1);
                    }
                }
                bodies.push(&node.body);
            }
            Stmt::Try(node) => {
                bodies.extend([&node.body[..], &node.orelse[..], &node.finalbody[..]]);
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    bodies.push(&handler.body);
                }
            }
            Stmt::TryStar(node) => {
                bodies.extend([&node.body[..], &node.orelse[..], &node.finalbody[..]]);
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    bodies.push(&handler.body);
                }
            }
            _ => {}
        }
        for inner in bodies {
            count_bindings(inner, counts, attributes, imported);
        }
    }
}

/// The attribute names a test file sets by `setattr(obj, "name", ..)`, or
/// `None` when it may set one this pass does not name while pytest collects
/// it. The `monkeypatch` fixture acts only while a test runs (#23303).
fn set_attribute_names(source: &str) -> Option<Vec<String>> {
    if source.contains("__dict__") {
        return None;
    }
    let own_patcher = source.contains("MonkeyPatch(") || source.contains("MonkeyPatch.context");
    let mut names = Vec::new();
    for (at, _) in source.match_indices("setattr") {
        let rest = &source[at + "setattr".len()..];
        if !own_patcher && source[..at].ends_with("monkeypatch.") && rest.starts_with('(') {
            continue;
        }
        let (object, value) = rest.strip_prefix('(')?.split_once(',')?;
        let plain = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '.');
        let value = value.trim_start();
        let quote = value.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
        let (name, after) = value[1..].split_once(quote)?;
        if !object.trim().chars().all(plain)
            || !name.chars().all(plain)
            || !after.trim_start().starts_with(',')
        {
            return None;
        }
        names.push(name.to_string());
    }
    Some(names)
}

fn bind_name(name: &str, counts: &mut BTreeMap<String, usize>, weight: usize) {
    *counts.entry(name.to_string()).or_default() += weight;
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
    /// The options `addopts` passes, or `None` when one may be set in a way
    /// this pass does not read.
    pub(super) passed_options: Option<Vec<&'a str>>,
}

impl ChainFacts<'_> {
    /// Whether none of `options` is given. argparse takes `--integ` for
    /// `--integration`.
    fn leave_off(&self, options: &[String]) -> bool {
        self.passed_options.as_ref().is_some_and(|passed| {
            !passed
                .iter()
                .any(|passed| options.iter().any(|option| option.starts_with(passed)))
        })
    }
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
    // A mark is present when stated, and absent only when nothing else the
    // test wears may apply it.
    expression.evaluate(&mut |name| {
        if marks.marks.iter().any(|mark| mark == name) {
            Verdict::Selected
        } else if marks.computed
            || chain.added_marks.contains(&name)
            || marks.may_carry_more() && file.may_carry(test, name, Reading::Exact)
        {
            Verdict::Unknown
        } else {
            Verdict::Deselected
        }
    })
}

/// Evaluate a `-k` expression for `test`. pytest matches each name, ignoring
/// case, as a substring of the test's name, of its classes and module file,
/// of its marks and of the attributes set on the test function; a
/// parametrize id or a directory name may also match.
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
    let attributes = file
        .attributes
        .get(&test.qualified_name)
        .into_iter()
        .flatten();
    let stated: Vec<String> = test
        .qualified_name
        .split('.')
        .chain([file_name])
        .chain(marks.marks.iter().map(String::as_str))
        .chain(attributes.map(String::as_str))
        .map(str::to_lowercase)
        .collect();
    let may_be_set = |name: &str| {
        let mut set = file.set_attributes.iter();
        set.any(|attribute| attribute.to_lowercase().contains(name))
    };
    expression.evaluate(&mut |name| {
        let name = name.to_lowercase();
        if stated.iter().any(|known| known.contains(&name)) {
            Verdict::Selected
        } else if marks.computed
            || file.dynamic_attributes
            || may_be_set(&name)
            || directories.contains(&name)
            || chain
                .added_marks
                .iter()
                .any(|mark| mark.to_lowercase().contains(&name))
            || (test.parametrized || marks.may_carry_more())
                && file.may_carry(test, &name, Reading::Contains)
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
    /// The string literals the hook's positive item guards compare with or
    /// look a mark up by: the tests it singles out. Empty when it names none
    /// or when any part of it is not read, so every test below the conftest
    /// may be affected.
    selectors: Vec<Selector>,
    /// What the hook does in a run without the switches its conftest
    /// declares, when that is read whole (#23303).
    by_default: Option<DefaultRun>,
}

/// A hook read for a run that gives none of `options`.
struct DefaultRun {
    options: Vec<String>,
    /// The tests it singles out: with none, it takes no test out.
    selectors: Vec<Selector>,
}

/// One string a hook's item guard reads.
struct Selector {
    text: String,
    field: Field,
}

/// What of the item the guard compares with the string.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    /// `item.get_closest_marker("slow")`.
    Mark,
    /// `"slow" in item.keywords`: a mark, an attribute, a parametrize id, or
    /// the name of the test, its class, its file or a folder.
    Keyword,
    /// `"slow" in item.name`, `item.nodeid == ".."`: a part of the name.
    Name,
}

/// Spellings in a hook body, compared with whitespace removed, that remove,
/// skip or xfail an item. A hook with none of them, no added mark
/// [`adds_unread_mark`] cannot name and no write to the collected list
/// ([`writes_list`]: `items[:] = ...` with or without spaces) only
/// reorders or adds ordinary marks; an added mark matters only to a `-m`
/// expression, which `conftest_added_marks` already reads.
const ITEM_MUTATIONS: [&str; 6] = ["xfail", "deselect", ".remove(", ".pop(", ".clear(", "skip"];

/// Methods of the collected list that only reorder or read it.
const LIST_READS: [&str; 4] = ["sort", "reverse", "index", "count"];

/// Builtins that only read a list handed to them.
const LIST_READERS: [&str; 8] = [
    "len",
    "sorted",
    "reversed",
    "list",
    "tuple",
    "enumerate",
    "iter",
    "print",
];

impl ModifyItems {
    /// The hook of `source`, when it has one that can change which tests run.
    pub(super) fn parse(source: &str) -> Option<Self> {
        if !source.contains("pytest_collection_modifyitems") {
            return None;
        }
        let every_test = Some(Self {
            selectors: Vec::new(),
            by_default: None,
        });
        let Ok(Mod::Module(module)) =
            super::super::source_facts::parse_module_result(Path::new("conftest.py"), source)
        else {
            return every_test;
        };
        // Python calls the hook the name ends up with.
        let (body, arguments, range) = match effective_hook(&module.body, source) {
            EffectiveHook::Read(def) => (&def.body[..], def.args.as_ref(), def.range()),
            EffectiveHook::Unread => return every_test,
            EffectiveHook::Absent => return None,
        };
        let text = slice(source, range);
        // `pytest_deselected` only tells the plugins; a hook that also takes
        // the items out of the list writes it (`writes_list`).
        let compact: String = text
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .replace("pytest_deselected", "");
        // pluggy passes hook arguments by name: the list is `items`.
        let has_list = arguments
            .args
            .iter()
            .any(|argument| argument.def.arg.as_str() == "items");
        if !ITEM_MUTATIONS
            .iter()
            .any(|spelling| compact.contains(spelling))
            && !adds_unread_mark(text)
            && !writes_list(source, text, body, has_list)
        {
            return None;
        }
        let takes_config = arguments
            .args
            .iter()
            .any(|argument| argument.def.arg.as_str() == "config");
        let mut read = HookSelectors {
            source,
            ..HookSelectors::default()
        };
        read.block(body, 0, Scope::default());
        // An unread part leaves every test below the conftest affected.
        let selectors = if read.unread { Vec::new() } else { read.found };
        Some(Self {
            selectors,
            by_default: default_run(source, &module.body, body, text).filter(|_| takes_config),
        })
    }

    /// Whether the hook may deselect or skip `test`.
    pub(super) fn affects(
        &self,
        test: &PythonTest,
        relative: &str,
        file: &FileMarks,
        chain: &ChainFacts<'_>,
    ) -> bool {
        let selectors = match &self.by_default {
            Some(run) if chain.leave_off(&run.options) => {
                if run.selectors.is_empty() {
                    return false;
                }
                &run.selectors
            }
            _ if self.selectors.is_empty() => return true,
            _ => &self.selectors,
        };
        let Some(marks) = file.marks(test) else {
            return true;
        };
        let own_name = test
            .qualified_name
            .rsplit('.')
            .next()
            .unwrap_or(&test.qualified_name);
        let attributes = file.attributes.get(&test.qualified_name);
        let has_attribute =
            |name: &String| attributes.is_some_and(|attributes| attributes.contains(name));
        marks.computed
            || selectors.iter().any(|Selector { text, field }| {
                let follow = test.parametrized || marks.may_carry_more();
                match field {
                    Field::Mark => {
                        marks.marks.contains(text)
                            || follow && file.may_carry(test, text, Reading::Exact)
                    }
                    Field::Keyword => {
                        marks.marks.contains(text)
                            || has_attribute(text)
                            || file.dynamic_attributes
                            || file.set_attributes.contains(text)
                            || test.qualified_name.split('.').any(|name| name == text)
                            // A parametrized item is named `test_p[2]`.
                            || text.starts_with(&format!("{own_name}["))
                            || relative.contains(text.as_str())
                            || follow && file.may_carry(test, text, Reading::Exact)
                    }
                    Field::Name => {
                        test.qualified_name.contains(text.as_str())
                            || relative.contains(text.as_str())
                            // `item.name == "test_p[2]"`, a node id
                            || text.contains(own_name)
                            || test.parametrized && file.may_carry(test, text, Reading::Contains)
                    }
                }
            })
    }
}

/// Read `body`, the hook of `module`, as it runs without the switches the
/// module declares.
fn default_run(source: &str, module: &[Stmt], body: &[Stmt], text: &str) -> Option<DefaultRun> {
    let mut off = OffOptions::declared(module);
    // A value handed the session may change its items out of sight.
    let uses_session = body
        .iter()
        .any(|stmt| word_mentions(slice(source, stmt.range()), "session") > 0);
    if off.is_empty() || uses_session || !text.contains("getoption") || text.contains(":=") {
        return None;
    }
    if !off.bind(body) {
        return None;
    }
    let mut read = HookSelectors {
        source,
        off,
        ..HookSelectors::default()
    };
    read.block(body, 0, Scope::default());
    (!read.unread).then(|| DefaultRun {
        options: read.off.into_names(),
        selectors: read.found,
    })
}

const HOOK: &str = "pytest_collection_modifyitems";

enum EffectiveHook<'m> {
    /// The function the module leaves under the hook's name.
    Read(&'m ast::StmtFunctionDef),
    /// The name is bound in a way this pass does not read.
    Unread,
    /// No code names the hook.
    Absent,
}

/// The function a module leaves under the hook's name: its last top-level
/// `def`, or the `def` that a later plain assignment names
/// (`pytest_collection_modifyitems = reverse`). Any other code that names the
/// hook (a `def` inside an `if`, a hookimpl `specname=`) is not read.
fn effective_hook<'m>(module: &'m [Stmt], source: &str) -> EffectiveHook<'m> {
    let mut hook = EffectiveHook::Absent;
    for stmt in module {
        match stmt {
            Stmt::FunctionDef(def) if def.name.as_str() == HOOK => {
                hook = EffectiveHook::Read(def);
            }
            Stmt::Assign(assign) if matches!(assign.targets.as_slice(), [Expr::Name(name)] if name.id.as_str() == HOOK) => {
                match assigned_function(module, stmt, &assign.value, source) {
                    Some(def) => hook = EffectiveHook::Read(def),
                    None => return EffectiveHook::Unread,
                }
            }
            // A name only in a comment between statements is no hook.
            _ if slice(source, stmt.range()).contains(HOOK) => return EffectiveHook::Unread,
            _ => {}
        }
    }
    hook
}

/// The undecorated top-level function `value` names, when `assignment` comes
/// after it and nothing else at the top level names it.
fn assigned_function<'m>(
    module: &'m [Stmt],
    assignment: &Stmt,
    value: &Expr,
    source: &str,
) -> Option<&'m ast::StmtFunctionDef> {
    let Expr::Name(name) = value else {
        return None;
    };
    let mut named = module
        .iter()
        .filter(|stmt| word_mentions(slice(source, stmt.range()), name.id.as_str()) > 0);
    let Some(Stmt::FunctionDef(def)) = named.next() else {
        return None;
    };
    (def.name == name.id
        && def.decorator_list.is_empty()
        && named.next().map(|stmt| stmt.range()) == Some(assignment.range())
        && named.next().is_none())
    .then_some(def)
}

/// Whether the hook's first statement gives the name `items` to a list of its
/// own, so that later writes do not reach the collected list: a value that
/// does not name the collected list, or a comprehension that only takes items
/// from it (`items = [item for item in items if ...]`).
fn rebinds_list(body: &[Stmt], source: &str) -> bool {
    let first = body.iter().find(|stmt| {
        !matches!(stmt, Stmt::Expr(node) if matches!(node.value.as_ref(), Expr::Constant(_)))
    });
    let Some(Stmt::Assign(assign)) = first else {
        return false;
    };
    let is_list = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == "items");
    if !matches!(assign.targets.as_slice(), [target] if is_list(target)) {
        return false;
    }
    match word_mentions(slice(source, assign.value.range()), "items") {
        0 => true,
        1 => matches!(assign.value.as_ref(), Expr::ListComp(node)
            if matches!(node.generators.as_slice(), [only] if is_list(&only.iter))),
        _ => false,
    }
}

/// Whether a hook body may write the collected list. It is read as
/// read-only only when every mention of the list's name in the hook text is
/// one this pass accounts for: the hook's own parameter, the iterable of a
/// `for` loop, a direct argument of a builtin that only reads it (`len`,
/// `sorted`, ...), the receiver of `sort`/`reverse`/`index`/`count`, a write
/// back of every item in a new order (`items[:] = sorted(items)`), or a local
/// copy (`items = items[:]`). A mention anywhere else (an alias such as
/// `keep = items`, `keep, _ = items, None` or `for keep in [items]`, a nested
/// `def` or `lambda`, a `match`, `with` or `try` body, a dunder call) or in a
/// statement kind this walk does not enter counts as a write (reviewer kill
/// matrix on #18887, PR comment 7645652843).
fn writes_list(source: &str, hook_text: &str, body: &[Stmt], has_list: bool) -> bool {
    let list = "items";
    if has_list && rebinds_list(body, source) {
        // `session.items` still is the collected list.
        return hook_text.match_indices(list).any(|(at, _)| {
            hook_text[..at].trim_end().ends_with('.') && {
                let rest = &hook_text[at + list.len()..];
                !rest.trim_start().starts_with('(')
                    && !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_')
            }
        });
    }
    let mentions = word_mentions(hook_text, list);
    let mut accounted = usize::from(has_list); // the hook's own parameter
    for stmt in body {
        accounted += read_only_mentions(stmt, list, 0);
    }
    mentions != accounted
}

/// Occurrences of `name` as a whole word. An attribute of that name counts
/// too (`session.items` is the same list), except a call such as
/// `mapping.items()`.
fn word_mentions(text: &str, name: &str) -> usize {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    text.match_indices(name)
        .filter(|(at, _)| {
            let before = text[..*at].chars().next_back();
            let rest = &text[at + name.len()..];
            let method_call = before == Some('.') && rest.trim_start().starts_with('(');
            !before.is_some_and(is_word)
                && !rest.chars().next().is_some_and(is_word)
                && !method_call
        })
        .count()
}

/// The mentions of `list` in `stmt` that only read it, for the statement
/// kinds this walk enters. Mentions it does not count stay unaccounted.
fn read_only_mentions(stmt: &Stmt, list: &str, depth: usize) -> usize {
    if depth > MAX_HOOK_DEPTH {
        return 0;
    }
    let next = depth + 1;
    let body = |stmts: &[Stmt]| -> usize {
        stmts
            .iter()
            .map(|inner| read_only_mentions(inner, list, next))
            .sum()
    };
    let is_list = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == list);
    match stmt {
        Stmt::For(node) => {
            let iter = if is_list(&node.iter) {
                1
            } else {
                expression_reads(&node.iter, list, next)
            };
            iter + body(&node.body) + body(&node.orelse)
        }
        Stmt::If(node) => {
            expression_reads(&node.test, list, next) + body(&node.body) + body(&node.orelse)
        }
        Stmt::Expr(node) => expression_reads(&node.value, list, next),
        Stmt::Return(node) => node
            .value
            .as_ref()
            .map_or(0, |value| expression_reads(value, list, next)),
        Stmt::Assign(node) => {
            let [target] = node.targets.as_slice() else {
                return 0;
            };
            // `items[:] = sorted(items, ...)`: every item, reordered.
            if let Expr::Subscript(subscript) = target
                && is_list(&subscript.value)
                && full_slice(&subscript.slice)
                && reordered(&node.value, list)
            {
                return 2;
            }
            // `items = items[:]`: a local copy.
            if is_list(target)
                && let Expr::Subscript(subscript) = node.value.as_ref()
                && is_list(&subscript.value)
                && full_slice(&subscript.slice)
            {
                return 2;
            }
            if matches!(target, Expr::Name(_)) && !is_list(target) {
                expression_reads(&node.value, list, next)
            } else {
                0
            }
        }
        _ => 0,
    }
}

fn full_slice(expr: &Expr) -> bool {
    matches!(expr, Expr::Slice(slice)
        if slice.lower.is_none() && slice.upper.is_none() && slice.step.is_none())
}

/// `sorted(items, ...)` or `reversed(items)`, optionally inside `list(...)`:
/// every item, reordered.
fn reordered(expr: &Expr, list: &str) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    let name = expr_full_name(&call.func).unwrap_or_default();
    match (name.as_str(), call.args.as_slice()) {
        ("sorted" | "reversed", [Expr::Name(arg), ..]) => {
            arg.id.as_str() == list && (name == "sorted" || call.args.len() == 1)
        }
        ("list", [inner]) => reordered(inner, list),
        _ => false,
    }
}

/// The mentions of `list` in `expr` that only read it: a direct argument of
/// a reading builtin, or the receiver of a reading method. Every other
/// mention, and every mention inside an expression kind this walk does not
/// enter (a lambda, a comprehension), stays unaccounted.
fn expression_reads(expr: &Expr, list: &str, depth: usize) -> usize {
    if depth > MAX_HOOK_DEPTH {
        return 0;
    }
    let next = depth + 1;
    let is_list = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == list);
    let all = |exprs: &[Expr]| -> usize {
        exprs
            .iter()
            .map(|inner| expression_reads(inner, list, next))
            .sum()
    };
    match expr {
        Expr::Call(call) => {
            let func = match call.func.as_ref() {
                Expr::Attribute(attribute)
                    if is_list(&attribute.value)
                        && LIST_READS.contains(&attribute.attr.as_str()) =>
                {
                    1
                }
                other => expression_reads(other, list, next),
            };
            let reader = expr_full_name(&call.func)
                .is_some_and(|name| LIST_READERS.contains(&name.as_str()));
            let arguments: usize = call
                .args
                .iter()
                .map(|arg| {
                    if reader && is_list(arg) {
                        1
                    } else {
                        expression_reads(arg, list, next)
                    }
                })
                .sum();
            let notifies = matches!(call.func.as_ref(), Expr::Attribute(attribute)
                if attribute.attr.as_str() == "pytest_deselected");
            let keywords: usize = call
                .keywords
                .iter()
                .map(|keyword| {
                    let named = keyword
                        .arg
                        .as_ref()
                        .is_some_and(|name| name.as_str() == list);
                    let value = if notifies && is_list(&keyword.value) {
                        1
                    } else {
                        expression_reads(&keyword.value, list, next)
                    };
                    usize::from(named) + value
                })
                .sum();
            func + arguments + keywords
        }
        Expr::Attribute(node) if !is_list(&node.value) => expression_reads(&node.value, list, next),
        Expr::Compare(node) => expression_reads(&node.left, list, next) + all(&node.comparators),
        Expr::BoolOp(node) => all(&node.values),
        Expr::UnaryOp(node) => expression_reads(&node.operand, list, next),
        Expr::BinOp(node) => {
            expression_reads(&node.left, list, next) + expression_reads(&node.right, list, next)
        }
        Expr::Tuple(node) if !node.elts.iter().any(is_list) => all(&node.elts),
        Expr::List(node) if !node.elts.iter().any(is_list) => all(&node.elts),
        _ => 0,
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
pub(super) const MAX_HOOK_DEPTH: usize = 48;

/// Where a statement sits in the hook body.
#[derive(Clone, Copy, Default)]
struct Scope {
    /// Inside a `for` over items.
    in_loop: bool,
    /// Inside the body of a positive item guard.
    guarded: bool,
}

/// What the hook body says about which items it singles out. `found` is
/// trusted as the complete set only while `unread` stays false. Every action
/// on an item must sit where the hook has singled the item out: in the body
/// of an `if` that positively selects it (`==`, `in`,
/// `get_closest_marker("x")`, or an `or` of those), or after an `if` on the
/// opposite whose body is `continue`. A run-level condition (`if not
/// config.getoption("--runslow"):`) can only leave actions out, so both its
/// branches are read as if they ran. The collected list may be replaced only
/// by a comprehension or a local list that keeps every other item
/// ([`HookSelectors::keeps`]). Anything else (an action on the complement, an
/// item method this reader does not know, a second unguarded action) may
/// reach any test (Graphite and CodeRabbit review on #18887).
#[derive(Default)]
struct HookSelectors<'a> {
    source: &'a str,
    found: Vec<Selector>,
    unread: bool,
    /// Names bound to an item: `for` targets.
    item_names: Vec<String>,
    /// Local lists that hold every item the hook does not single out.
    kept_lists: Vec<String>,
    /// The switches read as off; none when every branch is read.
    off: OffOptions,
}

impl HookSelectors<'_> {
    fn block(&mut self, body: &[Stmt], depth: usize, mut scope: Scope) {
        self.find_kept_lists(body, depth);
        for stmt in body {
            // A branch the switches decide: the other one does not run.
            if let Stmt::If(node) = stmt
                && depth <= MAX_HOOK_DEPTH
                && let Some(taken) = self.off.value(&node.test, depth)
            {
                let taken = if taken { &node.body } else { &node.orelse };
                self.block(taken, depth + 1, scope);
                // `if not config.getoption("--only-slow"): return`
                if matches!(taken.last(), Some(Stmt::Return(_))) {
                    return;
                }
                continue;
            }
            self.statement(stmt, depth, scope);
            // `if item.get_closest_marker("slow") is None: continue`: only an
            // item with the mark gets past.
            if scope.in_loop
                && let Stmt::If(node) = stmt
                && node.orelse.is_empty()
                && matches!(node.body.as_slice(), [Stmt::Continue(_)])
                && self.negative(&node.test, depth)
            {
                scope.guarded = true;
            }
        }
    }

    fn statement(&mut self, stmt: &Stmt, depth: usize, scope: Scope) {
        if depth > MAX_HOOK_DEPTH || self.unread {
            self.unread = true;
            return;
        }
        let next = depth + 1;
        match stmt {
            Stmt::If(node) => {
                let test = slice(self.source, node.test.range());
                // A condition that may itself change the list, or bind a name.
                if ["items", "session"]
                    .iter()
                    .any(|list| word_mentions(test, list) > 0)
                    || test.contains(":=")
                {
                    self.unread = true;
                    return;
                }
                let on_item = self.mentions_item(&node.test, next);
                let picked = on_item && scope.in_loop && self.positive(&node.test, next);
                let rest = on_item && scope.in_loop && self.negative(&node.test, next);
                self.block(
                    &node.body,
                    next,
                    Scope {
                        guarded: scope.guarded || picked,
                        ..scope
                    },
                );
                self.block(
                    &node.orelse,
                    next,
                    Scope {
                        guarded: scope.guarded || rest,
                        ..scope
                    },
                );
            }
            Stmt::For(node) if !scope.guarded && node.orelse.is_empty() => {
                let Expr::Name(target) = node.target.as_ref() else {
                    self.unread = true;
                    return;
                };
                if self.reads_items(&node.iter) {
                    self.unread = true;
                    return;
                }
                self.item_names.push(target.id.to_string());
                let inner = Scope {
                    in_loop: true,
                    guarded: false,
                };
                self.block(&node.body, next, inner);
            }
            Stmt::Assign(node) if self.writes_kept(node, next) => {}
            // Names bound to a value that does not read items: a mark built
            // once (`skip_slow = pytest.mark.skip(...)`).
            Stmt::Assign(node)
                if node.targets.iter().all(|target| self.plain_target(target))
                    && !self.mentions_item(&node.value, next)
                    && !self.reads_items(&node.value) => {}
            Stmt::Pass(_) => {}
            // Leaving early only leaves actions out. `find_kept_lists` reads
            // on its own which items a loop then misses.
            Stmt::Continue(_) | Stmt::Break(_) => {}
            Stmt::Return(node) if node.value.is_none() => {}
            // A local list that gathers items, and the notice that names the
            // removed ones to the plugins.
            Stmt::Expr(node) if self.appends_item(&node.value).is_some() => {}
            Stmt::Expr(node) if notifies_deselection(&node.value) => {}
            // An action on an item, read only where it is singled out.
            Stmt::Expr(node) if scope.guarded => self.action(&node.value, next),
            Stmt::Expr(node)
                if ordinary_mark_literal_call(slice(self.source, node.value.range())) => {}
            _ => self.unread = true,
        }
    }

    /// A name, or a tuple of names, that is neither an item nor the list.
    fn plain_target(&self, target: &Expr) -> bool {
        match target {
            Expr::Name(name) => name.id.as_str() != "items" && !self.is_item(target),
            Expr::Tuple(node) => node.elts.iter().all(|inner| self.plain_target(inner)),
            _ => false,
        }
    }

    /// The local list `expr` appends an item to: `keep` of `keep.append(item)`.
    fn appends_item<'e>(&self, expr: &'e Expr) -> Option<&'e str> {
        let Expr::Call(call) = expr else {
            return None;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return None;
        };
        let Expr::Name(list) = attribute.value.as_ref() else {
            return None;
        };
        (attribute.attr.as_str() == "append"
            && call.keywords.is_empty()
            && matches!(call.args.as_slice(), [item] if self.is_item(item))
            && list.id.as_str() != "items"
            && !self.is_item(&attribute.value))
        .then_some(list.id.as_str())
    }

    /// Whether `node` replaces the collected list by one that misses only
    /// singled-out items: `items[:] = keep`, or
    /// `items[:] = [item for item in items if "slow" not in item.keywords]`.
    fn writes_kept(&mut self, node: &ast::StmtAssign, depth: usize) -> bool {
        let Some(value) = replaces_collected_list(node) else {
            return false;
        };
        match value {
            Expr::Name(name) => self.kept_lists.iter().any(|kept| kept == name.id.as_str()),
            Expr::ListComp(list) => {
                let [generator] = list.generators.as_slice() else {
                    return false;
                };
                let (Expr::Name(item), Expr::Name(element)) =
                    (&generator.target, list.elt.as_ref())
                else {
                    return false;
                };
                if generator.is_async
                    || element.id != item.id
                    || !matches!(&generator.iter, Expr::Name(name) if name.id.as_str() == "items")
                {
                    return false;
                }
                self.item_names.push(item.id.to_string());
                generator
                    .ifs
                    .iter()
                    .all(|condition| self.negative(condition, depth + 1))
            }
            _ => false,
        }
    }

    /// Finds, among the statements of one block, `keep = []`, then a loop over
    /// the collected list that appends every item it does not single out, then
    /// `items[:] = keep`, with no other mention of `keep` in the hook.
    fn find_kept_lists(&mut self, body: &[Stmt], depth: usize) {
        for (at, stmt) in body.iter().enumerate() {
            let Stmt::For(node) = stmt else {
                continue;
            };
            let (Expr::Name(target), Expr::Name(iter)) = (node.target.as_ref(), node.iter.as_ref())
            else {
                continue;
            };
            if iter.id.as_str() != "items" || !node.orelse.is_empty() {
                continue;
            }
            self.item_names.push(target.id.to_string());
            let mut lists = BTreeSet::new();
            self.appended_lists(&node.body, depth, &mut lists);
            for list in lists {
                let made = body[..at].iter().any(|stmt| makes_empty_list(stmt, &list));
                let mentions = |stmts: &[Stmt]| -> usize {
                    stmts
                        .iter()
                        .map(|stmt| word_mentions(slice(self.source, stmt.range()), &list))
                        .sum()
                };
                // Between and after them only `items[:] = keep` names it.
                let written: usize = body[at + 1..]
                    .iter()
                    .map(|stmt| list_replacements(stmt, &list, 0))
                    .sum();
                let appended = self.appends_to(&node.body, &list, depth);
                if made
                    && written > 0
                    && mentions(&body[..at]) == 1
                    && mentions(&node.body) == appended
                    && mentions(&body[at + 1..]) == written
                    && !leaves_loop(&node.body, 0)
                    && self.keeps(&node.body, &list, depth)
                {
                    self.kept_lists.push(list);
                }
            }
        }
    }

    fn appended_lists(&self, body: &[Stmt], depth: usize, lists: &mut BTreeSet<String>) {
        if depth > MAX_HOOK_DEPTH {
            return;
        }
        for stmt in body {
            match stmt {
                Stmt::Expr(node) => {
                    lists.extend(self.appends_item(&node.value).map(str::to_owned));
                }
                Stmt::If(node) => {
                    self.appended_lists(&node.body, depth + 1, lists);
                    self.appended_lists(&node.orelse, depth + 1, lists);
                }
                _ => {}
            }
        }
    }

    fn appends_to(&self, body: &[Stmt], list: &str, depth: usize) -> usize {
        if depth > MAX_HOOK_DEPTH {
            return 0;
        }
        body.iter()
            .map(|stmt| match stmt {
                Stmt::Expr(node) => usize::from(self.appends_item(&node.value) == Some(list)),
                Stmt::If(node) => {
                    self.appends_to(&node.body, list, depth + 1)
                        + self.appends_to(&node.orelse, list, depth + 1)
                }
                _ => 0,
            })
            .sum()
    }

    /// Whether every item the conditions of `body` do not single out reaches
    /// `list.append(item)`.
    fn keeps(&mut self, body: &[Stmt], list: &str, depth: usize) -> bool {
        if depth > MAX_HOOK_DEPTH {
            return false;
        }
        for stmt in body {
            match stmt {
                Stmt::Expr(node) if self.appends_item(&node.value) == Some(list) => return true,
                Stmt::If(node) => {
                    // The branches an item that is not singled out may take.
                    let branches: Vec<&[Stmt]> = if self.positive(&node.test, depth + 1) {
                        vec![&node.orelse]
                    } else if self.negative(&node.test, depth + 1) {
                        vec![&node.body]
                    } else {
                        vec![&node.body, &node.orelse]
                    };
                    let kept = branches
                        .iter()
                        .filter(|branch| self.keeps(branch, list, depth + 1))
                        .count();
                    if kept == branches.len() {
                        return true;
                    }
                    if branches.iter().any(|branch| skips_rest(branch, 0)) {
                        return false;
                    }
                }
                Stmt::Continue(_) => return false,
                _ => {}
            }
        }
        false
    }

    /// Whether `expr` reads the collected list or builds a comprehension.
    fn reads_items(&self, expr: &Expr) -> bool {
        let text = slice(self.source, expr.range());
        matches!(
            expr,
            Expr::ListComp(_) | Expr::SetComp(_) | Expr::GeneratorExp(_) | Expr::DictComp(_)
        ) || !matches!(expr, Expr::Name(_)) && text.contains("items")
    }

    /// An action inside a positive guard: a method call on the item, on the
    /// collected list (`items.remove(item)`), or on the config hook. A
    /// method of the item other than adding a mark is not read.
    fn action(&mut self, expr: &Expr, depth: usize) {
        let Expr::Call(call) = expr else {
            self.unread = true;
            return;
        };
        if let Expr::Attribute(attribute) = call.func.as_ref()
            && self.mentions_item(&attribute.value, depth)
            && !matches!(attribute.attr.as_str(), "add_marker" | "applymarker")
        {
            self.unread = true;
        }
    }

    /// Whether `test` selects only items it names: an `==` or `in`
    /// comparison of an item field with string literals, a mark lookup by a
    /// literal name, or an `or` of those. An `and` with one such operand
    /// selects a subset of it.
    fn positive(&mut self, test: &Expr, depth: usize) -> bool {
        self.singles_out(test, true, depth)
    }

    /// Whether every item for which `test` is false is one it names:
    /// `"slow" not in item.keywords`, `item.get_closest_marker("x") is None`.
    fn negative(&mut self, test: &Expr, depth: usize) -> bool {
        self.singles_out(test, false, depth)
    }

    /// Whether `test` having the truth value `holds` singles out items.
    fn singles_out(&mut self, test: &Expr, holds: bool, depth: usize) -> bool {
        if depth > MAX_HOOK_DEPTH {
            return false;
        }
        let next = depth + 1;
        match test {
            Expr::UnaryOp(node) if matches!(node.op, ast::UnaryOp::Not) => {
                self.singles_out(&node.operand, !holds, next)
            }
            Expr::BoolOp(node) => {
                // `a or b` holds when either does, and is false when both are.
                if matches!(node.op, ast::BoolOp::Or) == holds {
                    node.values
                        .iter()
                        .all(|value| self.singles_out(value, holds, next))
                } else {
                    let mut any = false;
                    for value in &node.values {
                        if self.mentions_item(value, next) {
                            any |= self.singles_out(value, holds, next);
                        }
                    }
                    any
                }
            }
            Expr::Compare(compare) => {
                let [op] = compare.ops.as_slice() else {
                    return false;
                };
                let [right] = compare.comparators.as_slice() else {
                    return false;
                };
                let left = compare.left.as_ref();
                if matches!(op, ast::CmpOp::Is | ast::CmpOp::IsNot) {
                    return matches!(right, Expr::Constant(node) if node.value.is_none())
                        && matches!(op, ast::CmpOp::IsNot) == holds
                        && self.closest_marker(left);
                }
                let matches_name = match op {
                    ast::CmpOp::Eq | ast::CmpOp::In => holds,
                    ast::CmpOp::NotEq | ast::CmpOp::NotIn => !holds,
                    _ => false,
                };
                if !matches_name {
                    return false;
                }
                let (field, literals) = match (self.item_field(left), self.item_field(right)) {
                    (Some(field), None) => (field, literal_strings(right)),
                    (None, Some(field)) => (field, literal_strings(left)),
                    _ => return false,
                };
                match literals {
                    Some(names) if !names.is_empty() => {
                        self.found
                            .extend(names.into_iter().map(|text| Selector { text, field }));
                        true
                    }
                    _ => false,
                }
            }
            Expr::Call(call) if holds => {
                // `any(item.iter_markers("x"))`; the iterator alone is always true.
                match (call.func.as_ref(), call.args.as_slice()) {
                    (Expr::Name(name), [inner])
                        if matches!(name.id.as_str(), "any" | "list" | "tuple")
                            && call.keywords.is_empty() =>
                    {
                        self.marker_lookup(inner, "iter_markers")
                    }
                    _ => self.closest_marker(test),
                }
            }
            _ => false,
        }
    }

    fn closest_marker(&mut self, expr: &Expr) -> bool {
        self.marker_lookup(expr, "get_closest_marker")
    }

    /// `item.<method>("x")`, whose mark name is then a selector.
    fn marker_lookup(&mut self, expr: &Expr, method: &str) -> bool {
        let Expr::Call(call) = expr else {
            return false;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return false;
        };
        let [name] = call.args.as_slice() else {
            return false;
        };
        if !self.is_item(&attribute.value)
            || attribute.attr.as_str() != method
            || !call.keywords.is_empty()
        {
            return false;
        }
        let Some(text) = string_constant(name) else {
            return false;
        };
        self.found.push(Selector {
            text,
            field: Field::Mark,
        });
        true
    }

    fn is_item(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Name(name) if self.item_names.iter().any(|item| item == name.id.as_str()))
    }

    /// `item.name`, `item.nodeid`, `item.originalname` or `item.keywords`.
    fn item_field(&self, expr: &Expr) -> Option<Field> {
        match expr {
            Expr::Attribute(attribute) if self.is_item(&attribute.value) => {
                match attribute.attr.as_str() {
                    "keywords" => Some(Field::Keyword),
                    // A path (`item.fspath`) includes directories above the
                    // project and is not read.
                    "name" | "nodeid" | "originalname" => Some(Field::Name),
                    _ => None,
                }
            }
            _ => None,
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
                    || node
                        .keywords
                        .iter()
                        .any(|keyword| self.mentions_item(&keyword.value, next))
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
            Expr::IfExp(node) => {
                self.mentions_item(&node.test, next)
                    || self.mentions_item(&node.body, next)
                    || self.mentions_item(&node.orelse, next)
            }
            Expr::Tuple(node) => node.elts.iter().any(|e| self.mentions_item(e, next)),
            Expr::List(node) => node.elts.iter().any(|e| self.mentions_item(e, next)),
            _ => false,
        }
    }
}

/// `<value>` of `items[:] = <value>`.
fn replaces_collected_list(node: &ast::StmtAssign) -> Option<&Expr> {
    let [Expr::Subscript(target)] = node.targets.as_slice() else {
        return None;
    };
    (matches!(target.value.as_ref(), Expr::Name(name) if name.id.as_str() == "items")
        && full_slice(&target.slice))
    .then_some(node.value.as_ref())
}

/// Whether `stmt` is `list = []`, alone or in `keep, drop = [], []`.
fn makes_empty_list(stmt: &Stmt, list: &str) -> bool {
    let Stmt::Assign(node) = stmt else {
        return false;
    };
    let empty = |target: &Expr, value: &Expr| {
        matches!(target, Expr::Name(name) if name.id.as_str() == list)
            && matches!(value, Expr::List(value) if value.elts.is_empty())
    };
    match (node.targets.as_slice(), node.value.as_ref()) {
        ([Expr::Tuple(names)], Expr::Tuple(values)) if names.elts.len() == values.elts.len() => {
            names
                .elts
                .iter()
                .zip(&values.elts)
                .any(|(target, value)| empty(target, value))
        }
        ([target], value) => empty(target, value),
        _ => false,
    }
}

/// How often `stmt`, or an `if` around it, is `items[:] = list`.
fn list_replacements(stmt: &Stmt, list: &str, depth: usize) -> usize {
    match stmt {
        Stmt::Assign(node) => usize::from(matches!(
            replaces_collected_list(node),
            Some(Expr::Name(name)) if name.id.as_str() == list
        )),
        Stmt::If(node) if depth <= MAX_HOOK_DEPTH => node
            .body
            .iter()
            .chain(&node.orelse)
            .map(|inner| list_replacements(inner, list, depth + 1))
            .sum(),
        _ => 0,
    }
}

/// Whether a loop body may end the loop before its last item.
fn leaves_loop(body: &[Stmt], depth: usize) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::If(node) => {
            depth > MAX_HOOK_DEPTH
                || leaves_loop(&node.body, depth + 1)
                || leaves_loop(&node.orelse, depth + 1)
        }
        Stmt::Expr(_) | Stmt::Assign(_) | Stmt::Pass(_) | Stmt::Continue(_) => false,
        _ => true,
    })
}

/// Whether a branch may go on to the next item.
fn skips_rest(body: &[Stmt], depth: usize) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::If(node) => {
            depth > MAX_HOOK_DEPTH
                || skips_rest(&node.body, depth + 1)
                || skips_rest(&node.orelse, depth + 1)
        }
        Stmt::Continue(_) => true,
        _ => false,
    })
}

/// `config.hook.pytest_deselected(items=drop)`: it tells the plugins, and
/// changes no list.
fn notifies_deselection(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(call)
        if matches!(call.func.as_ref(), Expr::Attribute(attribute)
            if attribute.attr.as_str() == "pytest_deselected")
            && call.args.is_empty()
            && matches!(call.keywords.as_slice(), [only] if matches!(only.value, Expr::Name(_))))
}

/// An `add_marker`/`applymarker` call of an ordinary literal mark, which
/// may stand outside a guard.
fn ordinary_mark_literal_call(text: &str) -> bool {
    ["add_marker", "applymarker"].iter().any(|method| {
        text.find(method).is_some_and(|at| {
            text[at + method.len()..]
                .trim_start()
                .strip_prefix('(')
                .and_then(call_argument)
                .is_some_and(ordinary_mark_literal)
        })
    }) && !adds_unread_mark(text)
}

/// The strings of a string literal or of a tuple, list or set literal that
/// holds only strings.
fn literal_strings(expr: &Expr) -> Option<Vec<String>> {
    let elements = match expr {
        Expr::Tuple(node) => &node.elts,
        Expr::List(node) => &node.elts,
        Expr::Set(node) => &node.elts,
        other => return string_constant(other).map(|text| vec![text]),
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
