//! Classes a test module defines itself, read so that a `.method(` call on an
//! instance of one of them is not mistaken for a call of a same-named owner
//! method (#17644: `FakeClient().get("/")` is not `StatusView.get`).
//!
//! Only a plain class qualifies: defined once at module level, with no
//! decorators but `@dataclass` (whose class records no method), no base other than `object`, no class keywords, and a module
//! that does not also import or assign its name. An instance dispatches to
//! a directly defined method only if a decorator, a class binding or an
//! instance attribute cannot replace that method. A dispatch hook the class
//! body assigns (`__new__ = ...`) or a write of the method anywhere else in
//! the module (`client.get = ...`, `monkeypatch.setattr(FakeClient, "get",
//! ...)`) can, so the class then does not record that method. A method body
//! that stores `__class__` or writes into the instance `__dict__` can replace
//! any of them, so the class then records none.
//!
//! A class that may delegate to the owner records no method: a test double
//! whose `get` calls `StatusView(False).get(None)`, or calls `self._call(...)`
//! which does, still drives the owner. Every method body of the class must
//! make no call other than a builtin (`len`, `dict`, ...) or the construction
//! of a module class that defines no method, and name nothing the module
//! imports, defines as a function or assigns at module level, in its parameter
//! defaults too. A name the method binds itself is not the builtin or the
//! module class. A module with a star import records no method, and only the
//! classes written after it, whose names it cannot rebind.

use super::module_callees::{own_scope_bindings, own_scope_binds};
use super::module_constants::{
    assigned_attribute_names, visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::result_unread_store::deaf_stand_in::stand_in::names_none_of;
use super::sink_alignment::argument_names;
use rustpython_parser::ast::{
    Arguments, Constant, Expr, ExprCall, ExprContext, Ranged, Stmt, StmtClassDef,
};
use std::collections::HashMap;

/// A plain class the test module defines and the method names its body
/// defines directly.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct TestModuleClass {
    pub(super) name: String,
    pub(super) methods: Vec<String>,
    /// Attributes whose store runs code of the class
    /// ([`intercepted_attributes`]).
    #[serde(default)]
    pub(super) intercepted: Vec<String>,
    /// Methods that never name what they are called with (`def get(self,
    /// key): return 5`), whatever else they do ([`deaf_methods`]).
    #[serde(default)]
    pub(super) deaf: Vec<String>,
}

impl TestModuleClass {
    pub(super) fn defines(&self, method: &str) -> bool {
        self.methods.iter().any(|name| name == method)
    }
}

