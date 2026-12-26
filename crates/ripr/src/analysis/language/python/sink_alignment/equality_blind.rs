//! A whole-object `==` that leaves the changed field out (#20314).
//!
//! ```python
//! @dataclass
//! class Version:
//!     patch: int
//!     pre: str = field(default="", compare=False)
//!
//!     def bump_pre(self, token="rc"):
//!         return Version(self.patch, token + ".1")
//! ```
//!
//! Editing `".1"` changes only the `pre` of the returned object, and the
//! class says that `pre` takes no part in `==`. So
//! `assert Version(5).bump_pre("rc") == Version(5, "rc.1")` compares two
//! objects that are equal before and after the edit. A hand-written `__eq__`
//! that reads other fields has the same effect.
//!
//! Narrow by construction. The changed line is a one-line `return C(...)`
//! on both sides, where `C` is a top-level class of the owner's file, bound
//! once, without bases. Every changed argument binds a field that the
//! class's equality does not read, and evaluating it cannot newly raise
//! ([`cannot_newly_raise`]). The assertion is one `==`, or one
//! `assertEqual`, between the owner call itself and a construction `C(...)`.
//! Anything else keeps the reading it had.
//!
//! Static evidence only: this compares source text, it does not run the test.

use super::super::imported_call_operator::same_expression;
use super::super::module_constants::{
    ModuleBindingFacts, visit_exprs_in_statements, visit_statements,
};
use super::super::source_facts::parse_module_result;
use super::super::{PythonOwner, expr_full_name};
use rustpython_parser::ast::{
    Alias, CmpOp, Constant, Expr, ExprCall, Mod, Operator, Stmt, StmtClassDef, StmtFunctionDef,
};
use std::collections::BTreeSet;
use std::path::Path;

/// Methods that run between the constructor's arguments and the fields a
/// comparison reads, so an argument no longer reaches one field alone.
const CONSTRUCTION_HOOKS: [&str; 7] = [
    "__post_init__",
    "__new__",
    "__setattr__",
    "__getattr__",
    "__getattribute__",
    "__init_subclass__",
    "__ne__",
];

/// Whether the changed line returns a construction in which only arguments
/// that the class's equality leaves out changed.
pub(in crate::analysis::language::python) fn only_uncompared_arguments_changed(
    source: &str,
    owner: &PythonOwner,
    line_text: &str,
    old_line_text: Option<&str>,
) -> bool {
    old_line_text
        .and_then(|old| uncompared_change(source, owner, line_text, old))
        .unwrap_or(false)
}

fn uncompared_change(
    source: &str,
    owner: &PythonOwner,
    line_text: &str,
    old_line_text: &str,
) -> Option<bool> {
    let (old, new) = (
        returned_construction(old_line_text)?,
        returned_construction(line_text)?,
    );
    let class = class_name(&new)?;
    if class_name(&old)? != class
        || owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == class)
    {
        return None;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<owner>"), source) else {
        return None;
    };
    let facts = ModuleBindingFacts::of(source, &module.body);
    if !facts.bound_once(class) || facts.assigns_dunder() {
        return None;
    }
    let definition = module.body.iter().find_map(|stmt| match stmt {
        Stmt::ClassDef(definition) if definition.name.as_str() == class => Some(definition),
        _ => None,
    })?;
    let names = Names {
        facts,
        module: &module.body,
    };
    let fields = Fields::of(definition, &names)?;
    let mut changed = false;
    for ((old, new), compared) in fields
        .bind(&old)?
        .into_iter()
        .zip(fields.bind(&new)?)
        .zip(&fields.compared)
    {
        let hidden = match (old, new) {
            (None, None) => continue,
            (Some(old), Some(new)) if same_expression(old, new) => continue,
            (Some(old), Some(new)) => cannot_newly_raise(old, new),
            (Some(only), None) | (None, Some(only)) => is_leaf(only),
        };
        if *compared || !hidden {
            return None;
        }
        changed = true;
    }
    Some(changed)
}

/// Whether the assertion `text` compares nothing but the owner's result with
/// a construction of the class `line_text` returns.
pub(super) fn compares_whole_objects(text: &str, owner_names: &[String], line_text: &str) -> bool {
    let Some(returned) = returned_construction(line_text) else {
        return false;
    };
    let Some(class) = class_name(&returned) else {
        return false;
    };
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<assertion>"), text.trim()) else {
        return false;
    };
    let (left, right) = match module.body.as_slice() {
        [Stmt::Assert(assertion)] => match assertion.test.as_ref() {
            Expr::Compare(compare) => match (compare.ops.as_slice(), &compare.comparators[..]) {
                ([CmpOp::Eq], [right]) => (compare.left.as_ref(), right),
                _ => return false,
            },
            _ => return false,
        },
        [Stmt::Expr(statement)] => match statement.value.as_ref() {
            Expr::Call(call) => match (call.func.as_ref(), call.args.as_slice()) {
                (Expr::Attribute(method), [left, right] | [left, right, _])
                    if matches!(method.attr.as_str(), "assertEqual" | "assertEquals") =>
                {
                    (left, right)
                }
                _ => return false,
            },
            _ => return false,
        },
        _ => return false,
    };
    let constructs = |expr: &Expr| {
        matches!(expr, Expr::Call(call) if expr_full_name(&call.func)
            .is_some_and(|name| last_segment(&name) == class))
    };
    (constructs(right) && is_owner_call(left, owner_names))
        || (constructs(left) && is_owner_call(right, owner_names))
}

