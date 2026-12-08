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
//!
//! A call is judged by the innermost class statement that contains it, so a
//! mixin with an unseen base elsewhere in the file no longer refuses every
//! other class (#17331). A call outside any class (a module helper taking
//! `self`) keeps the earlier file-wide rule: every class in the file passes.

use super::super::bool_oracle::count_bindings;
use super::super::expr_full_name;
use super::super::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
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
    let scope = Scope::new(&module.body);
    let mut classes = Vec::new();
    collect_classes(&module.body, &scope, &mut classes);
    StockUnittestReceivers {
        classes: Some(classes),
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
                    !after.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_')
                })
            });
        }
        GUARDED.iter().any(|name| {
            line.match_indices(name).any(|(at, _)| {
                let before_ok = line[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'));
                let after = line[at + name.len()..].trim_start();
                before_ok
                    && (after.starts_with(':')
                        || (after.starts_with('=') && !after.starts_with("==")))
            })
        })
    })
}

struct Scope<'m> {
    module: &'m [Stmt],
    /// Every binding of `TestCase` in the file is `from unittest import
    /// TestCase`, and there is at least one.
    stock_test_case_name: bool,
    /// The file never binds `object`.
    stock_object_name: bool,
}

impl<'m> Scope<'m> {
    fn new(module: &'m [Stmt]) -> Self {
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
            stock_test_case_name: unittest_imports > 0
                && count_bindings(module, "TestCase") == unittest_imports,
            stock_object_name: count_bindings(module, "object") == 0,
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

    fn class_is_stock(&self, class: &ast::StmtClassDef, depth: usize) -> bool {
        depth <= MAX_BASE_DEPTH
            && class.keywords.is_empty()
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