/// The plain module-level classes in `statements` (see the module docs).
pub(super) fn plain_module_classes(statements: &[Stmt]) -> Vec<TestModuleClass> {
    if !statements
        .iter()
        .any(|stmt| matches!(stmt, Stmt::ClassDef(_)))
    {
        return Vec::new();
    }
    // Whatever an earlier statement bound, a class after it takes the name.
    let last_star = statements.iter().rposition(has_star_import);
    let after_star = last_star.map_or(statements, |index| &statements[index + 1..]);
    let Some(mut bindings) = binding_counts(after_star) else {
        return Vec::new();
    };
    let builtin_decorators = ["staticmethod", "classmethod"]
        .into_iter()
        .filter(|name| !bindings.contains_key(*name))
        .collect::<Vec<_>>();
    // A unique class definition is not an imported or assigned delegate
    // name. Calls to its constructor are checked separately below.
    let plain: Vec<_> = after_star
        .iter()
        .filter_map(|statement| {
            let Stmt::ClassDef(class) = statement else {
                return None;
            };
            let name = class.name.as_str();
            if bindings.get(name) != Some(&1) {
                return None;
            }
            bindings.remove(name);
            (class
                .decorator_list
                .iter()
                .all(|decorator| is_standard_dataclass(statements, decorator))
                && class.keywords.is_empty()
                && class
                    .bases
                    .iter()
                    .all(|base| matches!(base, Expr::Name(base) if base.id.as_str() == "object")))
            .then_some(class)
        })
        .collect();
    // `@dataclass` writes its own `__init__`, which this reading does not
    // see, so calling such a class may run anything a field default names.
    let undecorated: Vec<_> = plain
        .iter()
        .copied()
        .filter(|class| class.decorator_list.is_empty())
        .collect();
    let inert = inert_module_classes(&undecorated);
    let writes: Vec<_> = if plain.is_empty() {
        Vec::new()
    } else {
        statements
            .iter()
            .map(|statement| (statement.range(), member_writes(statement)))
            .collect()
    };
    // `exec("Stub.get = ..")` writes what no statement shows.
    let mut runs_text = false;
    visit_exprs_in_statements(statements, &mut |expr| {
        runs_text |= matches!(expr, Expr::Name(name)
            if matches!(name.id.as_str(), "exec" | "eval"));
    });
    let mut classes = Vec::new();
    for class in plain {
        let Some(members) = binding_counts(&class.body) else {
            continue;
        };
        let defined: Vec<_> = class
            .body
            .iter()
            .filter_map(|member| match member {
                Stmt::FunctionDef(function) => Some((
                    function.name.as_str(),
                    &function.body,
                    &function.decorator_list,
                    &function.args,
                )),
                Stmt::AsyncFunctionDef(function) => Some((
                    function.name.as_str(),
                    &function.body,
                    &function.decorator_list,
                    &function.args,
                )),
                _ => None,
            })
            .collect();
        let mut methods: Vec<String> = defined
            .iter()
            .map(|(method, ..)| method.to_string())
            .collect();
        // A decorator or a second binding can replace the method altogether.
        // One method that may reach the owner makes even a sibling call
        // through `self` a possible path to it.
        let hooked = DISPATCH_HOOKS.iter().any(|hook| {
            members.contains_key(*hook) && !defined.iter().any(|(method, ..)| method == hook)
        });
        let delegating = defined.iter().any(|(method, body, decorators, args)| {
            // The builtin descriptors only change how the receiver is passed.
            // A class or module binding can replace either decorator.
            let wrapped = decorators.iter().any(|decorator| {
                !matches!(decorator, Expr::Name(name)
                    if builtin_decorators.contains(&name.id.as_str())
                        && !members.contains_key(name.id.as_str()))
            });
            wrapped
                || members.get(*method) != Some(&1)
                || may_delegate(body, args, &bindings, &inert, &methods)
        });
        // A star import can bind the owner's class under any name.
        let dataclass = !class.decorator_list.is_empty();
        if last_star.is_some() || hooked || delegating || dataclass {
            methods.clear();
        }
        // The class's own methods are read above, where a write on another
        // parameter is told apart from one on the instance.
        for (_, written) in writes.iter().filter(|(range, _)| *range != class.range()) {
            methods.retain(|method| !written.may_replace(method));
        }
        classes.push(TestModuleClass {
            name: class.name.to_string(),
            methods,
            intercepted: intercepted_attributes(&class.body),
            deaf: deaf_methods(class, &members, &builtin_decorators, |method| {
                runs_text
                    || writes
                        .iter()
                        .any(|(_, written)| written.may_replace(method))
            }),
        });
    }
    classes
}

