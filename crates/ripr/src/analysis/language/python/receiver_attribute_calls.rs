//! Method calls a function makes through a typed receiver, read from one
//! module's parse (#19633, extended #11914):
//!
//! - `TextWrapper().indent_only(...)` on an object built in place, and
//!   `wrapper.indent_only(...)` when `wrapper` binds once to `TextWrapper()`
//!   in the function or in a statement of the module's own body, where the
//!   class is one of the module or a once-imported class name;
//! - `out.flags.is_(...)` when `out: Output` and `self.flags = Flags()` in
//!   `Output.__init__`.
//!
//! The result names, per function or method of the module, the methods of
//! the module's own classes it calls that way (`Flags.is_`). It feeds the
//! reach-only helper relation and nothing else: a test that reaches the
//! caller may run the method, and no oracle is read through the edge.
//!
//! Every condition withholds. The receiver is a parameter annotated with a
//! top-level class of the module (or `self` in a method of one), bound
//! nowhere else in the function, or a local the function binds exactly once,
//! in a statement of its own body, to a direct construction of such a class.
//! A `nonlocal` or `global` declaration of the receiver's name in the function
//! drops it. Or it is a name the module binds exactly once, in a plain
//! assignment of its own body, to such a construction, that no `global`
//! declaration, walrus or attribute store of the module names and no parameter
//! or binding of the function hides. That class's single, undecorated `__init__`
//! assigns the attribute directly, `self.<attr> = <Class>(...)`, and nothing
//! in the module stores an attribute of that name again, on any receiver.
//! Both classes are written without bases, keywords, decorators or an
//! attribute hook (`__new__`, `__getattr__`, `__getattribute__`,
//! `__setattr__`), and no class of the module names the receiver's class as
//! a base, and none is bound to a second name. A lambda parameter or
//! comprehension target that reuses the receiver's name drops it, and so does
//! a walrus in a lambda's default. A call written in a lambda body or a
//! generator expression is not counted, and a local receiver counts only
//! after the statement that constructs it.
//! The constructed class defines the method once, undecorated, in its own
//! body, and nothing in the module stores an attribute of the method's name.
//! A module whose bindings cannot be enumerated, or that names `setattr`,
//! `delattr`, `vars`, `__setattr__`, `__delattr__`, `__dict__` or `__class__`, yields
//! nothing.
//!
//! Not seen: a subclass in another module that replaces the attribute, and
//! an attribute store another module makes.

use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Ranged, Stmt};
use rustpython_parser::text_size::{TextRange, TextSize};
use std::collections::HashMap;

use super::PythonImport;
use super::module_callees::{own_scope_binds, own_scope_expressions};
use super::module_constants::{
    nested_scope_may_bind, visit_exprs_in_statements, visit_statements, walk_expr,
};

fn imported_class_symbol(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_uppercase())
        && name.chars().any(|ch| ch.is_ascii_lowercase())
}

/// For each function (`name`) or method (`Class.name`) of the module, the
/// `Class.method` names it calls through an attribute of a typed receiver.
/// Callee on a class imported from another module: `{source_module}::{Class.method}`.
pub(super) const RECEIVER_IMPORT_CALLEE_SEP: &str = "::";

