//! Fields of the receiver that a changed `return` only reads.
//!
//! ```python
//! def label(self):
//!     return self.spec + "!"    # new or changed
//!
//! arg = Argument("file")
//! assert arg.spec == "file"
//! arg.label()
//! ```
//!
//! The assertion spells a word of the changed line, but it reads an input of
//! that line on the object the method was called on. It holds whatever the
//! method returns, so the shared word is no evidence.
//!
//! The reader only withholds the changed-token credit, and only when the test
//! calls the method on the same plain name whose field it asserts. A field
//! inside a call keeps the credit (`return self.items.pop()` changes it). So
//! does any test in which the result may reach the object: stored on it
//! (`box.count = box.next()`), passed on (`box.apply(box.label())`), changed in
//! place (`box.label().append(2)`), or handled by code outside the test.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::related_tests::contains_member_reference;
use super::super::{PythonOwner, PythonTest, has_identifier_boundary};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Stmt};
use rustpython_parser::{Mode, parse};

/// The fields of `self` or `cls` that the `return` on `line` reads outside any call.
/// Empty for any other line, and for a line that does not parse alone.
pub(super) fn returned_inputs(line: &str) -> Vec<String> {
    let line = line.trim();
    if !line.starts_with("return") {
        return Vec::new();
    }
    let Ok(Mod::Module(module)) = parse(&format!("def _():\n {line}\n"), Mode::Module, "<line>")
    else {
        return Vec::new();
    };
    let [Stmt::FunctionDef(def)] = module.body.as_slice() else {
        return Vec::new();
    };
    let [
        Stmt::Return(ast::StmtReturn {
            value: Some(value), ..
        }),
    ] = def.body.as_slice()
    else {
        return Vec::new();
    };
    let mut read = Read::default();
    read.expr(value);
    read.fields.retain(|field| !read.other.contains(field));
    read.fields
}

#[derive(Default)]
struct Read {
    fields: Vec<String>,
    /// Names the line spells in any other role.
    other: Vec<String>,
}

impl Read {
    /// Operators, comparisons, conditions, displays and f-strings read their
    /// parts and hand on a new value. Everything else counts as another role.
    fn expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Attribute(attribute) if matches!(attribute.value.as_ref(), Expr::Name(name) if matches!(name.id.as_str(), "self" | "cls")) =>
            {
                self.fields.push(attribute.attr.to_string());
            }
            Expr::BinOp(node) => self.all([&*node.left, &*node.right]),
            Expr::BoolOp(node) => self.all(&node.values),
            Expr::UnaryOp(node) => self.expr(&node.operand),
            Expr::Compare(node) => {
                self.expr(&node.left);
                self.all(&node.comparators);
            }
            Expr::IfExp(node) => self.all([&*node.test, &*node.body, &*node.orelse]),
            Expr::Tuple(node) => self.all(&node.elts),
            Expr::List(node) => self.all(&node.elts),
            Expr::JoinedStr(node) => self.all(&node.values),
            Expr::FormattedValue(node) => {
                self.expr(&node.value);
                self.all(node.format_spec.as_deref());
            }
            Expr::Constant(_) => {}
            Expr::Name(name) => self.other.push(name.id.to_string()),
            _ => self.other.extend(words(&format!("{expr:?}"))),
        }
    }

    fn all<'e>(&mut self, parts: impl IntoIterator<Item = &'e Expr>) {
        for part in parts {
            self.expr(part);
        }
    }
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
}

/// Whether every place where `assertion` spells `field` reads it from an
/// object the test calls `owner` on, and the result cannot have reached it.
pub(super) fn reads_only_the_input(
    assertion: &str,
    field: &str,
    test: &PythonTest,
    owner: &PythonOwner,
) -> bool {
    let mut read = false;
    for (at, _) in assertion.match_indices(field) {
        if !has_identifier_boundary(assertion, at, field.len()) {
            continue;
        }
        let Some(object) = object_before(&assertion[..at]) else {
            return false;
        };
        if !contains_member_reference(&test.body_text, object, &owner.name)
            || !only_checks_the_result(&test.body_text, object, &owner.name)
        {
            return false;
        }
        read = true;
    }
    read
}

/// `box` for text that ends in `box.`; `None` for `a.box.` and `f(x).`.
fn object_before(text: &str) -> Option<&str> {
    let text = text.strip_suffix('.')?;
    let start = text
        .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .map_or(0, |at| {
            at + text[at..].chars().next().map_or(0, char::len_utf8)
        });
    let object = &text[start..];
    (!object.is_empty()
        && !object.starts_with(|ch: char| ch.is_ascii_digit())
        && !text[..start].ends_with(['.', '"', '\'']))
    .then_some(object)
}