/// The methods of `class` that name none of their parameters but the instance,
/// so that a call on an instance runs the same whatever it is given (#23305).
/// `replaced` is asked whether some code of the module may put another function
/// in the method's place.
fn deaf_methods(
    class: &StmtClassDef,
    members: &HashMap<String, usize>,
    builtin_decorators: &[&str],
    replaced: impl Fn(&str) -> bool,
) -> Vec<String> {
    if DISPATCH_HOOKS
        .iter()
        .any(|hook| *hook != "__init__" && members.contains_key(*hook))
        // An instance that is false gives way to a default (`c or Client()`).
        || ["__bool__", "__len__"]
            .iter()
            .any(|method| members.contains_key(*method))
    {
        return Vec::new();
    }
    let builtin = |decorator: &Expr, wanted: &str| {
        matches!(decorator, Expr::Name(name) if name.id.as_str() == wanted)
            && builtin_decorators.contains(&wanted)
            && !members.contains_key(wanted)
    };
    class
        .body
        .iter()
        .filter_map(|member| match member {
            Stmt::FunctionDef(function) => Some((
                &function.name,
                &function.body,
                &function.decorator_list,
                &function.args,
            )),
            Stmt::AsyncFunctionDef(function) => Some((
                &function.name,
                &function.body,
                &function.decorator_list,
                &function.args,
            )),
            _ => None,
        })
        .filter(|(name, body, decorators, args)| {
            let first = args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .next()
                .map(|arg| arg.def.arg.as_str());
            // `def get(*args)` holds the instance and the rest.
            let Some(first) = first else {
                return false;
            };
            let instance = match decorators.as_slice() {
                [] => Some(first),
                [only] if builtin(only, "classmethod") => Some(first),
                [only] if builtin(only, "staticmethod") && !matches!(first, "self" | "cls") => None,
                _ => return false,
            };
            let mut parameters = argument_names(args);
            parameters.retain(|parameter| Some(parameter.as_str()) != instance);
            // `sys._getframe()` and `inspect.currentframe()` show the arguments.
            parameters.extend(["sys".to_string(), "inspect".to_string()]);
            members.get(name.as_str()) == Some(&1)
                && names_none_of(&parameters, |visit| {
                    visit_exprs_in_statements(body, &mut |expr| visit(expr));
                })
                && !replaced(name.as_str())
        })
        .map(|(name, ..)| name.to_string())
        .collect()
}

/// Whether `decorator` is the standard library's `dataclass`, bare or called
/// with options, under its own name, which the module binds only once.
fn is_standard_dataclass(statements: &[Stmt], decorator: &Expr) -> bool {
    let decorator = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let imports = |name: &str, from: bool| {
        let import = statements.iter().find(|statement| match statement {
            Stmt::ImportFrom(import) if from => {
                import.module.as_deref() == Some("dataclasses")
                    && import.level.is_none_or(|level| level.to_u32() == 0)
                    && import
                        .names
                        .iter()
                        .any(|alias| alias.name.as_str() == name && alias.asname.is_none())
            }
            Stmt::Import(import) if !from => import
                .names
                .iter()
                .any(|alias| alias.name.as_str() == name && alias.asname.is_none()),
            _ => false,
        });
        import.is_some_and(|import| {
            !binds_elsewhere(statements, name, import) && !statements.iter().any(has_star_import)
        })
    };
    match decorator {
        Expr::Name(name) => name.id.as_str() == "dataclass" && imports("dataclass", true),
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "dataclass"
                && matches!(attribute.value.as_ref(), Expr::Name(module)
                    if module.id.as_str() == "dataclasses")
                && imports("dataclasses", false)
                && !stores_attribute(statements, "dataclass")
        }
        _ => false,
    }
}

/// Whether any statement but `import`, at any depth, binds `name`.
fn binds_elsewhere(statements: &[Stmt], name: &str, import: &Stmt) -> bool {
    let mut found = false;
    super::module_constants::visit_statements(statements, &mut |statement| {
        found |= module_binds_name_elsewhere(std::slice::from_ref(statement), name, import)
            || matches!(statement, Stmt::Global(global)
                if global.names.iter().any(|other| other.as_str() == name));
    });
    found
}