fn class_name(construction: &ExprCall) -> Option<&str> {
    match construction.func.as_ref() {
        Expr::Name(name) => Some(name.id.as_str()),
        _ => None,
    }
}

fn last_segment(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn is_owner_call(expr: &Expr, names: &[String]) -> bool {
    let expr = match expr {
        Expr::Await(awaited) => awaited.value.as_ref(),
        other => other,
    };
    let Expr::Call(call) = expr else {
        return false;
    };
    let called = match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str(),
        // `Version(5).bump(..)` has no dotted name; its method is enough.
        Expr::Attribute(method) => method.attr.as_str(),
        _ => return false,
    };
    names.iter().any(|name| last_segment(name) == called)
}

/// The construction of a one-line `return C(...)`.
fn returned_construction(line: &str) -> Option<ExprCall> {
    let code = line.trim();
    if !code.starts_with("return ") {
        return None;
    }
    let source = format!("def _():\n    {code}\n");
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<return>"), &source) else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let [Stmt::Return(returned)] = function.body.as_slice() else {
        return None;
    };
    match returned.value.as_deref() {
        Some(Expr::Call(call)) => Some(call.clone()),
        _ => None,
    }
}

/// The constructor's parameters in order, and which of them the class's
/// equality can see.
struct Fields {
    names: Vec<String>,
    compared: Vec<bool>,
}

impl Fields {
    fn of(definition: &StmtClassDef, names: &Names<'_>) -> Option<Self> {
        if !definition.bases.is_empty() || !definition.keywords.is_empty() {
            return None;
        }
        let mut methods: Vec<&StmtFunctionDef> = Vec::new();
        for stmt in &definition.body {
            match stmt {
                Stmt::FunctionDef(function) => methods.push(function),
                Stmt::AsyncFunctionDef(_) | Stmt::Pass(_) | Stmt::AnnAssign(_) => {}
                Stmt::Expr(docstring) if matches!(*docstring.value, Expr::Constant(_)) => {}
                Stmt::Assign(assign)
                    if matches!(assign.targets.as_slice(), [Expr::Name(name)]
                        if matches!(name.id.as_str(), "__slots__" | "__hash__")) => {}
                // A class-level assignment or conditional definition can
                // install a descriptor or another `__eq__`.
                _ => return None,
            }
        }
        let named = |name: &str| {
            let mut found = methods
                .iter()
                .filter(|function| function.name.as_str() == name);
            match (found.next(), found.next()) {
                (Some(function), None) => Some(Some(*function)),
                (None, _) => Some(None),
                _ => None,
            }
        };
        if methods
            .iter()
            .any(|function| CONSTRUCTION_HOOKS.contains(&function.name.as_str()))
        {
            return None;
        }
        let equality = named("__eq__")?;
        let init = named("__init__")?;
        let dataclass = match definition.decorator_list.as_slice() {
            [] => false,
            [decorator] => {
                plain_dataclass(decorator, names)?;
                true
            }
            _ => return None,
        };
        // Where each constructor parameter is stored, and whether the
        // generated equality compares it.
        let stored: Vec<(String, String, bool)> = match (dataclass, init) {
            (true, None) => dataclass_fields(definition, names)?
                .into_iter()
                .map(|(field, compare)| (field.clone(), field, compare))
                .collect(),
            (false, Some(init)) => constructor_stores(init)?
                .into_iter()
                .map(|(parameter, field)| match field {
                    // A parameter the constructor uses in any other way.
                    None => (parameter, String::new(), true),
                    Some(field) => (parameter, field, true),
                })
                .collect(),
            _ => return None,
        };
        let known: BTreeSet<&str> = stored
            .iter()
            .map(|(_, field, _)| field.as_str())
            .filter(|field| !field.is_empty())
            .collect();
        // A method or property of the same name answers the read instead.
        if methods
            .iter()
            .any(|function| known.contains(function.name.as_str()))
        {
            return None;
        }
        let read = match (equality, dataclass) {
            (Some(equality), _) => Some(attributes_read(equality, &known)?),
            (None, true) => None,
            // Identity: `==` tells every pair of objects apart.
            (None, false) => return None,
        };
        let compared = stored
            .iter()
            .map(|(_, field, compare)| match &read {
                Some(read) => field.is_empty() || read.contains(field.as_str()),
                None => *compare,
            })
            .collect();
        Some(Self {
            names: stored
                .into_iter()
                .map(|(parameter, ..)| parameter)
                .collect(),
            compared,
        })
    }

