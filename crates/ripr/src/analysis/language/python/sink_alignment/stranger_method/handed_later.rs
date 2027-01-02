//! What a test hands another class's object after it built it (#23094).
//!
//! ```python
//! other = Other("")
//! other.add(kid)                # `self.kids.append(kid)`
//! message = other.render()      # runs `kid.show()`, which is the changed method
//! ```
//!
//! The object holds nothing but literals only as long as the test keeps it to
//! itself. A value it is given, a function that receives it or its class, and a
//! second name for a part of it may all put an object of the changed class in.

use super::super::super::module_constants::{visit_statement_exprs, walk_expr};
use super::super::super::oracles::plain_dotted_name;
use super::Reads;
use rustpython_parser::ast::{self, Expr, ExprContext, Stmt};

/// Calls that change nothing in an object or class they are given.
const READERS: [&str; 15] = [
    "bool",
    "format",
    "hash",
    "id",
    "int",
    "isinstance",
    "issubclass",
    "len",
    "print",
    "pytest.raises",
    "raises",
    "repr",
    "str",
    "sum",
    "type",
];

impl Reads<'_> {
    /// Whether `statement`, without the statements inside it, may put a value
    /// into such an object that the test did not build from literals.
    pub(super) fn may_be_handed_more(&self, statement: &Stmt) -> bool {
        match statement {
            Stmt::Assign(assign) => {
                let own = self.is_stranger(&assign.value)
                    && matches!(assign.targets.as_slice(), [Expr::Name(_)]);
                (if own {
                    self.leaks(&assign.value)
                } else {
                    self.escapes(&assign.value)
                }) || assign
                    .targets
                    .iter()
                    .any(|target| self.writes(target, Some(&assign.value)))
            }
            Stmt::AnnAssign(assign) => assign.value.as_deref().is_some_and(|value| {
                self.escapes(value) || self.writes(&assign.target, Some(value))
            }),
            Stmt::AugAssign(assign) => {
                self.escapes(&assign.value) || self.writes(&assign.target, Some(&assign.value))
            }
            Stmt::For(each) => self.escapes(&each.iter) || self.writes(&each.target, None),
            Stmt::Expr(alone) => self.leaks(&alone.value),
            Stmt::Assert(assert) => self.leaks(&assert.test),
            Stmt::If(branch) => self.leaks(&branch.test),
            Stmt::With(with) => with.items.iter().any(|item| {
                self.escapes(&item.context_expr)
                    || item
                        .optional_vars
                        .as_ref()
                        .is_some_and(|target| self.writes(target, None))
            }),
            // An `except` names a class and changes nothing in it.
            Stmt::Try(_) | Stmt::TryStar(_) => false,
            other => {
                let mut found = false;
                visit_statement_exprs(other, &mut |expr| found |= self.is_part(expr));
                found
            }
        }
    }

    /// Whether `target` is written with more than literals. `lib.part = make`
    /// may change what the object's method runs.
    fn writes(&self, target: &Expr, value: Option<&Expr>) -> bool {
        match target {
            Expr::Attribute(attribute) => {
                self.is_part(&attribute.value)
                    || !matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self")
                        && value.is_none_or(|value| self.read(value).is_none())
            }
            Expr::Subscript(subscript) => {
                self.is_part(&subscript.value)
                    || matches!(subscript.value.as_ref(), Expr::Call(_))
                        && self.contains_part(&subscript.value)
            }
            Expr::Name(_) => false,
            other => {
                let mut stored = false;
                walk_expr(other, &mut |inner| {
                    stored |= matches!(
                        inner,
                        Expr::Attribute(ast::ExprAttribute {
                            ctx: ExprContext::Store,
                            ..
                        }) | Expr::Subscript(ast::ExprSubscript {
                            ctx: ExprContext::Store,
                            ..
                        })
                    );
                });
                stored
            }
        }
    }

    /// The same as [`Self::leaks`] where the value of `expr` is handed on.
    fn escapes(&self, expr: &Expr) -> bool {
        self.is_part(expr) || self.leaks(expr)
    }

    /// Whether evaluating `expr` may change the object, or hand it on.
    fn leaks(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(_) | Expr::Constant(_) => false,
            Expr::Attribute(attribute) => self.leaks(&attribute.value),
            Expr::Subscript(subscript) => {
                self.leaks(&subscript.value) || self.escapes(&subscript.slice)
            }
            Expr::Call(call) => self.call_leaks(call),
            Expr::Compare(compare) => {
                self.leaks(&compare.left) || compare.comparators.iter().any(|part| self.leaks(part))
            }
            Expr::BinOp(operation) => self.leaks(&operation.left) || self.leaks(&operation.right),
            Expr::UnaryOp(operation) => self.leaks(&operation.operand),
            Expr::JoinedStr(text) => text.values.iter().any(|part| self.leaks(part)),
            Expr::FormattedValue(value) => self.leaks(&value.value),
            Expr::BoolOp(operation) => operation.values.iter().any(|part| self.escapes(part)),
            Expr::Tuple(tuple) => tuple.elts.iter().any(|part| self.escapes(part)),
            Expr::List(list) => list.elts.iter().any(|part| self.escapes(part)),
            Expr::Set(set) => set.elts.iter().any(|part| self.escapes(part)),
            Expr::Dict(dict) => dict.values.iter().any(|part| self.escapes(part)),
            Expr::Starred(starred) => self.escapes(&starred.value),
            Expr::Await(awaited) => self.leaks(&awaited.value),
            other => self.contains_part(other),
        }
    }

    fn call_leaks(&self, call: &ast::ExprCall) -> bool {
        let callee = plain_dotted_name(&call.func).unwrap_or_default();
        let builds = self.classes.contains(&callee);
        if !builds && self.is_part(&call.func) {
            return !self.given_nothing_unread(call);
        }
        let only_reads =
            builds || READERS.contains(&callee.as_str()) || callee.starts_with("self.assert");
        let given = call.keywords.iter().map(|keyword| &keyword.value);
        self.leaks(&call.func)
            || call.args.iter().chain(given).any(|value| {
                if only_reads {
                    self.leaks(value)
                } else {
                    self.escapes(value)
                }
            })
    }

    /// `other`, `other.kids`, `other.kids[0]` and the class itself, whose
    /// attributes every object of it shares. Not what a call returns.
    fn is_part(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Attribute(attribute) => self.is_part(&attribute.value) || self.is_class(expr),
            Expr::Subscript(subscript) => self.is_part(&subscript.value),
            Expr::Starred(starred) => self.is_part(&starred.value),
            other => self.is_stranger(other) || self.is_class(other),
        }
    }

    fn is_class(&self, expr: &Expr) -> bool {
        plain_dotted_name(expr).is_some_and(|name| self.classes.contains(&name))
    }

    fn contains_part(&self, expr: &Expr) -> bool {
        let mut found = false;
        walk_expr(expr, &mut |inner| found |= self.is_part(inner));
        found
    }
}
