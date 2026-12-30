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
//! inside a call keeps the credit (`return self.items.pop()` changes it), and
//! so does a test that stores the method's result back on the object or under
//! its name (`box.count = box.next()`, `box = box.grown()`).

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
/// object the test calls `owner` on, and the test never puts the result there.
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
            || takes_the_result(&test.body_text, object, field, &owner.name)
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

/// Whether the test may put the method's result on the object or under its
/// name: it stores to a `field`, binds `object` twice or from the method, or
/// sets attributes by name. A test that does not parse may do any of these.
fn takes_the_result(body: &str, object: &str, field: &str, method: &str) -> bool {
    let Some((_, statements)) = super::parse_test_function_scope(body) else {
        return true;
    };
    let binds_object = |expr: &Expr| {
        matches!(expr, Expr::Name(name)
            if name.id.as_str() == object && matches!(name.ctx, ExprContext::Store))
    };
    let mut bindings = 0usize;
    let mut stores = false;
    visit_exprs_in_statements(&statements, &mut |expr| {
        bindings += usize::from(binds_object(expr));
        stores |= match expr {
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == "__dict__"
                    || attribute.attr.as_str() == field
                        && matches!(attribute.ctx, ExprContext::Store)
            }
            Expr::Name(name) => matches!(name.id.as_str(), "setattr" | "vars"),
            _ => false,
        };
    });
    if stores || bindings > 1 {
        return true;
    }
    let mut from_the_method = false;
    visit_statements(&statements, &mut |statement| {
        if let Stmt::Assign(assign) = statement
            && assign.targets.iter().any(binds_object)
        {
            walk_expr(&assign.value, &mut |expr| {
                from_the_method |= matches!(expr, Expr::Attribute(read)
                    if read.attr.as_str() == method);
            });
        }
    });
    from_the_method
}

#[cfg(test)]
mod tests;
