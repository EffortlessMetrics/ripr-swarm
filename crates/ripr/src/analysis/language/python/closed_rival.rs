//! A test that only ever runs another class's method of the owner's name.
//!
//! `proc = PaymentProcessor()` then `assert proc.validate("x ".strip())`
//! spells the changed token of `TokenValidator.validate`, but the asserted
//! value cannot come from it. The changed-token credit is withheld for such a
//! test, and only when the reading is closed on both sides:
//!
//! - the other class's method runs nothing but its own arithmetic: no
//!   receiver read, no free name, no call but a builtin or a method of a value
//!   it computed itself. A wrapper that calls the owner, or reads a field the
//!   owner filled, is not closed;
//! - its class is plain, has no base and defines no dunder, so building it
//!   runs nothing either;
//! - the test names that class by an import of its module, takes no
//!   parameters or decorators, and every expression of its body is made of
//!   literals, its own locals, builtins and that class.
//!
//! Any other shape may have run the owner and keeps its credit. A module that
//! rebinds the other class, or replaces its method, after defining it is not
//! modelled.

use super::bool_oracle::count_bindings;
use super::owner_result_field::dedent;
use super::related_tests::owner_module_paths;
use super::source_facts::parse_module_result;
use super::{PythonImport, PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Builtins that run no workspace code when handed builtin values.
const BUILTINS: [&str; 17] = [
    "abs", "all", "any", "bool", "dict", "float", "int", "len", "list", "max", "min", "repr",
    "round", "set", "sorted", "str", "sum",
];

/// Another class that defines the owner's method in closed form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ClosedRival {
    class: String,
    file: PathBuf,
}

/// What an expression may name and call besides builtins.
struct Scope<'a> {
    names: BTreeSet<&'a str>,
    /// The method and the names of the rival class and its instances.
    rival: Option<(&'a str, &'a str, BTreeSet<&'a str>)>,
}

impl Scope<'_> {
    /// Whether `expr` evaluates without running code this module cannot see.
    /// `ran` turns true when it runs the rival method.
    fn closes(&self, expr: &Expr, ran: &mut bool) -> bool {
        let mut all = |exprs: &[Expr]| exprs.iter().all(|expr| self.closes(expr, ran));
        match expr {
            Expr::Constant(_) => true,
            Expr::Name(name) => self.names.contains(name.id.as_str()),
            Expr::List(list) => all(&list.elts),
            Expr::Tuple(tuple) => all(&tuple.elts),
            Expr::Set(set) => all(&set.elts),
            Expr::Dict(dict) => {
                dict.keys
                    .iter()
                    .all(|key| key.as_ref().is_some_and(|key| self.closes(key, ran)))
                    && dict.values.iter().all(|value| self.closes(value, ran))
            }
            Expr::BoolOp(op) => all(&op.values),
            Expr::BinOp(op) => self.closes(&op.left, ran) && self.closes(&op.right, ran),
            Expr::UnaryOp(op) => self.closes(&op.operand, ran),
            Expr::Compare(compare) => {
                self.closes(&compare.left, ran)
                    && compare
                        .comparators
                        .iter()
                        .all(|value| self.closes(value, ran))
            }
            Expr::IfExp(branch) => {
                self.closes(&branch.test, ran)
                    && self.closes(&branch.body, ran)
                    && self.closes(&branch.orelse, ran)
            }
            Expr::Subscript(subscript) => {
                self.closes(&subscript.value, ran) && self.closes(&subscript.slice, ran)
            }
            Expr::Slice(slice) => [&slice.lower, &slice.upper, &slice.step]
                .into_iter()
                .flatten()
                .all(|bound| self.closes(bound, ran)),
            Expr::JoinedStr(text) => all(&text.values),
            Expr::FormattedValue(value) => {
                self.closes(&value.value, ran)
                    && value
                        .format_spec
                        .as_ref()
                        .is_none_or(|spec| self.closes(spec, ran))
            }
            Expr::Call(call) => {
                all(&call.args)
                    && call
                        .keywords
                        .iter()
                        .all(|keyword| self.closes(&keyword.value, ran))
                    && self.callee_closes(&call.func, ran)
            }
            _ => false,
        }
    }

    fn callee_closes(&self, callee: &Expr, ran: &mut bool) -> bool {
        match callee {
            Expr::Name(name) => {
                let name = name.id.as_str();
                BUILTINS.contains(&name) && !self.names.contains(name)
            }
            Expr::Attribute(attribute) => {
                if let Some((method, _, _)) = &self.rival
                    && attribute.attr.as_str() == *method
                    && self.is_rival(&attribute.value)
                {
                    *ran = true;
                    return true;
                }
                // Every value in scope is a builtin one, so the method is too.
                self.closes(&attribute.value, ran)
            }
            _ => false,
        }
    }

    /// `Rival`, `Rival()`, or a local holding one.
    fn is_rival(&self, expr: &Expr) -> bool {
        let Some((_, class, instances)) = &self.rival else {
            return false;
        };
        match expr {
            Expr::Name(name) => name.id.as_str() == *class || instances.contains(name.id.as_str()),
            _ => constructs(expr, class),
        }
    }
}