    /// The argument each parameter receives.
    fn bind<'a>(&self, call: &'a ExprCall) -> Option<Vec<Option<&'a Expr>>> {
        let mut bound: Vec<Option<&Expr>> = vec![None; self.names.len()];
        if call.args.len() > bound.len() {
            return None;
        }
        for (slot, argument) in bound.iter_mut().zip(&call.args) {
            if matches!(argument, Expr::Starred(_)) {
                return None;
            }
            *slot = Some(argument);
        }
        for keyword in &call.keywords {
            let name = keyword.arg.as_ref()?;
            let index = self
                .names
                .iter()
                .position(|parameter| parameter == name.as_str())?;
            if bound[index].replace(&keyword.value).is_some() {
                return None;
            }
        }
        Some(bound)
    }
}

/// `@dataclass` or `@dataclass(...)` that generates both the constructor and
/// the equality in field order.
fn plain_dataclass(decorator: &Expr, names: &Names<'_>) -> Option<()> {
    let callee = match decorator {
        Expr::Call(call) => {
            let refused = !call.args.is_empty()
                || call.keywords.iter().any(|keyword| {
                    keyword.arg.as_ref().is_none_or(|name| {
                        !matches!(
                            name.as_str(),
                            "frozen" | "order" | "repr" | "slots" | "unsafe_hash"
                        )
                    })
                });
            if refused {
                return None;
            }
            call.func.as_ref()
        }
        other => other,
    };
    names.is_dataclasses_name(callee, "dataclass").then_some(())
}

/// The owner's module, for the names a class definition uses.
struct Names<'a> {
    facts: ModuleBindingFacts,
    module: &'a [Stmt],
}

impl Names<'_> {
    /// Whether `callee` spells `name` of the `dataclasses` module, through an
    /// import that is the spelling's only binding.
    fn is_dataclasses_name(&self, callee: &Expr, name: &str) -> bool {
        let Some(spelled) = expr_full_name(callee) else {
            return false;
        };
        let plain = |alias: &Alias, imported: &str| {
            alias.name.as_str() == imported && alias.asname.is_none()
        };
        let imported = |stmt: &Stmt| match stmt {
            Stmt::ImportFrom(import) => {
                spelled == name
                    && import
                        .module
                        .as_ref()
                        .is_some_and(|module| module.as_str() == "dataclasses")
                    && import.names.iter().any(|alias| plain(alias, name))
            }
            Stmt::Import(import) => {
                spelled == format!("dataclasses.{name}")
                    && import.names.iter().any(|alias| plain(alias, "dataclasses"))
            }
            _ => false,
        };
        spelled
            .split('.')
            .next()
            .is_some_and(|bound| self.facts.bound_once(bound))
            && self.module.iter().any(imported)
    }
}

/// The fields of a dataclass body in order, with whether `==` compares each.
fn dataclass_fields(definition: &StmtClassDef, names: &Names<'_>) -> Option<Vec<(String, bool)>> {
    let mut fields: Vec<(String, bool)> = Vec::new();
    for stmt in &definition.body {
        let Stmt::AnnAssign(assign) = stmt else {
            continue;
        };
        let Expr::Name(name) = assign.target.as_ref() else {
            return None;
        };
        let annotation = format!("{:?}", assign.annotation);
        if ["ClassVar", "InitVar", "KW_ONLY"]
            .iter()
            .any(|marker| annotation.contains(marker))
            || fields.iter().any(|(field, _)| field == name.id.as_str())
        {
            return None;
        }
        let mut compare = true;
        if let Some(Expr::Call(call)) = assign.value.as_deref()
            && names.is_dataclasses_name(&call.func, "field")
        {
            for keyword in &call.keywords {
                match (keyword.arg.as_ref()?.as_str(), &keyword.value) {
                    ("init" | "kw_only", _) => return None,
                    ("compare", Expr::Constant(value)) => match value.value {
                        Constant::Bool(flag) => compare = flag,
                        _ => return None,
                    },
                    ("compare", _) => return None,
                    _ => {}
                }
            }
        }
        fields.push((name.id.to_string(), compare));
    }
    Some(fields)
}

