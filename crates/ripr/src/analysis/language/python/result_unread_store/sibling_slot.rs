//! Reads of another slot of the stored-into object.
//!
//! `def mark(p): p.n = 2; return p.x` names `p` again after the store, but
//! `p.x` is not `p.n`. The read is set aside when both slots are written out
//! (two attribute names, or two string keys) and the object is plain: nothing
//! computes `x` from `n`, and what `x` holds does not lead back to `p`.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::Step;
use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;

/// The slot the changed line writes straight into the object.
#[derive(Clone, Debug)]
pub(super) enum Slot {
    /// `d["a"]`; two keys when the edit moves the store.
    Keys(Vec<String>),
    /// `d.a`.
    Attribute(String),
}

impl Slot {
    /// The slot at the end of `steps`, which both versions take apart from
    /// the string `keys`; `None` for a nested store or a computed index.
    pub(super) fn of(steps: &[Step], keys: &[String]) -> Option<Self> {
        match steps {
            [Step::Key(_)] => Some(Self::Keys(keys.to_vec())),
            [Step::Attribute(name)] => Some(Self::Attribute(name.clone())),
            _ => None,
        }
    }

    /// The `name` read by `expr` when `expr` reads another slot of it.
    pub(super) fn read_beside(&self, expr: &Expr, name: &str) -> Option<TextRange> {
        let is_root = |value: &Expr| matches!(value, Expr::Name(root) if root.id.as_str() == name);
        match (self, expr) {
            (Self::Keys(stored), Expr::Subscript(read)) => (read.ctx.is_load()
                && is_root(&read.value)
                && matches!(read.slice.as_ref(), Expr::Constant(ast::ExprConstant {
                    value: Constant::Str(key),
                    ..
                }) if !stored.contains(key)))
            .then(|| read.value.range()),
            (Self::Attribute(stored), Expr::Attribute(read)) => (read.ctx.is_load()
                && is_root(&read.value)
                && read.attr.as_str() != stored
                && !read.attr.starts_with("__"))
            .then(|| read.value.range()),
            _ => None,
        }
    }

    /// The attributes of `name` the owner reads beside the stored one.
    pub(super) fn attributes_beside(&self, body: &[Stmt], name: &str) -> Vec<String> {
        let mut attributes = Vec::new();
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Attribute(read) = expr
                && self.read_beside(expr, name).is_some()
            {
                attributes.push(read.attr.to_string());
            }
        });
        attributes
    }
}

/// The attributes of a class whose read may show another attribute of the
/// same object: its methods and properties. `*` stands for every attribute,
/// when the class answers unknown names itself, or when an object it holds may
/// lead back to it (`self.x = Part(self)`). So it does for a class that is
/// `rewritten` after its definition.
pub(super) fn attributes_that_may_lead_back(members: &[Stmt], rewritten: bool) -> Vec<String> {
    let mut names = Vec::new();
    for member in members {
        match member {
            Stmt::FunctionDef(method) => names.push(method.name.to_string()),
            Stmt::AsyncFunctionDef(method) => names.push(method.name.to_string()),
            _ => {}
        }
    }
    let leads_back = members.iter().any(|member| match member {
        Stmt::FunctionDef(method) => {
            matches!(
                method.name.as_str(),
                "__getattr__" | "__getattribute__" | "__new__"
            ) || (!takes_no_instance(&method.decorator_list)
                && hands_itself_on(&method.args, &method.body, &names))
        }
        Stmt::AsyncFunctionDef(method) => hands_itself_on(&method.args, &method.body, &names),
        // `intercepted_attributes` names what these bind.
        Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::Pass(_) => false,
        Stmt::Expr(text) => !matches!(*text.value, Expr::Constant(_)),
        _ => true,
    });
    if rewritten || leads_back {
        names.push("*".to_string());
    }
    names
}

/// Whether `body` sets an attribute of the class itself (`P.x =
/// property(...)`) or hands the class to a call that may (`setattr(P, ...)`).
pub(super) fn is_rewritten(body: &[Stmt], class: &str) -> bool {
    let is_class = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == class);
    let mut rewritten = false;
    visit_exprs_in_statements(body, &mut |expr| {
        rewritten |= match expr {
            Expr::Attribute(attribute) => !attribute.ctx.is_load() && is_class(&attribute.value),
            Expr::Call(call) => {
                // `monkeypatch.setattr(P, ...)`, `patch("app.P.x")`.
                let callee = match call.func.as_ref() {
                    Expr::Name(callee) => callee.id.as_str(),
                    Expr::Attribute(callee) => callee.attr.as_str(),
                    _ => "",
                };
                matches!(callee, "setattr" | "object" | "patch")
                    && call.args.first().is_some_and(|target| {
                        is_class(target)
                            || matches!(target, Expr::Constant(ast::ExprConstant {
                                value: Constant::Str(path),
                                ..
                            }) if path.split('.').any(|part| part == class))
                    })
            }
            _ => false,
        };
    });
    rewritten
}

fn takes_no_instance(decorators: &[Expr]) -> bool {
    decorators.iter().any(|decorator| {
        matches!(decorator, Expr::Name(name)
            if matches!(name.id.as_str(), "classmethod" | "staticmethod"))
    })
}

/// Whether a method uses its instance for more than reading and writing plain
/// attributes, so something else may keep hold of it: `Part(self)`,
/// `self.show` for a method `show`, a function defined inside.
fn hands_itself_on(parameters: &ast::Arguments, body: &[Stmt], methods: &[String]) -> bool {
    let Some(receiver) = parameters.posonlyargs.first().or(parameters.args.first()) else {
        return true;
    };
    let receiver = receiver.def.arg.as_str();
    let mut mentions = 0usize;
    let mut plain_uses = 0usize;
    let mut keeps = false;
    visit_statements(body, &mut |statement| {
        keeps |= matches!(
            statement,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        );
    });
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Name(name) => {
            mentions += usize::from(name.id.as_str() == receiver);
            // These reach the instance without naming it.
            keeps |= matches!(name.id.as_str(), "super" | "locals" | "vars" | "eval");
        }
        Expr::Attribute(attribute) => {
            let member = attribute.attr.as_str();
            plain_uses += usize::from(
                matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == receiver)
                    && !member.starts_with("__")
                    && !methods.iter().any(|method| method == member),
            );
            keeps |= matches!(member, "_getframe" | "currentframe");
        }
        Expr::Lambda(_) | Expr::GeneratorExp(_) => keeps = true,
        _ => {}
    });
    keeps || mentions != plain_uses
}

#[cfg(test)]
mod tests;