/// Whether a module-level statement other than `class_def` binds `name`: a
/// second class or function definition, an import or an assignment.
fn module_binds_name_elsewhere(statements: &[Stmt], name: &str, class_def: &Stmt) -> bool {
    let target_is =
        |target: &Expr| matches!(target, Expr::Name(target) if target.id.as_str() == name);
    statements
        .iter()
        .filter(|statement| !std::ptr::eq(*statement, class_def))
        .any(|statement| match statement {
            Stmt::ClassDef(other) => other.name.as_str() == name,
            Stmt::FunctionDef(other) => other.name.as_str() == name,
            Stmt::AsyncFunctionDef(other) => other.name.as_str() == name,
            Stmt::Import(import) => import.names.iter().any(|alias| {
                alias.asname.as_ref().map_or_else(
                    || alias.name.split('.').next() == Some(name),
                    |asname| asname.as_str() == name,
                )
            }),
            Stmt::ImportFrom(import) => import.names.iter().any(|alias| {
                alias.name.as_str() == "*"
                    || alias
                        .asname
                        .as_ref()
                        .map_or(alias.name.as_str() == name, |asname| {
                            asname.as_str() == name
                        })
            }),
            Stmt::Assign(assign) => assign.targets.iter().any(target_is),
            Stmt::AnnAssign(assign) => target_is(&assign.target),
            Stmt::AugAssign(assign) => target_is(&assign.target),
            _ => false,
        })
}

/// Whether a statement assigns an attribute called `name`.
fn stores_attribute(statements: &[Stmt], name: &str) -> bool {
    let is_it = |target: &Expr| matches!(target, Expr::Attribute(attribute) if attribute.attr.as_str() == name);
    let mut found = false;
    super::module_constants::visit_statements(statements, &mut |statement| {
        found |= match statement {
            Stmt::Assign(assign) => assign.targets.iter().any(is_it),
            Stmt::AnnAssign(assign) => is_it(&assign.target),
            _ => false,
        };
    });
    found
}

/// Whether `statement` is or holds `from x import *`.
fn has_star_import(statement: &Stmt) -> bool {
    let mut star = false;
    visit_statements(std::slice::from_ref(statement), &mut |inner| {
        star |= matches!(inner, Stmt::ImportFrom(import)
            if import.names.iter().any(|alias| alias.name.as_str() == "*"));
    });
    star
}

/// The attributes whose store on an instance runs code of the class: a
/// property (its setter may raise), a name the class body binds to a call
/// (which may build a descriptor), or `*` when the class defines
/// `__setattr__` or `__setitem__`.
pub(super) fn intercepted_attributes(members: &[Stmt]) -> Vec<String> {
    let mut names = Vec::new();
    for member in members {
        match member {
            Stmt::FunctionDef(function) => {
                if matches!(function.name.as_str(), "__setattr__" | "__setitem__") {
                    names.push("*".to_string());
                } else if !function.decorator_list.is_empty() {
                    names.push(function.name.to_string());
                }
            }
            Stmt::Assign(assign) if !matches!(*assign.value, Expr::Constant(_)) => {
                for target in &assign.targets {
                    assigned_names(target, &mut names);
                }
            }
            Stmt::AnnAssign(assign)
                if assign
                    .value
                    .as_ref()
                    .is_some_and(|value| !matches!(**value, Expr::Constant(_))) =>
            {
                assigned_names(&assign.target, &mut names);
            }
            _ => {}
        }
    }
    names
}

fn assigned_names(target: &Expr, names: &mut Vec<String>) {
    match target {
        Expr::Name(name) => names.push(name.id.to_string()),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .for_each(|element| assigned_names(element, names)),
        Expr::List(list) => list
            .elts
            .iter()
            .for_each(|element| assigned_names(element, names)),
        Expr::Starred(starred) => assigned_names(&starred.value, names),
        _ => {}
    }
}

/// Names that change what a class builds or how its instances look up a
/// method, when something other than a `def` in the class body binds them.
const DISPATCH_HOOKS: [&str; 6] = [
    "__bases__",
    "__class__",
    "__dict__",
    "__getattribute__",
    "__init__",
    "__new__",
];