/// Sorted and without duplicates; a function with none is absent.
pub(super) fn receiver_method_callees(
    module: &[Stmt],
    module_rebound_names: &[String],
    imports: &[PythonImport],
) -> HashMap<String, Vec<String>> {
    let mut found = HashMap::new();
    if module_rebound_names.iter().any(|name| name == "*") {
        return found;
    }
    let bound_once = |name: &str| !module_rebound_names.iter().any(|rebound| rebound == name);
    let classes: HashMap<&str, &ast::StmtClassDef> = module
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::ClassDef(class)
                if class.decorator_list.is_empty()
                    && class.bases.is_empty()
                    && class.keywords.is_empty()
                    && bound_once(class.name.as_str())
                    && !["__new__", "__getattribute__", "__getattr__", "__setattr__"]
                        .iter()
                        .any(|hook| own_scope_binds(&class.body, hook)) =>
            {
                Some((class.name.as_str(), class))
            }
            _ => None,
        })
        .collect();

    // Attribute stores by attribute name, on any receiver, anywhere in the
    // module; and whether the module can write attributes by another route.
    let mut stores: HashMap<String, usize> = HashMap::new();
    let mut dynamic = false;
    visit_exprs_in_statements(module, &mut |expr| match expr {
        Expr::Attribute(attribute) => {
            if attribute.ctx != ExprContext::Load {
                *stores.entry(attribute.attr.to_string()).or_default() += 1;
            }
            dynamic |= matches!(
                attribute.attr.as_str(),
                "__dict__"
                    | "__class__"
                    | "__setattr__"
                    | "__delattr__"
                    | "setattr"
                    | "delattr"
                    | "vars"
            );
        }
        Expr::Name(name) => {
            dynamic |= matches!(name.id.as_str(), "setattr" | "delattr" | "vars");
        }
        _ => {}
    });
    if dynamic {
        return found;
    }
    // A class of the module that some class names as a base: a parameter
    // annotated with it may hold a subclass that replaces the attribute.
    let mut subclassed: Vec<String> = Vec::new();
    visit_statements(module, &mut |stmt| {
        if let Stmt::ClassDef(class) = stmt {
            for base in &class.bases {
                walk_expr(base, &mut |expr| match expr {
                    Expr::Name(name) => subclassed.push(name.id.to_string()),
                    Expr::Attribute(attribute) => subclassed.push(attribute.attr.to_string()),
                    _ => {}
                });
            }
        }
    });

    // A class bound to another name (`Base = Output`) can be subclassed
    // through that name, which the base scan above does not resolve.
    let mut aliased: Vec<String> = Vec::new();
    let mut alias_value = |value: &Expr| {
        let elements = match value {
            Expr::Tuple(tuple) => tuple.elts.as_slice(),
            Expr::List(list) => list.elts.as_slice(),
            single => std::slice::from_ref(single),
        };
        for element in elements {
            if let Expr::Name(name) = element {
                aliased.push(name.id.to_string());
            }
        }
    };
    visit_statements(module, &mut |stmt| match stmt {
        Stmt::Assign(assign) => alias_value(&assign.value),
        Stmt::AnnAssign(assign) => {
            if let Some(value) = &assign.value {
                alias_value(value);
            }
        }
        _ => {}
    });
    visit_exprs_in_statements(module, &mut |expr| {
        if let Expr::NamedExpr(named) = expr {
            alias_value(&named.value);
        }
    });
    subclassed.extend(aliased);

    // (class, attribute) -> the class its `__init__` constructs there.
    let mut attribute_class: HashMap<(&str, &str), &str> = HashMap::new();
    for (class_name, class) in &classes {
        let Some(init) = single_method(class, "__init__") else {
            continue;
        };
        let Some(receiver) = first_parameter(&init.args) else {
            continue;
        };
        // A store of `__init__` anywhere may replace the one read here.
        if rebinds(&init.body, receiver, false) || stores.contains_key("__init__") {
            continue;
        }
        for stmt in &init.body {
            let Stmt::Assign(assign) = stmt else {
                continue;
            };
            let ([Expr::Attribute(target)], Expr::Call(call)) =
                (assign.targets.as_slice(), assign.value.as_ref())
            else {
                continue;
            };
            let (Expr::Name(target_receiver), Expr::Name(constructed)) =
                (target.value.as_ref(), call.func.as_ref())
            else {
                continue;
            };
            let attribute = target.attr.as_str();
            if target_receiver.id.as_str() == receiver
                && !subclassed.iter().any(|base| base == class_name)
                && stores.get(attribute) == Some(&1)
                && classes.contains_key(constructed.id.as_str())
                && !own_scope_binds(&class.body, attribute)
                // A parameter of `__init__` named like the class would be
                // the callee instead.
                && !binds_parameter(&init.args, constructed.id.as_str())
                && !own_scope_binds(&init.body, constructed.id.as_str())
                && let Some((constructed, _)) = classes.get_key_value(constructed.id.as_str())
            {
                attribute_class.insert((class_name, attribute), constructed);
            }
        }
    }
    // Classes imported once by name (`from pkg.textwrap import TextWrapper`,
    // including relative `from ._textwrap import TextWrapper`) may be
    // constructed as locals the same way as classes of this module (#11914).
    // The import's resolved `source_module` is recorded on each callee so a
    // stdlib or third-party `TextWrapper` cannot credit an unrelated owner.
    let mut import_counts: HashMap<String, usize> = HashMap::new();
    let mut imported_bindings: HashMap<String, (String, String)> = HashMap::new();
    for import in imports {
        if import.source_module.is_empty() {
            continue;
        }
        if !imported_class_symbol(import.imported.as_str()) {
            continue;
        }
        let local = import.alias.clone();
        if module_rebound_names.iter().any(|rebound| rebound == &local) {
            continue;
        }
        *import_counts.entry(local.clone()).or_default() += 1;
        imported_bindings.insert(
            local,
            (import.source_module.clone(), import.imported.clone()),
        );
    }
    imported_bindings.retain(|local, _| import_counts.get(local) == Some(&1));

    let push_callee = |callees: &mut Vec<String>, receiver_class: &str, method_name: &str| {
        if classes.contains_key(receiver_class) {
            callees.push(format!("{receiver_class}.{method_name}"));
        } else if let Some((source_module, imported_class)) = imported_bindings.get(receiver_class)
        {
            callees.push(format!(
                "{source_module}{RECEIVER_IMPORT_CALLEE_SEP}{imported_class}.{method_name}"
            ));
        }
    };

    let callable_method = |class: &str, method: &str| {
        if classes.get(class).is_some_and(|class| {
            single_method(class, method).is_some() && !stores.contains_key(method)
        }) {
            return true;
        }
        imported_bindings.contains_key(class) && !stores.contains_key(method)
    };
    // `_parser = Parser()` in the module's own body, for a name nothing in the
    // module binds again (#21667).
    let module_receivers: Vec<(&str, &str)> = module
        .iter()
        .filter_map(|stmt| {
            let Stmt::Assign(assign) = stmt else {
                return None;
            };
            let ([Expr::Name(name)], Expr::Call(call)) =
                (assign.targets.as_slice(), assign.value.as_ref())
            else {
                return None;
            };
            let Expr::Name(constructed) = call.func.as_ref() else {
                return None;
            };
            let class = constructed.id.as_str();
            (bound_once(name.id.as_str())
                && (classes.contains_key(class) || imported_bindings.contains_key(class)))
            .then_some((name.id.as_str(), class))
        })
        .collect();
    let mut scan = |qualified: String,
                    args: &ast::Arguments,
                    body: &[Stmt],
                    self_class: Option<&ast::StmtClassDef>| {
        // receiver name -> its class, and the offset from which the name
        // holds it (a local, only once its construction has run).
        let mut receivers: Vec<(&str, &str, TextSize)> = Vec::new();
        for arg in args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
        {
            let annotated = arg.def.annotation.as_deref().and_then(|annotation| {
                let name = match annotation {
                    Expr::Name(name) => name.id.as_str(),
                    Expr::Constant(constant) => match &constant.value {
                        Constant::Str(text) => text.as_str(),
                        _ => return None,
                    },
                    _ => return None,
                };
                // A method's annotation is read in its class's scope
                // first, where the name may be another class.
                if self_class.is_some_and(|class| own_scope_binds(&class.body, name)) {
                    return None;
                }
                classes.get_key_value(name).map(|(class, _)| *class)
            });
            if let Some(class) = annotated {
                receivers.push((arg.def.arg.as_str(), class, TextSize::default()));
            }
        }
        if let (Some(class), Some(receiver)) = (self_class, first_parameter(args))
            && !receivers.iter().any(|(name, _, _)| *name == receiver)
        {
            receivers.push((receiver, class.name.as_str(), TextSize::default()));
        }
        receivers.retain(|(name, _, _)| !rebinds(body, name, false));
        // A local the function binds once, in a statement of its own body, to
        // a direct construction of a class of the module (`out = Output()`).
        for stmt in body {
            let Stmt::Assign(assign) = stmt else {
                continue;
            };
            let ([Expr::Name(local)], Expr::Call(call)) =
                (assign.targets.as_slice(), assign.value.as_ref())
            else {
                continue;
            };
            let Expr::Name(constructed) = call.func.as_ref() else {
                continue;
            };
            let local = local.id.as_str();
            let bindings = body
                .iter()
                .filter(|stmt| own_scope_binds(std::slice::from_ref(*stmt), local))
                .count();
            if bindings != 1
                || binds_parameter(args, local)
                || rebinds(body, local, true)
                || binds_parameter(args, constructed.id.as_str())
                || own_scope_binds(body, constructed.id.as_str())
            {
                continue;
            }
            let constructed_name = constructed.id.as_str();
            let receiver_class = classes
                .get_key_value(constructed_name)
                .map(|(class, _)| *class)
                .or_else(|| {
                    imported_bindings
                        .contains_key(constructed_name)
                        .then_some(constructed_name)
                });
            if let Some(class) = receiver_class {
                receivers.push((local, class, assign.range().end()));
            }
        }
        // An object the module binds once, read by a function that does not
        // bind its name (#21667).
        for (name, class) in &module_receivers {
            if !binds_parameter(args, name) && !rebinds(body, name, false) {
                receivers.push((*name, *class, TextSize::default()));
            }
        }
        // A lambda parameter or a comprehension target of the same name is
        // another object where it is read.
        let mut shadowed: Vec<String> = Vec::new();
        own_scope_expressions(body, &mut |expr| {
            let mut shadow = |name: &str| {
                receivers.retain(|(receiver, _, _)| *receiver != name);
                shadowed.push(name.to_string());
            };
            match expr {
                Expr::Lambda(lambda) => {
                    // A walrus in a default runs where the lambda is written.
                    let mut rebound = Vec::new();
                    default_walrus_targets(lambda, &mut rebound);
                    for name in &rebound {
                        shadow(name);
                    }
                    for arg in lambda
                        .args
                        .posonlyargs
                        .iter()
                        .chain(&lambda.args.args)
                        .chain(&lambda.args.kwonlyargs)
                    {
                        shadow(arg.def.arg.as_str());
                    }
                    for arg in lambda.args.vararg.iter().chain(lambda.args.kwarg.iter()) {
                        shadow(arg.arg.as_str());
                    }
                }
                Expr::ListComp(ast::ExprListComp { generators, .. })
                | Expr::SetComp(ast::ExprSetComp { generators, .. })
                | Expr::DictComp(ast::ExprDictComp { generators, .. })
                | Expr::GeneratorExp(ast::ExprGeneratorExp { generators, .. }) => {
                    for generator in generators {
                        walk_expr(&generator.target, &mut |target| {
                            if let Expr::Name(name) = target {
                                shadow(name.id.as_str());
                            }
                        });
                    }
                }
                _ => {}
            }
        });
        // `Parser().run(...)`: the class an object built in place is of
        // (#21667).
        let built_class = |constructed: &Expr| -> Option<String> {
            let Expr::Name(constructed) = constructed else {
                return None;
            };
            let name = constructed.id.as_str();
            let known = classes.contains_key(name) || imported_bindings.contains_key(name);
            (known
                && !binds_parameter(args, name)
                && !rebinds(body, name, false)
                && !shadowed.iter().any(|bound| bound == name))
            .then(|| name.to_string())
        };
        let mut builds_in_place = false;
        own_scope_expressions(body, &mut |expr| {
            builds_in_place |= matches!(
                expr,
                Expr::Attribute(method)
                    if matches!(
                        method.value.as_ref(),
                        Expr::Call(construction) if built_class(&construction.func).is_some()
                    )
            );
        });
        if receivers.is_empty() && !builds_in_place {
            return;
        }
        // A lambda body or a generator expression runs only if something
        // calls or consumes it, which is not read: a call written there is
        // not one the function makes.
        let mut deferred: Vec<TextRange> = Vec::new();
        own_scope_expressions(body, &mut |expr| match expr {
            Expr::Lambda(lambda) => deferred.push(lambda.body.range()),
            Expr::GeneratorExp(generator) => deferred.push(generator.range()),
            _ => {}
        });
        let mut callees: Vec<String> = Vec::new();
        own_scope_expressions(body, &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            if deferred
                .iter()
                .any(|range| range.contains_range(call.range()))
            {
                return;
            }
            let Expr::Attribute(method) = call.func.as_ref() else {
                return;
            };
            let method_name = method.attr.as_str();
            match method.value.as_ref() {
                // `wrapper.indent_only(...)` on a typed local (#11914). Same-class
                // `self._split(...)` stays on the same-class caller route (#18332);
                // recording it here would spuriously mark the enclosing method as
                // an unfollowed receiver-attribute caller.
                Expr::Name(receiver) => {
                    if self_class.is_some() && first_parameter(args) == Some(receiver.id.as_str()) {
                        return;
                    }
                    let Some((_, receiver_class, _)) = receivers.iter().find(|(name, _, from)| {
                        *name == receiver.id.as_str() && call.range().start() >= *from
                    }) else {
                        return;
                    };
                    if callable_method(receiver_class, method_name) {
                        push_callee(&mut callees, receiver_class, method_name);
                    }
                }
                Expr::Call(construction) => {
                    if let Some(class) = built_class(&construction.func)
                        && callable_method(&class, method_name)
                    {
                        push_callee(&mut callees, &class, method_name);
                    }
                }
                Expr::Attribute(attribute) => {
                    if attribute_class.is_empty() {
                        return;
                    }
                    let Expr::Name(receiver) = attribute.value.as_ref() else {
                        return;
                    };
                    let Some((_, receiver_class, _)) = receivers.iter().find(|(name, _, from)| {
                        *name == receiver.id.as_str() && call.range().start() >= *from
                    }) else {
                        return;
                    };
                    let Some(constructed) =
                        attribute_class.get(&(*receiver_class, attribute.attr.as_str()))
                    else {
                        return;
                    };
                    if callable_method(constructed, method_name) {
                        push_callee(&mut callees, constructed, method_name);
                    }
                }
                _ => {}
            }
        });
        if !callees.is_empty() {
            callees.sort();
            callees.dedup();
            found.insert(qualified, callees);
        }
    };
    for stmt in module {
        match stmt {
            Stmt::FunctionDef(function) if bound_once(function.name.as_str()) => scan(
                function.name.to_string(),
                &function.args,
                &function.body,
                None,
            ),
            Stmt::AsyncFunctionDef(function) if bound_once(function.name.as_str()) => scan(
                function.name.to_string(),
                &function.args,
                &function.body,
                None,
            ),
            Stmt::ClassDef(class) if classes.contains_key(class.name.as_str()) => {
                for member in &class.body {
                    let Stmt::FunctionDef(method) = member else {
                        continue;
                    };
                    if single_method(class, method.name.as_str()).is_some() {
                        scan(
                            format!("{}.{}", class.name, method.name),
                            &method.args,
                            &method.body,
                            Some(class),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The class's one undecorated `def <name>` written directly in its body,
/// when nothing else in that body binds the name.
fn single_method<'a>(class: &'a ast::StmtClassDef, name: &str) -> Option<&'a ast::StmtFunctionDef> {
    let mut methods = class.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == name => Some(function),
        _ => None,
    });
    let method = methods.next()?;
    let mut bindings = 0usize;
    for stmt in &class.body {
        if own_scope_binds(std::slice::from_ref(stmt), name) {
            bindings += 1;
        }
    }
    (methods.next().is_none() && bindings == 1 && method.decorator_list.is_empty())
        .then_some(method)
}

/// The names a walrus binds in the lambda's parameter defaults, which run in
/// the enclosing scope when the lambda is written; a lambda nested in a
/// default is read the same way.
fn default_walrus_targets(lambda: &ast::ExprLambda, names: &mut Vec<String>) {
    for arg in lambda
        .args
        .posonlyargs
        .iter()
        .chain(&lambda.args.args)
        .chain(&lambda.args.kwonlyargs)
    {
        let Some(default) = &arg.default else {
            continue;
        };
        walk_expr(default, &mut |inner| match inner {
            Expr::NamedExpr(named) => {
                if let Expr::Name(name) = named.target.as_ref() {
                    names.push(name.id.to_string());
                }
            }
            Expr::Lambda(nested) => default_walrus_targets(nested, names),
            _ => {}
        });
    }
}

fn first_parameter(args: &ast::Arguments) -> Option<&str> {
    args.posonlyargs
        .first()
        .or_else(|| args.args.first())
        .map(|arg| arg.def.arg.as_str())
}

fn binds_parameter(args: &ast::Arguments, name: &str) -> bool {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.as_str())
        .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
        .any(|parameter| parameter == name)
}

/// Whether the function body, or a scope nested in it, may bind `name`
/// again, so a read of it need not be the parameter. `local` asks about a
/// local the body binds once itself, so only the nested scopes are read.
///
/// A `nonlocal` or `global` declaration of the name anywhere under the body
/// answers yes: a nested function can then rebind it through any form,
/// a walrus included, and a `global` one is not a local at all.
fn rebinds(body: &[Stmt], name: &str, local: bool) -> bool {
    let mut declared = false;
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::Nonlocal(ast::StmtNonlocal { names, .. })
        | Stmt::Global(ast::StmtGlobal { names, .. }) => {
            declared |= names.iter().any(|declared| declared.as_str() == name);
        }
        _ => {}
    });
    declared || (!local && own_scope_binds(body, name)) || nested_scope_may_bind(body, name)
}
