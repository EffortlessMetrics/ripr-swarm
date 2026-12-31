//! Which `self.assertTrue` / `assertFalse` / `assertIs` calls can only reach
//! `unittest.TestCase`'s own methods (#13620, #17331).
//!
//! The receiver spelling alone proves nothing: a class in the call's MRO may
//! define its own `assertTrue`. The judgment is conservative and per class:
//!
//! - file-wide, no `def` of a guarded name and no assignment to one, anywhere
//!   (a mixin, a base or `setUp` could otherwise replace it); the file must
//!   also parse;
//! - per class, every base is `unittest.TestCase`, `TestCase` bound only by
//!   `from unittest import TestCase`, `object`, or an undecorated top-level
//!   class of this file, bound once, whose own bases pass the same rule; a
//!   class keyword (`metaclass=`) refuses.
//! - per class, neither its own name nor the name of a same-file base is
//!   handed on as a value (#17880): `helpers.soften(Mixin)` or
//!   `patched = [T]` gives code this scan cannot see the class object, and
//!   that code may install its own `assertTrue` on it. Naming the class as a
//!   base, constructing it (`T("test_x")`), reading a plain attribute
//!   (`T.LIMIT`) and `super(T, self)` hand nothing on. A decorated class,
//!   `type(..)` or `__class__` anywhere in the file, and text the lexer cannot
//!   follow to the end refuse too. Not covered: an instance handed on
//!   (`soften(T("test_x"))`), `cls` handed on from a classmethod, the module
//!   handed on (`sys.modules[__name__]`, `globals()`), and a class patched
//!   from another file.
//!
//! A call is judged by the innermost class statement that contains it, so a
//! mixin with an unseen base elsewhere in the file no longer refuses every
//! other class (#17331). A call outside any class (a module helper taking
//! `self`) keeps the earlier file-wide rule: every class in the file passes.

use super::super::bool_oracle::count_bindings;
use super::super::expr_full_name;
use super::super::related_tests::PythonHiddenCode;
use super::super::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
#[cfg(test)]
use std::cell::Cell;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Names whose definition or assignment anywhere in the file may replace or
/// intercept a stock assertion method. `__getattribute__` intercepts every
/// attribute read and `__init_subclass__` may rewrite subclasses.
const GUARDED: [&str; 6] = [
    "assertTrue",
    "assertFalse",
    "assertIs",
    "assertEqual",
    "__getattribute__",
    "__init_subclass__",
];

/// Bound on local base-class chains; a deeper chain refuses.
const MAX_BASE_DEPTH: usize = 16;

/// The per-class verdicts of one file.
#[derive(Debug, Default)]
pub(in crate::analysis::language::python) struct StockUnittestReceivers {
    /// Each class statement's byte span and verdict; `None` when the whole
    /// file refuses.
    classes: Option<Vec<(usize, usize, bool)>>,
}

impl StockUnittestReceivers {
    /// Whether a `self.assert*` call starting at `offset` reaches only the
    /// stock methods.
    pub(in crate::analysis::language::python) fn at(&self, offset: usize) -> bool {
        let Some(classes) = &self.classes else {
            return false;
        };
        classes
            .iter()
            .filter(|(start, end, _)| *start <= offset && offset < *end)
            .min_by_key(|(start, end, _)| end - start)
            .map_or_else(
                || classes.iter().all(|(_, _, stock)| *stock),
                |(_, _, stock)| *stock,
            )
    }
}