/// The members a module statement may write on some object. The object is not
/// resolved: a write on an unrelated one only keeps a relation.
struct MemberWrites {
    names: Vec<String>,
    /// A `setattr` or patch call whose member name is not a literal.
    unread: bool,
}

impl MemberWrites {
    fn may_replace(&self, method: &str) -> bool {
        self.unread
            || self
                .names
                .iter()
                .any(|name| name == method || DISPATCH_HOOKS.contains(&name.as_str()))
    }
}

fn member_writes(statement: &Stmt) -> MemberWrites {
    let statements = std::slice::from_ref(statement);
    let mut writes = MemberWrites {
        names: assigned_attribute_names(statements),
        unread: false,
    };
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Call(call) = expr {
            written_by_call(call, &mut writes);
        }
    });
    writes.unread |= may_write_instance_dict(statements);
    writes
}

/// Whether the statements read an instance `__dict__` and also write into
/// some mapping: `self.__dict__["get"] = impl`, or the same through a local
/// alias. The key and the mapping are not resolved.
fn may_write_instance_dict(statements: &[Stmt]) -> bool {
    let mut reads = false;
    let mut writes = false;
    visit_exprs_in_statements(statements, &mut |expr| match expr {
        Expr::Attribute(attr) => reads |= attr.attr.as_str() == "__dict__",
        Expr::Subscript(subscript) => writes |= subscript.ctx != ExprContext::Load,
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Name(name) => reads |= name.id.as_str() == "vars",
            Expr::Attribute(attr) => {
                writes |= matches!(attr.attr.as_str(), "__setitem__" | "setdefault" | "update");
            }
            _ => {}
        },
        _ => {}
    });
    visit_statements(statements, &mut |statement| {
        writes |= matches!(statement, Stmt::AugAssign(_));
    });
    reads && writes
}