/// `Rival()`: a class without `__init__` takes no argument.
fn constructs(expr: &Expr, class: &str) -> bool {
    matches!(expr, Expr::Call(call)
        if call.args.is_empty()
            && call.keywords.is_empty()
            && matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == class))
}

/// The one plain name `stmt` assigns, with the assigned value.
fn assigned(stmt: &Stmt) -> Option<(&str, &Expr)> {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, assign.value.as_ref()),
            _ => return None,
        },
        Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
        _ => return None,
    };
    match target {
        Expr::Name(name) => Some((name.id.as_str(), value)),
        _ => None,
    }
}

fn is_docstring(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(expr)
        if matches!(expr.value.as_ref(), Expr::Constant(value)
            if matches!(value.value, Constant::Str(_))))
}

/// Whether a class-body function computes its result from its own arguments
/// and nothing else. `binding_only` says it is undecorated or decorated with
/// exactly `@staticmethod` or `@classmethod`; `takes_receiver` that its first
/// parameter is the instance or the class, which the body must not read.
pub(super) fn is_closed_method(
    args: &ast::Arguments,
    body: &[Stmt],
    imports: &[PythonImport],
    binding_only: bool,
    takes_receiver: bool,
) -> bool {
    if !binding_only || args.vararg.is_some() || args.kwarg.is_some() {
        return false;
    }
    let mut parameters = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs);
    let empty = Scope {
        names: BTreeSet::new(),
        rival: None,
    };
    let defaults_close = parameters.clone().all(|parameter| {
        parameter
            .default
            .as_ref()
            .is_none_or(|default| empty.closes(default, &mut false))
    });
    // A builtin the module imports under its own name is not that builtin.
    if !defaults_close
        || imports
            .iter()
            .any(|import| import.alias == "*" || BUILTINS.contains(&import.alias.as_str()))
    {
        return false;
    }
    if takes_receiver && parameters.next().is_none() {
        return false;
    }
    let mut names: BTreeSet<&str> = parameters
        .map(|parameter| parameter.def.arg.as_str())
        .collect();
    collect_locals(body, &mut names);
    statements_close(body, &Scope { names, rival: None })
}

fn collect_locals<'a>(body: &'a [Stmt], names: &mut BTreeSet<&'a str>) {
    for stmt in body {
        if let Some((name, _)) = assigned(stmt) {
            names.insert(name);
        } else if let Stmt::If(branch) = stmt {
            collect_locals(&branch.body, names);
            collect_locals(&branch.orelse, names);
        }
    }
}

fn statements_close(body: &[Stmt], scope: &Scope<'_>) -> bool {
    body.iter().all(|stmt| match stmt {
        Stmt::Pass(_) => true,
        Stmt::Return(value) => value
            .value
            .as_ref()
            .is_none_or(|value| scope.closes(value, &mut false)),
        Stmt::If(branch) => {
            scope.closes(&branch.test, &mut false)
                && statements_close(&branch.body, scope)
                && statements_close(&branch.orelse, scope)
        }
        _ if is_docstring(stmt) => true,
        _ => assigned(stmt).is_some_and(|(_, value)| scope.closes(value, &mut false)),
    })
}