/// Scan one file's text; see the module documentation.
pub(in crate::analysis::language::python) fn stock_unittest_receivers(
    text: &str,
) -> StockUnittestReceivers {
    if rebinds_guarded_name(text) {
        return StockUnittestReceivers::default();
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<unittest receivers>"), text)
    else {
        return StockUnittestReceivers::default();
    };
    if binds_guarded_name_in_ast(&module.body) {
        return StockUnittestReceivers::default();
    }
    let scope = Scope::new(&module.body, text);
    let mut classes = Vec::new();
    collect_classes(&module.body, &scope, &mut classes);
    StockUnittestReceivers {
        classes: Some(classes),
    }
}

/// AST backstop for binding shapes the text screen misses (#17450 review):
/// any class body binding a guarded name (an import alias, a tuple or list
/// target, a `for` or `with` target, ...), and any attribute target naming a
/// guarded name anywhere (`Mixin.assertTrue, x = f, 1`). A module-level name
/// binding is not checked: `self.assertTrue` never reads a module global.
fn binds_guarded_name_in_ast(module: &[Stmt]) -> bool {
    GUARDED
        .iter()
        .any(|name| class_body_binds(module, name) || attribute_target_binds(module, name))
}

fn class_body_binds(body: &[Stmt], name: &str) -> bool {
    let mut found = false;
    for_each_nested_body(body, &mut |stmt| {
        if let Stmt::ClassDef(class) = stmt
            && count_bindings(&class.body, name) > 0
        {
            found = true;
        }
    });
    found
}

fn attribute_target_binds(body: &[Stmt], name: &str) -> bool {
    let mut found = false;
    for_each_nested_body(body, &mut |stmt| {
        let hit = match stmt {
            Stmt::Assign(assign) => assign
                .targets
                .iter()
                .any(|target| names_guarded_attribute(target, name)),
            Stmt::AugAssign(assign) => names_guarded_attribute(&assign.target, name),
            Stmt::AnnAssign(assign) => names_guarded_attribute(&assign.target, name),
            Stmt::Delete(delete) => delete
                .targets
                .iter()
                .any(|target| names_guarded_attribute(target, name)),
            Stmt::For(stmt) => names_guarded_attribute(&stmt.target, name),
            Stmt::AsyncFor(stmt) => names_guarded_attribute(&stmt.target, name),
            Stmt::With(stmt) => stmt.items.iter().any(|item| {
                item.optional_vars
                    .as_deref()
                    .is_some_and(|target| names_guarded_attribute(target, name))
            }),
            Stmt::AsyncWith(stmt) => stmt.items.iter().any(|item| {
                item.optional_vars
                    .as_deref()
                    .is_some_and(|target| names_guarded_attribute(target, name))
            }),
            _ => false,
        };
        found |= hit;
    });
    found
}

fn names_guarded_attribute(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Attribute(attribute) => attribute.attr.as_str() == name,
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .any(|elt| names_guarded_attribute(elt, name)),
        Expr::List(list) => list
            .elts
            .iter()
            .any(|elt| names_guarded_attribute(elt, name)),
        Expr::Starred(starred) => names_guarded_attribute(&starred.value, name),
        _ => false,
    }
}

/// Visit every statement at any depth.
fn for_each_nested_body(body: &[Stmt], visit: &mut dyn FnMut(&Stmt)) {
    for stmt in body {
        visit(stmt);
        match stmt {
            Stmt::ClassDef(class) => for_each_nested_body(&class.body, visit),
            Stmt::FunctionDef(function) => for_each_nested_body(&function.body, visit),
            Stmt::AsyncFunctionDef(function) => for_each_nested_body(&function.body, visit),
            Stmt::For(stmt) => {
                for_each_nested_body(&stmt.body, visit);
                for_each_nested_body(&stmt.orelse, visit);
            }
            Stmt::AsyncFor(stmt) => {
                for_each_nested_body(&stmt.body, visit);
                for_each_nested_body(&stmt.orelse, visit);
            }
            Stmt::While(stmt) => {
                for_each_nested_body(&stmt.body, visit);
                for_each_nested_body(&stmt.orelse, visit);
            }
            Stmt::If(stmt) => {
                for_each_nested_body(&stmt.body, visit);
                for_each_nested_body(&stmt.orelse, visit);
            }
            Stmt::With(stmt) => for_each_nested_body(&stmt.body, visit),
            Stmt::AsyncWith(stmt) => for_each_nested_body(&stmt.body, visit),
            Stmt::Try(stmt) => {
                for_each_nested_body(&stmt.body, visit);
                for handler in &stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    for_each_nested_body(&handler.body, visit);
                }
                for_each_nested_body(&stmt.orelse, visit);
                for_each_nested_body(&stmt.finalbody, visit);
            }
            Stmt::TryStar(stmt) => {
                for_each_nested_body(&stmt.body, visit);
                for handler in &stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    for_each_nested_body(&handler.body, visit);
                }
                for_each_nested_body(&stmt.orelse, visit);
                for_each_nested_body(&stmt.finalbody, visit);
            }
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    for_each_nested_body(&case.body, visit);
                }
            }
            _ => {}
        }
    }
}