/// Each parameter of a hand-written `__init__` with the field that alone
/// holds it: `self.pre = pre` is the parameter's and the field's only
/// mention. `None` beside a parameter used in any other way.
fn constructor_stores(init: &StmtFunctionDef) -> Option<Vec<(String, Option<String>)>> {
    let arguments = &init.args;
    if !init.decorator_list.is_empty()
        || arguments.vararg.is_some()
        || arguments.kwarg.is_some()
        || !arguments.posonlyargs.is_empty()
        || !arguments.kwonlyargs.is_empty()
    {
        return None;
    }
    let (receiver, parameters) = arguments.args.split_first()?;
    let receiver = receiver.def.arg.as_str();
    let mut names: Vec<String> = Vec::new();
    let mut attributes: Vec<String> = Vec::new();
    visit_exprs_in_statements(&init.body, &mut |expr| match expr {
        Expr::Name(name) => names.push(name.id.to_string()),
        Expr::Attribute(attribute) => attributes.push(attribute.attr.to_string()),
        _ => {}
    });
    let once = |list: &[String], name: &str| list.iter().filter(|seen| *seen == name).count() == 1;
    let store_of = |parameter: &str| {
        init.body.iter().find_map(|stmt| {
            let Stmt::Assign(assign) = stmt else {
                return None;
            };
            let ([Expr::Attribute(field)], Expr::Name(value)) =
                (assign.targets.as_slice(), assign.value.as_ref())
            else {
                return None;
            };
            (matches!(field.value.as_ref(), Expr::Name(base) if base.id.as_str() == receiver)
                && value.id.as_str() == parameter)
                .then(|| field.attr.to_string())
        })
    };
    Some(
        parameters
            .iter()
            .map(|parameter| {
                let parameter = parameter.def.arg.as_str();
                let field = store_of(parameter)
                    .filter(|field| once(&names, parameter) && once(&attributes, field));
                (parameter.to_string(), field)
            })
            .collect(),
    )
}

/// The attributes a hand-written `__eq__` reads, when it reads its two
/// operands only through fields of `known`, `isinstance` or `type`.
fn attributes_read(equality: &StmtFunctionDef, known: &BTreeSet<&str>) -> Option<BTreeSet<String>> {
    let mut matched = false;
    visit_statements(&equality.body, &mut |stmt| {
        // A `case` pattern reads fields the walk below does not visit.
        matched |= matches!(stmt, Stmt::Match(_));
    });
    if matched || !equality.decorator_list.is_empty() {
        return None;
    }
    let [receiver, other] = equality.args.args.as_slice() else {
        return None;
    };
    let operands = [receiver.def.arg.as_str(), other.def.arg.as_str()];
    let is_operand =
        |expr: &Expr| matches!(expr, Expr::Name(name) if operands.contains(&name.id.as_str()));
    let mut read = BTreeSet::new();
    // Operand mentions in all, and those a form below accounts for.
    let (mut mentions, mut placed, mut refused) = (0usize, 0usize, false);
    visit_exprs_in_statements(&equality.body, &mut |expr| match expr {
        name if is_operand(name) => mentions += 1,
        Expr::Attribute(attribute) => {
            let name = attribute.attr.as_str();
            if !is_operand(&attribute.value) {
                refused = true;
            } else if known.contains(name) {
                placed += 1;
                read.insert(name.to_string());
            } else if name == "__class__" {
                placed += 1;
            } else {
                refused = true;
            }
        }
        Expr::Call(call) => {
            if matches!(call.func.as_ref(), Expr::Name(callee)
                if matches!(callee.id.as_str(), "isinstance" | "type"))
            {
                placed += call
                    .args
                    .iter()
                    .filter(|argument| is_operand(argument))
                    .count();
            } else {
                refused = true;
            }
        }
        _ => {}
    });
    (!refused && mentions == placed).then_some(read)
}

/// A value whose evaluation runs no code of its own.
fn is_leaf(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(attribute) => is_leaf(&attribute.value),
        _ => false,
    }
}

/// Whether evaluating `new` in place of `old` cannot raise where `old` did
/// not: both are plain values, or the same `+`, `-` or `*` with literals of
/// one type swapped. An argument that raises is a change a test does notice.
fn cannot_newly_raise(old: &Expr, new: &Expr) -> bool {
    (is_leaf(old) && is_leaf(new)) || same_operation(old, new)
}

fn same_operation(old: &Expr, new: &Expr) -> bool {
    match (old, new) {
        (Expr::Constant(old), Expr::Constant(new)) => {
            std::mem::discriminant(&old.value) == std::mem::discriminant(&new.value)
        }
        (Expr::BinOp(old), Expr::BinOp(new)) => {
            old.op == new.op
                && matches!(new.op, Operator::Add | Operator::Sub | Operator::Mult)
                && same_operation(&old.left, &new.left)
                && same_operation(&old.right, &new.right)
        }
        _ => same_expression(old, new),
    }
}

#[cfg(test)]
mod tests;