/// Whether every use the test makes of `object` and of the method's result can
/// be read, so that neither changes a field: the test builds `object` once
/// from a class, uses it outside its checks only to run the method, and leaves
/// the result alone or puts it in a name that only checks read.
fn only_checks_the_result(body: &str, object: &str, method: &str) -> bool {
    let Some((_, statements)) = super::parse_test_function_scope(body) else {
        return false;
    };
    let mut all = Uses::default();
    visit_exprs_in_statements(&statements, &mut |expr| all.record(expr, method));
    let mut checks = Uses::default();
    let (mut built, mut runs) = (0usize, 0usize);
    let mut results: Vec<String> = Vec::new();
    visit_statements(&statements, &mut |statement| {
        let mut check = |expr: &Expr| walk_expr(expr, &mut |expr| checks.record(expr, method));
        match statement {
            Stmt::Assert(assert) => {
                check(&assert.test);
                if let Some(message) = assert.msg.as_deref() {
                    check(message);
                }
            }
            Stmt::Expr(alone) if is_unittest_check(&alone.value) => check(&alone.value),
            Stmt::Expr(alone) => {
                runs += usize::from(only_runs(&alone.value, object, method));
            }
            Stmt::Assign(assign) => {
                if let [Expr::Name(target)] = assign.targets.as_slice() {
                    if target.id.as_str() == object {
                        built += usize::from(builds_from_a_class(&assign.value));
                    } else if only_runs(&assign.value, object, method) {
                        runs += 1;
                        results.push(target.id.to_string());
                    }
                }
            }
            _ => {}
        }
    });
    built == 1
        && count(&all.stored, object) == 1
        && all.method == checks.method + runs
        && count(&all.loaded, object) == count(&checks.loaded, object) + runs
        && !checks.runs_on_the_result
        && results.iter().all(|name| {
            count(&all.stored, name) == 1
                && count(&all.loaded, name) == count(&checks.loaded, name)
                && count(&checks.called_on, name) == 0
        })
}

#[derive(Default)]
struct Uses {
    /// Reads of an attribute with the method's name, on any object.
    method: usize,
    /// Names read and names bound, once per place.
    loaded: Vec<String>,
    stored: Vec<String>,
    /// Names a method is called on.
    called_on: Vec<String>,
    /// A method is called on what the method returned (`box.label().pop()`).
    runs_on_the_result: bool,
}

impl Uses {
    fn record(&mut self, expr: &Expr, method: &str) {
        match expr {
            Expr::Attribute(attribute) if attribute.attr.as_str() == method => self.method += 1,
            Expr::Name(name) if matches!(name.ctx, ExprContext::Load) => {
                self.loaded.push(name.id.to_string());
            }
            Expr::Name(name) => self.stored.push(name.id.to_string()),
            Expr::Call(call) => {
                if let Expr::Attribute(function) = call.func.as_ref() {
                    match function.value.as_ref() {
                        Expr::Name(name) => self.called_on.push(name.id.to_string()),
                        Expr::Call(inner) => {
                            self.runs_on_the_result |= matches!(inner.func.as_ref(),
                                Expr::Attribute(inner) if inner.attr.as_str() == method);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn count(names: &[String], name: &str) -> usize {
    names.iter().filter(|other| *other == name).count()
}

/// `box.label(..)`, or `box.label` for a property, with nothing around it and
/// no second use of `box` or of the method in the arguments.
fn only_runs(expr: &Expr, object: &str, method: &str) -> bool {
    let mut uses = Uses::default();
    let function = match expr {
        Expr::Call(call) => {
            let keywords = call.keywords.iter().map(|keyword| &keyword.value);
            for argument in call.args.iter().chain(keywords) {
                walk_expr(argument, &mut |expr| uses.record(expr, method));
            }
            call.func.as_ref()
        }
        other => other,
    };
    uses.method == 0
        && count(&uses.loaded, object) == 0
        && matches!(function, Expr::Attribute(attribute)
            if attribute.attr.as_str() == method
                && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == object))
}

/// `Box(..)` or `lib.Box(..)`. A helper such as `make()` may run the method.
fn builds_from_a_class(expr: &Expr) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    let name = match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute) => attribute.attr.as_str(),
        _ => return false,
    };
    name.trim_start_matches('_')
        .starts_with(|ch: char| ch.is_uppercase())
}

/// `self.assertEqual(..)` and its siblings.
fn is_unittest_check(expr: &Expr) -> bool {
    matches!(expr, Expr::Call(call)
        if matches!(call.func.as_ref(), Expr::Attribute(attribute)
            if attribute.attr.as_str().starts_with("assert")
                && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self")))
}

#[cfg(test)]
mod tests;
