//! Which tests of a file may carry one pytest keyword (#15635).
//!
//! `'slow' not in item.keywords` removes an item whose keywords hold `slow`:
//! a mark on the test, its class or its module, the test's or class's own
//! name, or a folder or file name on its path. This read looks for such a sign
//! and keeps a test's credit when the project gives none. A marker it cannot
//! follow inside the project counts as a sign.
//!
//! `-k slow` asks the wider question (#17966): whether a mark, an attribute or
//! a parametrize id may *contain* the word, whatever its case.
//!
//! Named limits: keywords an installed plugin or a third-party decorator adds,
//! and parameter ids of a conftest fixture.

use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Nested expressions, aliases and base classes followed before a marker
/// counts as unresolved.
const MAX_DEPTH: usize = 12;

/// Imported markers and project functions read for one test file before the
/// rest count as unresolved.
const MAX_FOLLOWED: usize = 64;

/// What a name of a module was read to give: the module, the name and its
/// member, or the place of a function's text.
type Seen = BTreeMap<(PathBuf, String), Option<bool>>;

/// The tests of one file that may carry the keyword.
#[derive(Default)]
pub(super) struct Carriers {
    every_test: bool,
    tests: BTreeSet<String>,
    /// The classes that carry it, for a test a class inherits.
    classes: BTreeSet<String>,
}

impl Carriers {
    fn all() -> Self {
        Self {
            every_test: true,
            tests: BTreeSet::new(),
            classes: BTreeSet::new(),
        }
    }

    pub(super) fn contains(&self, qualified_name: &str) -> bool {
        self.every_test
            || self.tests.contains(qualified_name)
            || qualified_name
                .rsplit_once('.')
                .is_some_and(|(class, _)| self.classes.contains(class))
    }

    /// Whether a test named `name` in any class of the file may carry it.
    pub(super) fn contains_member(&self, name: &str) -> bool {
        self.every_test
            || self
                .tests
                .iter()
                .any(|test| test.rsplit('.').next() == Some(name))
    }

    /// Read the tests of `file`, a path relative to the workspace `root`.
    pub(super) fn read(root: &Path, file: &Path, keyword: &str) -> Self {
        if path_names(root, file, keyword) {
            return Self::all();
        }
        Self::read_as(root, file, keyword, false)
    }

    /// Read the tests that may carry a mark, an attribute or a parametrize id
    /// that contains `word`, in any case (#17966). The names of the test, of
    /// its classes and of its file are the caller's to compare.
    pub(super) fn read_containing(root: &Path, file: &Path, word: &str) -> Self {
        Self::read_as(root, file, &word.to_lowercase(), true)
    }

    fn read_as(root: &Path, file: &Path, keyword: &str, partial: bool) -> Self {
        if package_marks(root, file) {
            return Self::all();
        }
        let Ok(source) = crate::analysis::committed_source::read_text_at(&root.join(file)) else {
            return Self::all();
        };
        let Ok(ast::Mod::Module(module)) = super::source_facts::parse_module_result(file, &source)
        else {
            return Self::all();
        };
        let followed = Cell::new(0);
        let seen = RefCell::new(Seen::new());
        let mut reader = Reader {
            root,
            file,
            keyword,
            partial,
            followed: &followed,
            seen: &seen,
            source: &source,
            bindings: BTreeMap::new(),
            stars: Vec::new(),
        };
        reader.bind(&module.body);
        if reader.body_marks(&module.body, 0) {
            return Self::all();
        }
        let mut carriers = Self::default();
        reader.collect(&module.body, "", false, &mut carriers);
        carriers
    }
}

/// Whether the root folder, a folder of `file` or the file itself has the
/// keyword's name. Older pytest names a package or module by its whole path.
fn path_names(root: &Path, file: &Path, keyword: &str) -> bool {
    let relative = file.to_string_lossy().replace('\\', "/");
    root.file_name().is_some_and(|name| name == keyword)
        || relative == keyword
        || relative.ends_with(&format!("/{keyword}"))
        || relative.starts_with(&format!("{keyword}/"))
        || relative.contains(&format!("/{keyword}/"))
}

/// Whether a package above `file` declares marks: before pytest 8 a package's
/// `pytestmark` reaches its tests.
fn package_marks(root: &Path, file: &Path) -> bool {
    file.ancestors().skip(1).any(|dir| {
        crate::analysis::committed_source::read_text_at(&root.join(dir).join("__init__.py"))
            .is_ok_and(|text| text.contains("pytestmark"))
    })
}

