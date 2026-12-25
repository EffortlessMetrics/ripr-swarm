//! The lines of `@overload` stubs (#21212).
//!
//! `typing.overload` is for the type checker. The implementation that follows
//! the stubs rebinds the name, so a stub never runs and no test can notice a
//! change to one:
//!
//! ```python
//! @overload
//! def read(path: str) -> str: ...
//! @overload
//! def read(path: bytes) -> bytes: ...
//! def read(path):
//!     return path
//! ```
//!
//! It fails closed. The decorator must be `overload` imported from `typing`
//! or `typing_extensions`, every other decorator must be a plain method kind,
//! the body must be empty (`...`, `pass` or a docstring), the defaults must
//! be constants or names, since Python evaluates them, and an implementation of the
//! same name must follow in the same block.

use super::source_facts::parse_module_result;
use super::source_utils::SourceText;
use rustpython_parser::ast::{Arguments, ExceptHandler, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::path::Path;

/// 1-based inclusive line ranges of every `@overload` stub, decorators
/// included.
pub(super) fn overload_stub_lines(file: &Path, source: Option<&str>) -> Vec<RangeInclusive<usize>> {
    let Some(source) = source.filter(|source| source.contains("overload")) else {
        return Vec::new();
    };
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return Vec::new();
    };
    let mut names = Names::default();
    names.read(&module.body);
    let mut stubs = Stubs {
        names,
        text: SourceText::new(source),
        source,
        lines: Vec::new(),
    };
    stubs.read(&module.body);
    stubs.lines
}

/// What the file calls `typing` and `typing.overload`.
#[derive(Default)]
struct Names {
    overload: BTreeSet<String>,
    typing: BTreeSet<String>,
}

impl Names {
    fn read(&mut self, body: &[Stmt]) {
        let is_typing = |module: &str| matches!(module, "typing" | "typing_extensions");
        for statement in body {
            match statement {
                Stmt::ImportFrom(import)
                    if import.module.as_ref().is_some_and(|name| is_typing(name)) =>
                {
                    for name in &import.names {
                        if name.name.as_str() == "overload" {
                            let bound = name.asname.as_ref().unwrap_or(&name.name);
                            self.overload.insert(bound.to_string());
                        }
                    }
                }
                Stmt::Import(import) => {
                    for name in &import.names {
                        if is_typing(&name.name) {
                            let bound = name.asname.as_ref().unwrap_or(&name.name);
                            self.typing.insert(bound.to_string());
                        }
                    }
                }
                Stmt::If(branch) => {
                    self.read(&branch.body);
                    self.read(&branch.orelse);
                }
                Stmt::Try(branch) => {
                    self.read(&branch.body);
                    for handler in &branch.handlers {
                        let ExceptHandler::ExceptHandler(handler) = handler;
                        self.read(&handler.body);
                    }
                }
                _ => {}
            }
        }
    }

    fn is_overload(&self, decorator: &Expr) -> bool {
        match decorator {
            Expr::Name(name) => self.overload.contains(name.id.as_str()),
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == "overload"
                    && matches!(
                        &*attribute.value,
                        Expr::Name(module) if self.typing.contains(module.id.as_str())
                    )
            }
            _ => false,
        }
    }
}

/// One `def` of either kind.
struct Def<'a> {
    name: &'a str,
    decorators: &'a [Expr],
    args: &'a Arguments,
    body: &'a [Stmt],
    range: (usize, usize),
}

fn def_of(statement: &Stmt) -> Option<Def<'_>> {
    let range = (
        usize::from(statement.range().start()),
        usize::from(statement.range().end()),
    );
    match statement {
        Stmt::FunctionDef(f) => Some(Def {
            name: f.name.as_str(),
            decorators: &f.decorator_list,
            args: &f.args,
            body: &f.body,
            range,
        }),
        Stmt::AsyncFunctionDef(f) => Some(Def {
            name: f.name.as_str(),
            decorators: &f.decorator_list,
            args: &f.args,
            body: &f.body,
            range,
        }),
        _ => None,
    }
}

/// Whether evaluating a default does nothing but read a value.
fn only_reads(value: &Expr) -> bool {
    match value {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::UnaryOp(unary) => matches!(&*unary.operand, Expr::Constant(_)),
        _ => false,
    }
}

struct Stubs<'a> {
    names: Names,
    text: SourceText<'a>,
    source: &'a str,
    lines: Vec<RangeInclusive<usize>>,
}

impl Stubs<'_> {
    fn read(&mut self, body: &[Stmt]) {
        for (index, statement) in body.iter().enumerate() {
            match statement {
                Stmt::ClassDef(class) => self.read(&class.body),
                Stmt::If(branch) => {
                    self.read(&branch.body);
                    self.read(&branch.orelse);
                }
                _ => {
                    let Some(def) = def_of(statement) else {
                        continue;
                    };
                    let implemented = || {
                        body[index + 1..].iter().filter_map(def_of).any(|later| {
                            later.name == def.name
                                && !later.decorators.iter().any(|d| self.names.is_overload(d))
                        })
                    };
                    if self.is_stub(&def) && implemented() {
                        self.record(&def);
                    } else {
                        self.read(def.body);
                    }
                }
            }
        }
    }

    fn is_stub(&self, def: &Def<'_>) -> bool {
        let overloads = |decorator: &&Expr| self.names.is_overload(decorator);
        let method_kind = |decorator: &Expr| {
            matches!(
                decorator,
                Expr::Name(name)
                    if matches!(name.id.as_str(), "abstractmethod" | "classmethod" | "staticmethod")
            )
        };
        def.decorators.iter().filter(overloads).count() == 1
            && def
                .decorators
                .iter()
                .all(|decorator| self.names.is_overload(decorator) || method_kind(decorator))
            && def.args.defaults().all(only_reads)
            && def.body.iter().all(|statement| match statement {
                Stmt::Pass(_) => true,
                Stmt::Expr(expression) => matches!(&*expression.value, Expr::Constant(_)),
                _ => false,
            })
    }

    /// Record the stub's lines when they hold nothing else.
    fn record(&mut self, def: &Def<'_>) {
        let start = def
            .decorators
            .iter()
            .map(|decorator| usize::from(decorator.range().start()))
            .fold(def.range.0, usize::min);
        let end = def.range.1;
        let after = self
            .source
            .get(end..)
            .and_then(|rest| rest.split('\n').next())
            .unwrap_or_default()
            .trim();
        if after.is_empty() || after.starts_with('#') {
            self.lines
                .push(self.text.line_for_offset(start)..=self.text.line_for_offset(end));
        }
    }
}

#[cfg(test)]
mod tests;