/// Text-level and deliberately broad: a `def` of a guarded name, or an
/// assignment to one, bare (`assertTrue = ...`) or as an attribute
/// (`self.assertTrue = ...` in `setUp`).
fn rebinds_guarded_name(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        let line = line.strip_prefix("async ").unwrap_or(line);
        if let Some(rest) = line.strip_prefix("def ") {
            let rest = rest.trim_start();
            return GUARDED.iter().any(|name| {
                rest.strip_prefix(name).is_some_and(|after| {
                    !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
                })
            });
        }
        // A quoted guarded name, as in `setattr(Mixin, "assertTrue", f)`,
        // may rebind it out of the AST's sight.
        if GUARDED.iter().any(|name| {
            line.contains(&format!("\"{name}\"")) || line.contains(&format!("'{name}'"))
        }) {
            return true;
        }
        GUARDED.iter().any(|name| {
            line.match_indices(name).any(|(at, _)| {
                let before_ok = line[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'));
                let after = line[at + name.len()..].trim_start();
                before_ok
                    && (after.starts_with(':')
                        || (after.starts_with('=') && !after.starts_with("==")))
            })
        })
    })
}

/// Whether code outside comments and strings reaches a class object
/// through its own instance (`type(self)`, `self.__class__`, `__class__`),
/// which a class name does not show. File-wide and conservative.
fn reaches_class_without_name(text: &str) -> bool {
    let mut hidden = PythonHiddenCode::new(text);
    let mut spots: Vec<usize> = Vec::new();
    for (at, _) in text.match_indices("__class__") {
        spots.push(at);
    }
    // `type(self)`, with any whitespace around the parenthesis, including
    // line breaks inside brackets (`type(\n    self\n)`).
    for (at, _) in text.match_indices("type") {
        let rest = text[at + "type".len()..].trim_start();
        let Some(inner) = rest.strip_prefix('(') else {
            continue;
        };
        let inner = inner.trim_start();
        if inner.starts_with("self")
            && !inner["self".len()..].chars().next().is_some_and(is_word)
            && !text[..at].chars().next_back().is_some_and(is_word)
        {
            spots.push(at);
        }
    }
    spots.sort_unstable();
    spots.into_iter().any(|at| !hidden.hides(at))
}

struct Scope<'m> {
    module: &'m [Stmt],
    text: &'m str,
    /// Byte spans of every class statement's base expressions.
    base_spans: HashSet<(usize, usize)>,
    /// Every binding of `TestCase` in the file is `from unittest import
    /// TestCase`, and there is at least one.
    stock_test_case_name: bool,
    /// The file never binds `object`.
    stock_object_name: bool,
    /// Where code outside comments and strings spells the name of some class
    /// of the file, and whether any class object may be reached unnamed; read
    /// once, on the first class that asks (#20592).
    mentions: OnceCell<ClassMentions<'m>>,
}

/// What one pass over the file's text finds about its class names. Asking per
/// class read the text again for each, a fifth of a first check of Django.
struct ClassMentions<'m> {
    /// Byte offsets of each class name, whole words only.
    at: HashMap<&'m str, Vec<usize>>,
    /// Text the lexer could not follow to the end may hide a mention, and
    /// `type(self)` / `__class__` reach the class object without naming it.
    unnamed: bool,
}