/// Whether `source`, a conftest or a plugin module of the project, can add
/// `keyword` to a collected item. An `add_marker` call that names another mark
/// cannot, unless the tokenizer cannot read the module (#22134).
pub(super) fn may_add_keyword(source: &str, keyword: &str) -> bool {
    if ["keywords[", "keywords.update", "extra_keyword_matches"]
        .iter()
        .any(|write| source.contains(write))
    {
        return true;
    }
    if !source.contains("add_marker") {
        return false;
    }
    // Stop at the first error: at the end of a text with an open bracket the
    // tokenizer returns the same error for ever.
    let Ok(tokens) = lex(source, Mode::Module)
        .map(|token| token.map(|(token, _)| token))
        .collect::<Result<Vec<_>, _>>()
    else {
        return true;
    };
    (0..tokens.len())
        .filter(|index| name_of(&tokens, *index) == Some("add_marker"))
        .any(|index| {
            if tokens.get(index + 1) != Some(&Tok::Lpar) {
                return true;
            }
            let argument = index + 2;
            if let Some(Tok::String { value, .. }) = tokens.get(argument) {
                return value == keyword;
            }
            if let Some(mark) = pytest_mark(&tokens, argument) {
                return mark == keyword;
            }
            // `skip = pytest.mark.skip(...)`, then `item.add_marker(skip)`.
            let Some(name) = name_of(&tokens, argument) else {
                return true;
            };
            let mut values = (0..tokens.len())
                .filter(|index| {
                    name_of(&tokens, *index) == Some(name)
                        && tokens.get(index + 1) == Some(&Tok::Equal)
                })
                .map(|index| pytest_mark(&tokens, index + 2))
                .peekable();
            values.peek().is_none() || values.any(|mark| mark.is_none_or(|mark| mark == keyword))
        })
}

fn name_of(tokens: &[Tok], index: usize) -> Option<&str> {
    match tokens.get(index) {
        Some(Tok::Name { name }) => Some(name),
        _ => None,
    }
}

/// `slow` when `pytest.mark.slow` starts at `index`.
fn pytest_mark(tokens: &[Tok], index: usize) -> Option<&str> {
    let dotted =
        tokens.get(index + 1) == Some(&Tok::Dot) && tokens.get(index + 3) == Some(&Tok::Dot);
    (dotted
        && name_of(tokens, index) == Some("pytest")
        && name_of(tokens, index + 2) == Some("mark"))
    .then(|| name_of(tokens, index + 4))
    .flatten()
}

/// What a module-level name of the test file stands for.
enum Binding<'a> {
    /// `import a.b` or `from a.b import member`: the module path with its
    /// leading dots, and the member.
    Import {
        module: String,
        member: Option<&'a str>,
    },
    Value(&'a Expr),
    Function(TextRange),
    Class(&'a ast::StmtClassDef),
}

struct Reader<'a> {
    root: &'a Path,
    file: &'a Path,
    keyword: &'a str,
    /// Whether a longer word that contains the keyword, in any case, counts.
    partial: bool,
    followed: &'a Cell<usize>,
    /// What was followed already, so that many tests behind one decorator
    /// read it once.
    seen: &'a RefCell<Seen>,
    source: &'a str,
    bindings: BTreeMap<&'a str, Vec<Binding<'a>>>,
    /// The project modules a star import reads, with their leading dots.
    stars: Vec<String>,
}

impl<'a> Reader<'a> {
    fn bind(&mut self, body: &'a [Stmt]) {
        for stmt in body {
            match stmt {
                Stmt::Import(node) => {
                    for alias in &node.names {
                        let module = alias.name.as_str();
                        let root = module.split('.').next().unwrap_or(module);
                        let name = alias.asname.as_ref().map_or(root, |name| name.as_str());
                        self.add(
                            name,
                            Binding::Import {
                                module: module.to_owned(),
                                member: None,
                            },
                        );
                    }
                }
                Stmt::ImportFrom(node) => {
                    let dots = node.level.as_ref().map_or(0, |level| level.to_usize());
                    let module = node.module.as_ref().map_or("", |module| module.as_str());
                    for alias in &node.names {
                        let member = alias.name.as_str();
                        if member == "*" {
                            let module = format!("{}{module}", ".".repeat(dots));
                            if project_module(self.root, self.file, &module).is_some() {
                                self.stars.push(module);
                            }
                            continue;
                        }
                        let name = alias.asname.as_ref().map_or(member, |name| name.as_str());
                        self.add(
                            name,
                            Binding::Import {
                                module: format!("{}{module}", ".".repeat(dots)),
                                member: Some(member),
                            },
                        );
                    }
                }
                Stmt::Assign(node) => {
                    for target in &node.targets {
                        if let Expr::Name(name) = target {
                            self.add(name.id.as_str(), Binding::Value(&node.value));
                        }
                    }
                }
                Stmt::AnnAssign(node) => {
                    if let (Expr::Name(name), Some(value)) = (&*node.target, &node.value) {
                        self.add(name.id.as_str(), Binding::Value(value));
                    }
                }
                Stmt::FunctionDef(node) => {
                    self.add(node.name.as_str(), Binding::Function(node.range));
                }
                Stmt::AsyncFunctionDef(node) => {
                    self.add(node.name.as_str(), Binding::Function(node.range));
                }
                Stmt::ClassDef(node) => self.add(node.name.as_str(), Binding::Class(node)),
                _ => {
                    for inner in nested_blocks(stmt) {
                        self.bind(inner);
                    }
                }
            }
        }
    }