/// `setattr(obj, "get", ...)`, `monkeypatch.setattr("pkg.Fake.get", ...)`,
/// `patch.object(Fake, "get", ...)`, `patch("pkg.Fake.get")` and
/// `patch.multiple(Fake, get=...)`.
fn written_by_call(call: &ExprCall, writes: &mut MemberWrites) {
    let (callee, base) = match call.func.as_ref() {
        Expr::Name(name) => (name.id.as_str(), None),
        Expr::Attribute(attr) => (
            attr.attr.as_str(),
            match attr.value.as_ref() {
                Expr::Name(name) => Some(name.id.as_str()),
                Expr::Attribute(inner) => Some(inner.attr.as_str()),
                _ => None,
            },
        ),
        _ => return,
    };
    let writes_member = matches!(callee, "setattr" | "delattr" | "__setattr__" | "patch")
        || (matches!(callee, "object" | "multiple") && base == Some("patch"));
    if !writes_member {
        return;
    }
    if callee == "multiple" {
        // An unpacked mapping (`**members`) names its members elsewhere.
        writes.unread |= call.keywords.iter().any(|keyword| keyword.arg.is_none());
        writes.names.extend(
            call.keywords
                .iter()
                .filter_map(|keyword| keyword.arg.as_ref().map(ToString::to_string)),
        );
        return;
    }
    let literal = call
        .args
        .iter()
        .take(2)
        .chain(call.keywords.iter().map(|keyword| &keyword.value))
        .filter_map(|arg| match arg {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(text) => text.rsplit('.').next(),
                _ => None,
            },
            _ => None,
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    // `client.patch(url)` is a request: only a mock's `patch` leaves its
    // target unread.
    writes.unread |=
        literal.is_empty() && (callee != "patch" || base.is_none_or(|base| base.contains("mock")));
    writes.names.extend(literal);
}

/// Count unpacked targets and match captures individually. Only a star
/// import can bind arbitrary names in this walk.
fn binding_counts(statements: &[Stmt]) -> Option<HashMap<String, usize>> {
    let mut counts = HashMap::new();
    own_scope_bindings(statements, &mut |name| {
        *counts.entry(name.to_owned()).or_default() += 1;
    });
    (!counts.contains_key("*")).then_some(counts)
}

/// Module-level classes whose construction runs no code of the module: no
/// decorators, keywords or bases other than `object`, and no method defined
/// or dispatch hook assigned in the body (`class FakeResponse: status_code =
/// 200`).
fn inert_module_classes(plain: &[&StmtClassDef]) -> Vec<String> {
    plain
        .iter()
        .filter(|class| {
            !class.body.iter().any(|member| {
                matches!(
                    member,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                )
            }) && !DISPATCH_HOOKS
                .iter()
                .any(|hook| own_scope_binds(&class.body, hook))
        })
        .map(|class| class.name.to_string())
        .collect()
}

/// Builtins a method body may call without reaching module code; a module
/// binding of the same name is a delegate name and still counts.
const INERT_BUILTINS: [&str; 18] = [
    "abs",
    "bool",
    "bytes",
    "dict",
    "float",
    "frozenset",
    "int",
    "isinstance",
    "len",
    "list",
    "max",
    "min",
    "repr",
    "round",
    "set",
    "sorted",
    "str",
    "tuple",
];

/// Whether a method body may call through to an owner: it names an imported
/// binding, a module-level function or a module-level assigned name, or makes
/// any call other than an inert builtin or the construction of an inert
/// module class. Calls on `self`/`cls`, on parameters and on attributes all
/// count, so a sibling method or a stored callable cannot hide delegation.
fn may_delegate(
    body: &[Stmt],
    args: &Arguments,
    bindings: &HashMap<String, usize>,
    inert: &[String],
    methods: &[String],
) -> bool {
    let mut delegates = false;
    let is_parameter = |name: &str| {
        args.posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .map(|arg| &arg.def)
            .chain(args.vararg.as_deref())
            .chain(args.kwarg.as_deref())
            .any(|arg| arg.arg.as_str() == name)
    };
    let mut inspect = |expr: &Expr| match expr {
        Expr::Name(name) => {
            delegates |= bindings.contains_key(name.id.as_str());
        }
        // An instance attribute can override a class method, for example
        // `self.get = impl` with an owner method injected into `__init__`.
        // `self.__class__ = kind` replaces every method at once.
        Expr::Attribute(attr) if attr.ctx != ExprContext::Load => {
            let written = attr.attr.as_str();
            if DISPATCH_HOOKS.contains(&written) || methods.iter().any(|method| method == written) {
                // A distinct parameter is not the bound receiver. A local
                // assignment could alias it back to `self`.
                let other_parameter = matches!(attr.value.as_ref(), Expr::Name(base)
                    if args.posonlyargs.iter().chain(&args.args).skip(1).chain(&args.kwonlyargs)
                        .any(|arg| arg.def.arg == base.id)
                        && !own_scope_binds(body, base.id.as_str()));
                delegates |= !other_parameter;
            }
        }
        Expr::Call(call) => {
            let inert_call = matches!(
                call.func.as_ref(),
                Expr::Name(name)
                    if (INERT_BUILTINS.contains(&name.id.as_str())
                        || inert.iter().any(|class| class == name.id.as_str()))
                        && !is_parameter(name.id.as_str())
                        && !own_scope_binds(body, name.id.as_str())
            );
            delegates |= !inert_call;
        }
        _ => {}
    };
    visit_exprs_in_statements(body, &mut inspect);
    for default in args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .filter_map(|arg| arg.default.as_deref())
    {
        walk_expr(default, &mut inspect);
    }
    // The statement expression walker reads match subjects and case bodies,
    // but guards can also call the owner before selecting a case.
    visit_statements(body, &mut |stmt| {
        if let Stmt::Match(statement) = stmt {
            for guard in statement
                .cases
                .iter()
                .filter_map(|case| case.guard.as_deref())
            {
                walk_expr(guard, &mut inspect);
            }
        }
    });
    delegates || may_write_instance_dict(body)
}

#[cfg(test)]
mod tests;