impl<'m> ClassMentions<'m> {
    fn read(module: &[Stmt], text: &'m str) -> Self {
        #[cfg(test)]
        MENTION_READS.with(|count| count.set(count.get() + 1));
        let mut names: HashSet<String> = HashSet::new();
        for_each_nested_body(module, &mut |stmt| {
            if let Stmt::ClassDef(class) = stmt {
                names.insert(class.name.to_string());
            }
        });
        let mut hidden = PythonHiddenCode::new(text);
        let mut at: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut start = 0;
        for piece in text.split_inclusive(|ch: char| !is_word(ch)) {
            let word = piece.trim_end_matches(|ch: char| !is_word(ch));
            if names.contains(word) && !hidden.hides(start) {
                at.entry(word).or_default().push(start);
            }
            start += piece.len();
        }
        Self {
            at,
            unnamed: hidden.hides_unproven_rest() || reaches_class_without_name(text),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many texts this thread read for mentions of their classes.
    pub(in crate::analysis::language::python) static MENTION_READS: Cell<usize> =
        const { Cell::new(0) };
}

fn is_word(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
}

impl<'m> Scope<'m> {
    fn new(module: &'m [Stmt], text: &'m str) -> Self {
        let mut base_spans = HashSet::new();
        for_each_nested_body(module, &mut |stmt| {
            if let Stmt::ClassDef(class) = stmt {
                base_spans.extend(class.bases.iter().map(|base| {
                    let range = base.range();
                    (usize::from(range.start()), usize::from(range.end()))
                }));
            }
        });
        let unittest_imports = module
            .iter()
            .filter_map(|stmt| match stmt {
                Stmt::ImportFrom(import)
                    if import.module.as_deref() == Some("unittest")
                        && import.level.is_none_or(|level| level.to_u32() == 0) =>
                {
                    Some(
                        import
                            .names
                            .iter()
                            .filter(|alias| {
                                alias.name.as_str() == "TestCase"
                                    && alias
                                        .asname
                                        .as_ref()
                                        .is_none_or(|asname| asname.as_str() == "TestCase")
                            })
                            .count(),
                    )
                }
                _ => None,
            })
            .sum::<usize>();
        Self {
            module,
            text,
            base_spans,
            stock_test_case_name: unittest_imports > 0
                && count_bindings(module, "TestCase") == unittest_imports,
            stock_object_name: count_bindings(module, "object") == 0,
            mentions: OnceCell::new(),
        }
    }

    /// The one top-level class statement named `name`, when nothing else in
    /// the file binds that name.
    fn local_class(&self, name: &str) -> Option<&'m ast::StmtClassDef> {
        if count_bindings(self.module, name) != 1 {
            return None;
        }
        self.module.iter().find_map(|stmt| match stmt {
            Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
            _ => None,
        })
    }

    /// Whether the file uses the class name `name` as a value somewhere code
    /// outside this scan could keep and patch the class: any mention outside
    /// comments and strings that is not the `class` statement itself, a
    /// class base, a call of the class, a plain attribute read or the first
    /// argument of `super(`.
    fn name_handed_on(&self, name: &str) -> bool {
        let mentions = self
            .mentions
            .get_or_init(|| ClassMentions::read(self.module, self.text));
        // An identifier Python allows and `is_word` splits is no whole word
        // of that pass, so its mentions are not known.
        mentions.unnamed
            || !name.chars().all(is_word)
            || mentions.at.get(name).is_some_and(|spots| {
                spots
                    .iter()
                    .any(|&at| self.mention_hands_on(at, at + name.len()))
            })
    }

    /// Whether the class name at `at..end` is used as a value.
    fn mention_hands_on(&self, at: usize, end: usize) -> bool {
        let text = self.text;
        let line_start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
        let before = text[line_start..at].trim_end();
        let after = text[end..].trim_start_matches([' ', '\t']);
        let defines = before == "class" || before.ends_with(" class");
        let is_base = self.base_spans.contains(&(at, end));
        let plain_attribute = after
            .strip_prefix('.')
            .is_some_and(|member| !member.trim_start().starts_with("__"));
        let super_argument = before.ends_with("super(");
        !(defines || is_base || after.starts_with('(') || plain_attribute || super_argument)
    }

    fn class_is_stock(&self, class: &ast::StmtClassDef, depth: usize) -> bool {
        depth <= MAX_BASE_DEPTH
            && class.keywords.is_empty()
            // A decorator receives the class object itself and may install
            // its own `assertTrue`; only unittest's skip family is known not
            // to (#17880).
            && class.decorator_list.iter().all(is_unittest_skip_decorator)
            && !self.name_handed_on(class.name.as_str())
            && class
                .bases
                .iter()
                .all(|base| self.base_is_stock(base, depth))
    }

    fn base_is_stock(&self, base: &Expr, depth: usize) -> bool {
        match base {
            Expr::Attribute(_) => expr_full_name(base).as_deref() == Some("unittest.TestCase"),
            Expr::Name(name) => match name.id.as_str() {
                "TestCase" => self.stock_test_case_name,
                "object" => self.stock_object_name,
                // A decorator may return any class in place of the mixin.
                other => self.local_class(other).is_some_and(|class| {
                    class.decorator_list.is_empty() && self.class_is_stock(class, depth + 1)
                }),
            },
            _ => false,
        }
    }
}

/// Every class statement at any depth, with its span and verdict.
fn collect_classes(body: &[Stmt], scope: &Scope<'_>, out: &mut Vec<(usize, usize, bool)>) {
    for stmt in body {
        match stmt {
            Stmt::ClassDef(class) => {
                let range = class.range();
                out.push((
                    usize::from(range.start()),
                    usize::from(range.end()),
                    scope.class_is_stock(class, 0),
                ));
                collect_classes(&class.body, scope, out);
            }
            Stmt::FunctionDef(function) => collect_classes(&function.body, scope, out),
            Stmt::AsyncFunctionDef(function) => collect_classes(&function.body, scope, out),
            Stmt::For(stmt) => {
                collect_classes(&stmt.body, scope, out);
                collect_classes(&stmt.orelse, scope, out);
            }
            Stmt::AsyncFor(stmt) => {
                collect_classes(&stmt.body, scope, out);
                collect_classes(&stmt.orelse, scope, out);
            }
            Stmt::While(stmt) => {
                collect_classes(&stmt.body, scope, out);
                collect_classes(&stmt.orelse, scope, out);
            }
            Stmt::If(stmt) => {
                collect_classes(&stmt.body, scope, out);
                collect_classes(&stmt.orelse, scope, out);
            }
            Stmt::With(stmt) => collect_classes(&stmt.body, scope, out),
            Stmt::AsyncWith(stmt) => collect_classes(&stmt.body, scope, out),
            Stmt::Try(stmt) => {
                collect_try(
                    &stmt.body,
                    &stmt.handlers,
                    &stmt.orelse,
                    &stmt.finalbody,
                    scope,
                    out,
                );
            }
            Stmt::TryStar(stmt) => {
                collect_try(
                    &stmt.body,
                    &stmt.handlers,
                    &stmt.orelse,
                    &stmt.finalbody,
                    scope,
                    out,
                );
            }
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    collect_classes(&case.body, scope, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_try(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    scope: &Scope<'_>,
    out: &mut Vec<(usize, usize, bool)>,
) {
    collect_classes(body, scope, out);
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        collect_classes(&handler.body, scope, out);
    }
    collect_classes(orelse, scope, out);
    collect_classes(finalbody, scope, out);
}

/// `unittest.skip(..)`, `unittest.skipIf(..)`, `unittest.skipUnless(..)` or
/// `unittest.expectedFailure`, spelled through the `unittest` module. These
/// return the class unchanged or mark it skipped; they install no assertion.
fn is_unittest_skip_decorator(decorator: &Expr) -> bool {
    let target = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    matches!(
        expr_full_name(target).as_deref(),
        Some(
            "unittest.skip"
                | "unittest.skipIf"
                | "unittest.skipUnless"
                | "unittest.expectedFailure"
        )
    )
}