    /// Whether `text`, the name of a mark, an attribute or a row, is the
    /// keyword.
    fn is_keyword(&self, text: &str) -> bool {
        if self.partial {
            text.to_lowercase().contains(self.keyword)
        } else {
            text == self.keyword
        }
    }

    /// Whether `text`, a piece of source, spells the keyword.
    fn spells_keyword(&self, text: &str) -> bool {
        if self.partial {
            text.to_lowercase().contains(self.keyword)
        } else {
            text.contains(self.keyword)
        }
    }

    fn add(&mut self, name: &'a str, binding: Binding<'a>) {
        self.bindings.entry(name).or_default().push(binding);
    }

    /// Whether a module or class body may set the keyword on tests in it
    /// without a decorator: `pytestmark`, also imported or stored on a function
    /// or class, a mark called on a test, a fixture parameter's id, or an
    /// attribute of the keyword's name stored on a function (pytest copies
    /// those).
    fn body_marks(&self, body: &[Stmt], depth: usize) -> bool {
        body.iter().any(|stmt| {
            match stmt {
            Stmt::Assign(node) => {
                node.targets.iter().any(|target| {
                    matches!(target, Expr::Attribute(node) if self.is_keyword(node.attr.as_str()))
                }) || ((node.targets.iter().any(is_pytestmark) || self.takes_definition(&node.value))
                    && self.may_mark(&node.value, depth))
            }
            Stmt::AnnAssign(node) => {
                is_pytestmark(&node.target)
                    && node
                        .value
                        .as_ref()
                        .is_some_and(|value| self.may_mark(value, depth))
            }
            Stmt::AugAssign(node) => {
                is_pytestmark(&node.target) && self.may_mark(&node.value, depth)
            }
            Stmt::Expr(node) => match &*node.value {
                // `pytestmark.append(pytest.mark.slow)`, `pytest.mark.slow(test_a)`
                Expr::Call(_) => self.may_mark(&node.value, depth),
                _ => false,
            },
            Stmt::ImportFrom(node) => node.names.iter().any(|alias| {
                let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                bound.as_str() == "pytestmark"
                    || (alias.name.as_str() == "*"
                        && self
                            .stars
                            .iter()
                            .any(|module| self.lookup(module, None, Some("pytestmark"), depth + 1) == Some(true)))
            }),
            Stmt::FunctionDef(node) => self.fixture_ids(&node.decorator_list, depth),
            Stmt::AsyncFunctionDef(node) => self.fixture_ids(&node.decorator_list, depth),
            _ => nested_blocks(stmt)
                .into_iter()
                .any(|inner| self.body_marks(inner, depth)),
        }
        })
    }

    /// Whether `expr` is a call that is handed a function or class of this file,
    /// as in `test_a = pytest.mark.slow(test_a)`.
    fn takes_definition(&self, expr: &Expr) -> bool {
        let Expr::Call(call) = expr else {
            return false;
        };
        call.args.iter().any(|value| {
            matches!(value, Expr::Name(node) if self
                .bindings
                .get(node.id.as_str())
                .is_some_and(|bindings| bindings
                    .iter()
                    .any(|binding| matches!(binding, Binding::Function(_) | Binding::Class(_)))))
        })
    }

    /// Whether `@fixture(params=.., ids=..)` may name a parameter after the
    /// keyword: pytest adds each parameter's id to the keywords.
    fn fixture_ids(&self, decorators: &[Expr], depth: usize) -> bool {
        decorators.iter().any(|decorator| match decorator {
            Expr::Call(call) => call.keywords.iter().any(|keyword| {
                keyword
                    .arg
                    .as_ref()
                    .is_some_and(|name| matches!(name.as_str(), "params" | "ids"))
                    && self.rows_mark(&keyword.value, depth + 1)
            }),
            _ => false,
        })
    }