/// Per method name, the classes that define it in closed form. A class whose
/// file or method is not the only one of its name is left out.
pub(super) fn closed_rivals(owners: &[PythonOwner]) -> HashMap<String, Arc<Vec<ClosedRival>>> {
    let mut definitions: BTreeMap<(&Path, &str, &str), Vec<&PythonOwner>> = BTreeMap::new();
    for owner in owners.iter().filter(|owner| {
        matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
    }) {
        definitions
            .entry((&owner.file, &owner.class_path, &owner.name))
            .or_default()
            .push(owner);
    }
    let mut rivals: HashMap<String, Vec<ClosedRival>> = HashMap::new();
    for ((file, class, method), definitions) in definitions {
        let [definition] = definitions.as_slice() else {
            continue;
        };
        let facts = &definition.class_facts;
        if facts.closed_method
            && facts.plain
            && facts.no_bases
            && !class.contains('.')
            && definition.ambiguous_src_modules.is_empty()
            && !facts.methods.iter().any(|name| name.starts_with("__"))
        {
            rivals
                .entry(method.to_string())
                .or_default()
                .push(ClosedRival {
                    class: class.to_string(),
                    file: file.to_path_buf(),
                });
        }
    }
    rivals
        .into_iter()
        .map(|(method, rivals)| (method, Arc::new(rivals)))
        .collect()
}

/// Whether `test` runs the owner's method name only on a [`ClosedRival`] and
/// nothing in its body could have run the owner (see the module docs).
pub(super) fn runs_only_a_closed_rival(test: &PythonTest, owner: &PythonOwner) -> bool {
    owner
        .class_facts
        .closed_rivals
        .iter()
        .filter(|rival| rival.file != owner.file || rival.class != owner.class_path)
        .any(|rival| {
            let modules = owner_module_paths(&rival.file);
            let mut named = test
                .imports
                .iter()
                .filter(|import| import.imported == rival.class);
            let (Some(import), None) = (named.next(), named.next()) else {
                return false;
            };
            modules.contains(&import.source_module)
                && !test.imports.iter().any(|other| {
                    other.alias == "*"
                        || BUILTINS.contains(&other.alias.as_str())
                        || (other.alias == import.alias && other != import)
                })
                && body_runs_only(&test.body_text, &import.alias, &owner.name)
        })
}

fn body_runs_only(body_text: &str, class: &str, method: &str) -> bool {
    let source = dedent(body_text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-test-body>"), &source)
    else {
        return false;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return false;
    };
    let args = &function.args;
    if !function.decorator_list.is_empty()
        || !args.posonlyargs.is_empty()
        || !args.args.is_empty()
        || !args.kwonlyargs.is_empty()
        || args.vararg.is_some()
        || args.kwarg.is_some()
        || count_bindings(&function.body, class) != 0
    {
        return false;
    }
    let mut names = BTreeSet::new();
    let mut instances = BTreeSet::new();
    for (name, value) in function.body.iter().filter_map(assigned) {
        if constructs(value, class) {
            instances.insert(name);
        } else {
            names.insert(name);
        }
    }
    if !names.is_disjoint(&instances) {
        return false;
    }
    let scope = Scope {
        names,
        rival: Some((method, class, instances)),
    };
    let mut ran = false;
    let closed = function.body.iter().all(|stmt| match stmt {
        Stmt::Pass(_) => true,
        Stmt::Assert(assert) => {
            scope.closes(&assert.test, &mut ran)
                && assert
                    .msg
                    .as_ref()
                    .is_none_or(|message| scope.closes(message, &mut ran))
        }
        Stmt::Expr(expr) => scope.closes(&expr.value, &mut ran),
        _ => assigned(stmt)
            .is_some_and(|(_, value)| constructs(value, class) || scope.closes(value, &mut ran)),
    });
    closed && ran
}