    fn collect(&self, body: &[Stmt], prefix: &str, inherited: bool, carriers: &mut Carriers) {
        for stmt in body {
            let (name, decorators) = match stmt {
                Stmt::FunctionDef(node) => (node.name.as_str(), &node.decorator_list),
                Stmt::AsyncFunctionDef(node) => (node.name.as_str(), &node.decorator_list),
                Stmt::ClassDef(node) => {
                    let carries = inherited || self.class_marks(node, 0);
                    if carries {
                        carriers.classes.insert(format!("{prefix}{}", node.name));
                    }
                    let prefix = format!("{prefix}{}.", node.name);
                    self.collect(&node.body, &prefix, carries, carriers);
                    continue;
                }
                _ => {
                    for inner in nested_blocks(stmt) {
                        self.collect(inner, prefix, inherited, carriers);
                    }
                    continue;
                }
            };
            // A parametrized item is named `test_a[row]`.
            let own_name = !self.partial && self.keyword.split('[').next() == Some(name);
            if inherited || own_name || decorators.iter().any(|mark| self.may_mark(mark, 0)) {
                carriers.tests.insert(format!("{prefix}{name}"));
            }
        }
    }

    fn class_marks(&self, class: &ast::StmtClassDef, depth: usize) -> bool {
        depth > MAX_DEPTH
            || (!self.partial && class.name.as_str() == self.keyword)
            || class
                .decorator_list
                .iter()
                .chain(&class.bases)
                .any(|expr| self.may_mark(expr, depth + 1))
            || self.body_marks(&class.body, depth + 1)
    }

    /// Whether a decorator, a `pytestmark` value or a base class may put the
    /// keyword on a test.
    fn may_mark(&self, expr: &Expr, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return true;
        }
        let any = |values: &[Expr]| values.iter().any(|value| self.may_mark(value, depth + 1));
        match expr {
            Expr::Attribute(node) if self.is_mark_namespace(&node.value, depth) => {
                self.is_keyword(node.attr.as_str())
            }
            Expr::Attribute(node) => match root_name(&node.value) {
                Some(root) => self.name_marks(root, Some(node.attr.as_str()), depth),
                None => self.member_marks(&node.value, node.attr.as_str(), depth + 1),
            },
            Expr::Name(node) => self.name_marks(node.id.as_str(), None, depth),
            Expr::Call(call) => self.call_marks(call, depth),
            Expr::List(node) => any(&node.elts),
            Expr::Tuple(node) => any(&node.elts),
            Expr::Set(node) => any(&node.elts),
            Expr::Starred(node) => self.may_mark(&node.value, depth + 1),
            Expr::Subscript(node) => self.may_mark(&node.value, depth + 1),
            Expr::BinOp(node) => {
                self.may_mark(&node.left, depth + 1) || self.may_mark(&node.right, depth + 1)
            }
            Expr::IfExp(node) => {
                self.may_mark(&node.body, depth + 1) || self.may_mark(&node.orelse, depth + 1)
            }
            Expr::BoolOp(node) => any(&node.values),
            Expr::Constant(_) => self.partial && self.constant_is_keyword(expr),
            _ => self.text_marks(expr.range(), depth + 1),
        }
    }

    fn call_marks(&self, call: &ast::ExprCall, depth: usize) -> bool {
        // `getattr(pytest.mark, name)` and `with_marks("slow")` take the
        // keyword as data.
        let marker = matches!(&*call.func, Expr::Attribute(node) if self.is_mark_namespace(&node.value, depth));
        let is_getattr = matches!(&*call.func, Expr::Name(node) if node.id.as_str() == "getattr");
        if is_getattr
            && call
                .args
                .first()
                .is_some_and(|value| self.is_mark_namespace(value, depth))
        {
            return call
                .args
                .get(1)
                .and_then(string_literal)
                .is_none_or(|name| self.is_keyword(name));
        }
        let values = call
            .args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value));
        if marker {
            // A row can carry its own mark or be named after the keyword:
            // `parametrize("n", [pytest.param(1, marks=pytest.mark.slow)])`.
            let names = call.args.len().min(1);
            let values = call.args.iter().skip(names).chain(
                call.keywords
                    .iter()
                    .filter(|keyword| {
                        keyword
                            .arg
                            .as_ref()
                            .is_none_or(|name| name.as_str() != "argnames")
                    })
                    .map(|keyword| &keyword.value),
            );
            return self.may_mark(&call.func, depth + 1)
                || (is_parametrize(&call.func)
                    && ((self.partial && self.names_rows(call))
                        || values
                            .into_iter()
                            .any(|value| self.rows_mark(value, depth + 1))));
        }
        self.may_mark(&call.func, depth + 1)
            || values.into_iter().any(|value| match string_literal(value) {
                Some(text) => self.is_keyword(text),
                None => self.may_mark(value, depth + 1),
            })
    }

    /// Whether a constant gives a row the keyword's name: pytest writes a
    /// number, a truth value and `None` as they print.
    fn constant_is_keyword(&self, expr: &Expr) -> bool {
        let Expr::Constant(node) = expr else {
            return false;
        };
        match &node.value {
            ast::Constant::Str(text) => {
                self.is_keyword(text)
                    // `\xe9`, `\u4e2d`: the id spells the escape.
                    || (self.partial && !text.chars().all(|ch| matches!(ch, ' '..='~')))
            }
            _ if !self.partial => false,
            ast::Constant::Bool(value) => self.is_keyword(&value.to_string()),
            ast::Constant::None => self.is_keyword("none"),
            // A name of letters is in no whole number.
            ast::Constant::Int(_) => !self
                .keyword
                .chars()
                .all(|ch| ch.is_alphabetic() || ch == '_'),
            ast::Constant::Ellipsis => false,
            // `1e+20`, `inf`, `nan`, `1j`, bytes.
            _ => true,
        }
    }

    /// Whether a row may be named after the argument (`case0`), by an id
    /// function, or by an argument list this reader cannot spell out.
    fn names_rows(&self, call: &ast::ExprCall) -> bool {
        let argument_names = call.args.first().or_else(|| {
            let mut keywords = call.keywords.iter();
            keywords
                .find(|keyword| keyword.arg.as_deref() == Some("argnames"))
                .map(|keyword| &keyword.value)
        });
        argument_names.is_none_or(|names| match names {
            Expr::Constant(_) => self.constant_is_keyword(names),
            Expr::List(node) => node.elts.iter().any(|name| self.unlike_a_literal(name)),
            Expr::Tuple(node) => node.elts.iter().any(|name| self.unlike_a_literal(name)),
            _ => true,
        })
    }

    fn unlike_a_literal(&self, expr: &Expr) -> bool {
        !matches!(expr, Expr::Constant(_)) || self.constant_is_keyword(expr)
    }

    /// Whether the rows a call gives may hold the keyword: `make_rows()`.
    /// `Decimal("2")` and `range(2, 4)` build no `pytest.param`.
    fn called_rows(&self, call: &ast::ExprCall, depth: usize) -> bool {
        let is_param = match &*call.func {
            Expr::Attribute(node) => node.attr.as_str() == "param",
            Expr::Name(node) => node.id.as_str() == "param",
            _ => false,
        };
        if is_param {
            return false;
        }
        // What a call returns may name its row in any way.
        let counts = matches!(&*call.func, Expr::Name(node) if node.id.as_str() == "range")
            && !self.bindings.contains_key("range");
        (self.partial && !counts)
            || (!self.builds_object(&call.func, depth) && self.may_mark(&call.func, depth + 1))
    }

    /// Whether `func` is a class of the project, so that the row is an object
    /// of that class (#23303). The object is no `pytest.param`, and a mark of
    /// its class or of a base says nothing about the test. A `__new__` or a
    /// metaclass of a base is not read.
    fn builds_object(&self, func: &Expr, depth: usize) -> bool {
        match func {
            Expr::Name(node) => self.names_class(node.id.as_str(), None, depth + 1),
            Expr::Attribute(node) => match &*node.value {
                Expr::Name(root) => {
                    self.names_class(root.id.as_str(), Some(node.attr.as_str()), depth + 1)
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether every binding of `name`, or of its `member`, is a class whose
    /// call gives an object of it.
    fn names_class(&self, name: &str, member: Option<&str>, depth: usize) -> bool {
        let Some(bindings) = self.bindings.get(name) else {
            return false;
        };
        bindings.iter().all(|binding| match (binding, member) {
            (Binding::Class(class), None) => builds_own_object(class),
            (
                Binding::Import {
                    module,
                    member: Some(class),
                },
                None,
            ) => self.module_names_class(module, class, depth),
            (
                Binding::Import {
                    module,
                    member: Some(inner),
                },
                Some(class),
            ) => self.module_names_class(&joined(module, inner), class, depth),
            // `import a.b` binds `a`, not `a.b`.
            (
                Binding::Import {
                    module,
                    member: None,
                },
                Some(class),
            ) if !module.starts_with(&format!("{name}.")) => {
                self.module_names_class(module, class, depth)
            }
            _ => false,
        })
    }

    fn module_names_class(&self, module: &str, name: &str, depth: usize) -> bool {
        let Some(path) = project_module(self.root, self.file, module) else {
            return false;
        };
        let key = (path.clone(), format!("{name}()"));
        if let Some(known) = self.seen.borrow().get(&key) {
            return *known == Some(true);
        }
        let class = depth <= MAX_DEPTH
            && self.follow()
            && self
                .read_module(&path, |reader| reader.names_class(name, None, depth + 1))
                .unwrap_or(false);
        self.seen.borrow_mut().insert(key, Some(class));
        class
    }

    /// Whether a name that no statement read here binds (a class's own
    /// constant, a loop variable) may hold the keyword.
    fn unbound_marks(&self, name: &str) -> bool {
        if super::call_failure::builtin(name) {
            return self.partial && self.is_keyword(name);
        }
        self.partial || self.spells_keyword(self.source)
    }

    /// Whether a parametrize argument holds a row marked with the keyword or
    /// named after it: a string value is its own id.
    fn rows_mark(&self, expr: &Expr, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return true;
        }
        let any = |values: &[Expr]| values.iter().any(|value| self.rows_mark(value, depth + 1));
        match expr {
            Expr::List(node) => any(&node.elts),
            Expr::Tuple(node) => any(&node.elts),
            Expr::Starred(node) => self.rows_mark(&node.value, depth + 1),
            Expr::BinOp(node) => {
                self.rows_mark(&node.left, depth + 1) || self.rows_mark(&node.right, depth + 1)
            }
            Expr::Name(node) => match self.bindings.get(node.id.as_str()) {
                None => self
                    .star_marks(node.id.as_str(), None, depth + 1)
                    .unwrap_or_else(|| self.unbound_marks(node.id.as_str())),
                Some(bindings) => bindings.iter().any(|binding| match binding {
                    Binding::Value(value) => self.rows_mark(value, depth + 1),
                    Binding::Import { module, member } => {
                        self.partial || self.import_marks(module, *member, None, depth + 1)
                    }
                    // The function or class itself is the row's value, and its
                    // name the id.
                    Binding::Function(_) | Binding::Class(_) => self.partial,
                }),
            },
            Expr::Call(call) => {
                call.keywords.iter().any(|keyword| {
                    keyword
                        .arg
                        .as_ref()
                        .is_none_or(|name| matches!(name.as_str(), "marks" | "id"))
                        && (self.may_mark(&keyword.value, depth + 1)
                            || self.constant_is_keyword(&keyword.value))
                }) || any(&call.args)
                    || self.called_rows(call, depth + 1)
            }
            Expr::Constant(_) => self.constant_is_keyword(expr),
            Expr::UnaryOp(node) => self.rows_mark(&node.operand, depth + 1),
            _ => self.partial || self.text_marks(expr.range(), depth + 1),
        }
    }

    /// Whether `name`, or `name.member`, may put the keyword on a test.
    fn name_marks(&self, name: &str, member: Option<&str>, depth: usize) -> bool {
        let Some(bindings) = self.bindings.get(name) else {
            // A builtin stays itself unless a star-imported module binds it.
            return self
                .star_marks(name, member, depth + 1)
                .unwrap_or(!self.stars.is_empty() && !super::call_failure::builtin(name));
        };
        bindings.iter().any(|binding| match binding {
            Binding::Import {
                module,
                member: imported,
            } => self.import_marks(module, *imported, member, depth + 1),
            Binding::Value(value) => match member {
                Some(member) => self.member_marks(value, member, depth + 1),
                None => self.may_mark(value, depth + 1),
            },
            Binding::Function(range) => self.text_marks(*range, depth + 1),
            Binding::Class(class) => match member {
                Some(member) => self.class_member_marks(class, member, depth + 1),
                None => self.class_marks(class, depth + 1),
            },
        })
    }

    /// Whether `name`, which a star import may bring in, may put the keyword on a
    /// test, or `None` when no star-imported module visibly binds it.
    fn star_marks(&self, name: &str, member: Option<&str>, depth: usize) -> Option<bool> {
        self.stars
            .iter()
            .filter_map(|module| self.lookup(module, member, Some(name), depth))
            .reduce(|one, other| one || other)
    }

    /// Whether the text of a project function or of another expression holds the
    /// keyword's name, or names a marker or function that may carry it.
    fn text_marks(&self, range: TextRange, depth: usize) -> bool {
        let place = format!(
            "{}..{}",
            usize::from(range.start()),
            usize::from(range.end())
        );
        let key = (self.file.to_path_buf(), place);
        if let Some(Some(known)) = self.seen.borrow().get(&key) {
            return *known;
        }
        let marks = self.unseen_text_marks(range, depth);
        self.seen.borrow_mut().insert(key, Some(marks));
        marks
    }

    fn unseen_text_marks(&self, range: TextRange, depth: usize) -> bool {
        let text = &self.source[range];
        if depth > MAX_DEPTH || !self.follow() || self.spells_keyword(text) {
            return true;
        }
        let names: BTreeSet<&str> = text
            .split(|char: char| !(crate::analysis::is_name_letter(char) || char == '_'))
            .collect();
        if !self.stars.is_empty()
            && names
                .iter()
                .filter(|name| !self.bindings.contains_key(*name))
                .any(|name| self.star_marks(name, None, depth + 1) == Some(true))
        {
            return true;
        }
        self.bindings
            .iter()
            .filter(|(name, _)| names.contains(*name))
            .any(|(name, bindings)| {
                let itself = bindings
                    .iter()
                    .all(|binding| matches!(binding, Binding::Function(other) if *other == range));
                !itself && self.name_marks(name, None, depth + 1)
            })
    }

    /// Whether `member` of the object `value` builds may put the keyword on a
    /// test.
    fn member_marks(&self, value: &Expr, member: &str, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return true;
        }
        match value {
            Expr::Name(node) => self.name_marks(node.id.as_str(), Some(member), depth),
            Expr::Call(call) => {
                self.call_marks(call, depth) || self.member_marks(&call.func, member, depth + 1)
            }
            _ => self.may_mark(value, depth),
        }
    }

    /// Whether `Marks.member` may put the keyword on a test. A member the class
    /// does not assign itself counts as a sign.
    fn class_member_marks(&self, class: &ast::StmtClassDef, member: &str, depth: usize) -> bool {
        let names =
            |target: &Expr| matches!(target, Expr::Name(node) if node.id.as_str() == member);
        let mut found = false;
        for stmt in &class.body {
            let marks = match stmt {
                Stmt::Assign(node) if node.targets.iter().any(names) => {
                    self.may_mark(&node.value, depth)
                }
                Stmt::FunctionDef(node) if node.name.as_str() == member => {
                    self.text_marks(node.range, depth)
                }
                _ => continue,
            };
            if marks {
                return true;
            }
            found = true;
        }
        !found
    }

    /// Count one marker followed; `false` once too many were.
    fn follow(&self) -> bool {
        self.followed.set(self.followed.get() + 1);
        self.followed.get() <= MAX_FOLLOWED
    }

    /// `pytest.mark`, `mark` from pytest, or a name bound to either.
    fn is_mark_namespace(&self, expr: &Expr, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match expr {
            Expr::Attribute(node) => node.attr.as_str() == "mark",
            Expr::Name(node) => self
                .bindings
                .get(node.id.as_str())
                .into_iter()
                .flatten()
                .any(|binding| match binding {
                    Binding::Import { member, .. } => *member == Some("mark"),
                    Binding::Value(value) => self.is_mark_namespace(value, depth + 1),
                    Binding::Function(_) | Binding::Class(_) => false,
                }),
            _ => false,
        }
    }

    /// Whether an imported marker or base class of the project may carry the
    /// keyword: `imported` from `module`, then its `attribute`. A module outside
    /// the project gives no sign, and a name that is not found counts as one.
    fn import_marks(
        &self,
        module: &str,
        imported: Option<&str>,
        attribute: Option<&str>,
        depth: usize,
    ) -> bool {
        if let Some(name) = imported {
            let submodule = joined(module, name);
            if project_module(self.root, self.file, &submodule).is_some() {
                return self
                    .lookup(&submodule, None, attribute, depth)
                    .unwrap_or(true);
            }
        }
        if project_module(self.root, self.file, module).is_none() {
            return false;
        }
        let member = imported.and(attribute);
        self.lookup(module, member, imported.or(attribute), depth)
            .unwrap_or(true)
    }

    /// Whether `name`, or its `member`, in the project's `module` may put the
    /// keyword on a test. `None` when the module does not bind the name.
    fn lookup(
        &self,
        module: &str,
        member: Option<&str>,
        name: Option<&str>,
        depth: usize,
    ) -> Option<bool> {
        let (path, name) = (project_module(self.root, self.file, module)?, name?);
        let key = (
            path.clone(),
            format!("{name}.{}", member.unwrap_or_default()),
        );
        if let Some(known) = self.seen.borrow().get(&key) {
            return *known;
        }
        let marks = self.unseen_lookup(path, member, name, depth);
        self.seen.borrow_mut().insert(key, marks);
        marks
    }

    fn unseen_lookup(
        &self,
        path: PathBuf,
        member: Option<&str>,
        name: &str,
        depth: usize,
    ) -> Option<bool> {
        let Ok(source) = crate::analysis::committed_source::read_text_at(&self.root.join(&path))
        else {
            return Some(true);
        };
        if !source.contains(name) && !source.contains("import *") {
            return None;
        }
        if depth > MAX_DEPTH || !self.follow() {
            return Some(true);
        }
        self.read_text(&path, &source, |reader| {
            if reader.bindings.contains_key(name) {
                return Some(reader.name_marks(name, member, depth));
            }
            reader.star_marks(name, member, depth + 1)
        })
        .unwrap_or(Some(true))
    }

    /// Ask a reader of the project file `path`, or `None` when it cannot be read.
    fn read_module<T>(&self, path: &Path, ask: impl FnOnce(&Reader) -> T) -> Option<T> {
        let source = crate::analysis::committed_source::read_text_at(&self.root.join(path)).ok()?;
        self.read_text(path, &source, ask)
    }

    fn read_text<T>(&self, path: &Path, source: &str, ask: impl FnOnce(&Reader) -> T) -> Option<T> {
        let Ok(ast::Mod::Module(module)) = super::source_facts::parse_module_result(path, source)
        else {
            return None;
        };
        let mut reader = Reader {
            root: self.root,
            file: path,
            keyword: self.keyword,
            partial: self.partial,
            followed: self.followed,
            seen: self.seen,
            source,
            bindings: BTreeMap::new(),
            stars: Vec::new(),
        };
        reader.bind(&module.body);
        Some(ask(&reader))
    }
}

/// Whether a call of `class` gives an object of it, as far as its own
/// statement tells: a decorator, a metaclass or `__new__` can give another.
fn builds_own_object(class: &ast::StmtClassDef) -> bool {
    class.decorator_list.is_empty()
        && class.keywords.is_empty()
        && !class
            .body
            .iter()
            .any(|stmt| matches!(stmt, Stmt::FunctionDef(node) if node.name.as_str() == "__new__"))
}

/// `pkg.marks` for `marks` in `pkg`, and `.marks` for `marks` in `.`.
fn joined(module: &str, name: &str) -> String {
    if module.is_empty() || module.ends_with('.') {
        format!("{module}{name}")
    } else {
        format!("{module}.{name}")
    }
}

/// The project file an import names, as pytest's import modes may find it: from
/// the workspace root, its `src`, or a folder above the test.
pub(super) fn project_module(root: &Path, file: &Path, module: &str) -> Option<PathBuf> {
    let name = module.trim_start_matches('.');
    let dots = module.len() - name.len();
    let path: PathBuf = name.split('.').filter(|part| !part.is_empty()).collect();
    let above = |base: &Path| {
        let whole = base.join(&path);
        let candidates = [whole.with_extension("py"), whole.join("__init__.py")];
        candidates
            .into_iter()
            .skip(usize::from(name.is_empty()))
            .find(|candidate| crate::analysis::committed_source::is_file_at(&root.join(candidate)))
    };
    if dots > 0 {
        return file.ancestors().nth(dots).and_then(above);
    }
    if name.is_empty() {
        return None;
    }
    file.ancestors()
        .skip(1)
        .chain(std::iter::once(Path::new("src")))
        .find_map(above)
}

fn is_pytestmark(expr: &Expr) -> bool {
    match expr {
        Expr::Name(node) => node.id.as_str() == "pytestmark",
        Expr::Attribute(node) => node.attr.as_str() == "pytestmark",
        _ => false,
    }
}

fn is_parametrize(func: &Expr) -> bool {
    matches!(func, Expr::Attribute(node) if node.attr.as_str() == "parametrize")
}

fn root_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(node) => Some(node.id.as_str()),
        Expr::Attribute(node) => root_name(&node.value),
        _ => None,
    }
}

fn string_literal(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(node) => node.value.as_str().map(String::as_str),
        _ => None,
    }
}

/// The blocks of a statement that share its scope.
fn nested_blocks(stmt: &Stmt) -> Vec<&[Stmt]> {
    match stmt {
        Stmt::If(node) => vec![&node.body, &node.orelse],
        Stmt::With(node) => vec![&node.body],
        Stmt::For(node) => vec![&node.body, &node.orelse],
        Stmt::While(node) => vec![&node.body, &node.orelse],
        Stmt::Try(node) => {
            let mut blocks: Vec<&[Stmt]> = vec![&node.body, &node.orelse, &node.finalbody];
            for ast::ExceptHandler::ExceptHandler(handler) in &node.handlers {
                blocks.push(&handler.body);
            }
            blocks
        }
        _ => Vec::new(),
    }
}
