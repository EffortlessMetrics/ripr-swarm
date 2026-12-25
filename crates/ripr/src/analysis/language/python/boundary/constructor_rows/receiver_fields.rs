//! A field the constructor stores, read by a method through `self` (#21435).
//!
//! `Account(100).can_withdraw(100)` reaches `self.balance >= amount` with
//! `self.balance` set to the constructor's `balance` argument, so the call
//! sits on the boundary. The method's own call rows bind only `amount`, and
//! the gate read the boundary input as unknown. This pass adds the
//! `self.<field>` binding to a method's rows from the test's construction of
//! the receiver, and only when that value is the one the method reads:
//!
//! - the owner is a plain method (`self` first, no decorator) of a top-level
//!   class whose `__init__` stores the parameter unchanged as the field
//!   (the constructor rows' own reading, [`init_inputs`]);
//! - no other method of the class stores the field, lets `self` escape, or
//!   the class binds the field at class scope (a class attribute, property
//!   or descriptor), no statement of the module writes an attribute through
//!   the class name (`Account.__init__ = _init`), and the module names no
//!   `setattr`, `__dict__` or `vars(`;
//! - the test runs under no code that substitutes an imported name (a
//!   conftest's `p.m.Account.__init__ = _init`, `fixture_substitution`), and
//!   its file writes no dunder or same-named attribute;
//! - the test builds the class exactly once, with arguments the constructor
//!   rows read whole, and every call of the method in the test is on that
//!   object: inline (`Account(100).can_withdraw(..)`) or through one local
//!   bound once to it and used nowhere else (no attribute read or write, no
//!   other method call, no argument passing);
//! - the test holds no nested function, lambda or class.
//!
//! A receiver the test takes from a fixture is read the same way when the
//! fixture is one the test reads as a literal-built instance of the class
//! ([`literal_owner_instance_fixture`]: a plain function-scoped fixture whose
//! body is `return Class(<literals>)`, the class imported from the owner's
//! module), and every call of the method in the test is on that parameter,
//! which the test uses for nothing else.
//!
//! Any other shape leaves the rows as they were, so the gate keeps its
//! reading. A receiver supplied by a setup hook is not read.

use super::super::{CallRow, PythonModuleConstant, PythonOwner, PythonRelatedCandidate};
use super::{
    candidate_call_rows, class_definition, class_scope_bindings, collect_stores,
    file_names_class_outside_tests, imports_class_from_elsewhere, init_inputs, may_build_otherwise,
    owner_call_names, reads_value_built_elsewhere, self_escapes,
};
use crate::analysis::language::python::OwnerKind;
use crate::analysis::language::python::bool_oracle::count_bindings;
use crate::analysis::language::python::fixtures::literal_owner_instance_fixture;
use crate::analysis::language::python::module_constants::visit_exprs_in_statements;
use crate::analysis::language::python::related_tests::import_source_module_matches_owner;
use crate::analysis::language::python::sink_alignment::parse_test_function_scope;
use crate::analysis::language::python::source_facts::{extract_source_facts, parse_module_result};
use crate::analysis::language::python::source_utils::text_for_range;
use rustpython_parser::ast::{Expr, Ranged, Stmt};

/// Adds a `self.<field>` binding to each of `rows` whose test builds the
/// owner's receiver in a way this module reads. `fields` are the attribute
/// names the changed comparison reads through `self`.
pub(in crate::analysis::language::python) fn bind_receiver_fields(
    owner: &PythonOwner,
    owner_source: &str,
    constants: &[PythonModuleConstant],
    strong_candidates: &[&PythonRelatedCandidate<'_>],
    rows: &mut [CallRow],
    fields: &[&str],
) {
    if fields.is_empty()
        || owner.owner_kind != Some(OwnerKind::Method)
        || owner.class_path.is_empty()
        || owner.class_path.contains('.')
        || owner.name.starts_with("__")
        || !owner.decorators.is_empty()
        || owner.parameters.first().map(|p| p.name.as_str()) != Some("self")
    {
        return;
    }
    let class = owner.class_path.as_str();
    let Some(init) = extract_source_facts(&owner.file, owner_source)
        .owners
        .into_iter()
        .find(|candidate| {
            candidate.qualified_name == format!("{class}.__init__")
                && candidate.owner_kind == Some(OwnerKind::Method)
        })
    else {
        return;
    };
    let Some((parameters, aliases)) = init_inputs(&init, owner_source, class) else {
        return;
    };
    let mut field_parameters = Vec::new();
    for field in fields {
        let attribute = format!("self.{field}");
        let Some((parameter, _)) = aliases.iter().find(|(_, alias)| *alias == attribute) else {
            return;
        };
        if !class_leaves_field_alone(owner, owner_source, class, field) {
            return;
        }
        field_parameters.push((attribute, parameter.clone()));
    }
    let mut stand_in = init.clone();
    stand_in.name = class.to_string();
    stand_in.qualified_name = class.to_string();
    stand_in.owner_kind = Some(OwnerKind::Function);
    stand_in.class_path = String::new();
    stand_in.parameters = parameters;
    for candidate in strong_candidates {
        let test = candidate.test;
        // Code the test runs under (a conftest, its module's top level, a
        // fixture) that patches an imported name, or a write from the test's
        // file on a dunder or on the field, may change the class after its
        // block: `p.m.Account.__init__ = _init` in a conftest.
        let rebinding = &test.constant_rebinding;
        if rebinding.fixture_substitution
            || rebinding.assigns_dunder_attribute()
            || fields
                .iter()
                .any(|field| rebinding.assigns_attribute(field))
        {
            continue;
        }
        // The receiver is built in the test body, or handed to it by a
        // fixture whose whole body is `return Class(<literals>)`: the build
        // is then read from that fixture as if the test spelled it.
        let fixture_build;
        let from_fixture;
        let build_test = if let Some(built) = fixture_built_receiver(test, owner) {
            fixture_build = built;
            from_fixture = true;
            &fixture_build
        } else {
            from_fixture = false;
            let names = owner_call_names(&stand_in, test, false);
            if names.is_empty()
                || !calls_only_on_the_one_build(&test.body_text, &names, &owner.name)
            {
                continue;
            }
            test
        };
        let names = owner_call_names(&stand_in, build_test, false);
        if names.is_empty()
            || may_build_otherwise(build_test, &names)
            || reads_value_built_elsewhere(build_test, &names)
            // The fixture itself names the class outside the tests; every
            // call of the method here is on its parameter, so no other build
            // in the file can be this test's receiver.
            || (!from_fixture && file_names_class_outside_tests(build_test, class, &names))
            || imports_class_from_elsewhere(build_test, &stand_in, class)
            || !imports_class_from_owner_module(build_test, &stand_in, class)
        {
            continue;
        }
        let build_candidate = PythonRelatedCandidate {
            test: build_test,
            relation: candidate.relation,
            forwarder: None,
        };
        let (built, gaps, unread) =
            candidate_call_rows(&stand_in, constants, &build_candidate, false, 0, false);
        let [build] = built.as_slice() else {
            continue;
        };
        if gaps || unread {
            continue;
        }
        let values: Vec<(String, super::super::Binding)> = field_parameters
            .iter()
            .filter_map(|(attribute, parameter)| {
                build
                    .bindings
                    .get(parameter)
                    .map(|binding| (attribute.clone(), binding.clone()))
            })
            .collect();
        if values.len() != field_parameters.len() {
            continue;
        }
        let last_line = test.line + test.body_text.lines().count();
        for row in rows
            .iter_mut()
            .filter(|row| row.file == test.file && (test.line..=last_line).contains(&row.line))
        {
            for (attribute, binding) in &values {
                row.bindings.insert(attribute.clone(), binding.clone());
            }
        }
    }
}

/// A stand-in test whose body builds the receiver the test takes from a
/// fixture, or `None` when the test does not take it that way. Every call of
/// the method in the test must be on one bare parameter, used for nothing
/// else, that names a literal-built instance fixture of the owner's class.
fn fixture_built_receiver(
    test: &crate::analysis::language::python::PythonTest,
    owner: &PythonOwner,
) -> Option<crate::analysis::language::python::PythonTest> {
    let (_, body) = parse_test_function_scope(&test.body_text)?;
    let mut nested = false;
    visit_exprs_in_statements(&body, &mut |expression| {
        nested |= matches!(expression, Expr::Lambda(_));
    });
    crate::analysis::language::python::module_constants::visit_statements(
        &body,
        &mut |statement| {
            nested |= matches!(
                statement,
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
            );
        },
    );
    if nested {
        return None;
    }
    let mut receivers: Vec<String> = Vec::new();
    let mut other_receiver = false;
    visit_exprs_in_statements(&body, &mut |expression| {
        let Expr::Call(call) = expression else {
            return;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return;
        };
        if attribute.attr.as_str() != owner.name {
            return;
        }
        match attribute.value.as_ref() {
            Expr::Name(name) => receivers.push(name.id.to_string()),
            _ => other_receiver = true,
        }
    });
    let fixture = receivers.first()?.clone();
    if other_receiver || receivers.iter().any(|receiver| *receiver != fixture) {
        return None;
    }
    let mut loads = 0usize;
    visit_exprs_in_statements(&body, &mut |expression| {
        if let Expr::Name(name) = expression
            && name.id.as_str() == fixture
        {
            loads += 1;
        }
    });
    if loads != receivers.len() || count_bindings(&body, &fixture) != 0 {
        return None;
    }
    if !literal_owner_instance_fixture(test, owner, &fixture) {
        return None;
    }
    let definition = test.fixture_defs.iter().find(|def| def.name == fixture)?;
    let module = parse_module_result(&definition.file, &definition.body_text).ok()?;
    let rustpython_parser::ast::Mod::Module(module) = module else {
        return None;
    };
    let function_body = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => &function.body,
        [Stmt::AsyncFunctionDef(function)] => &function.body,
        _ => return None,
    };
    let Some(Stmt::Return(returned)) = function_body.last() else {
        return None;
    };
    let value = returned.value.as_deref()?;
    if !matches!(value, Expr::Call(_)) {
        return None;
    }
    let call = text_for_range(&definition.body_text, value.range());
    let mut stand_in = test.clone();
    stand_in.body_text = format!("def {fixture}():\n    {call}\n");
    stand_in.file = definition.file.clone();
    stand_in.imports = definition.imports.clone();
    stand_in.assertions.clear();
    stand_in.dead_ranges.clear();
    stand_in.parametrize = None;
    stand_in.parametrized = false;
    Some(stand_in)
}

/// Whether the test imports the class by name from the owner's module. A
/// related test can build a same-named class of another module, whose
/// constructor says nothing about this one's field.
fn imports_class_from_owner_module(
    test: &crate::analysis::language::python::PythonTest,
    stand_in: &PythonOwner,
    class: &str,
) -> bool {
    test.imports.iter().any(|import| {
        import.imported == class && import_source_module_matches_owner(import, stand_in, &test.file)
    })
}

/// Whether only `__init__` writes `self.<field>`: no other method of the
/// class stores it or lets `self` escape, and the class scope does not bind
/// the name.
fn class_leaves_field_alone(
    owner: &PythonOwner,
    owner_source: &str,
    class: &str,
    field: &str,
) -> bool {
    let Ok(module) = parse_module_result(&owner.file, owner_source) else {
        return false;
    };
    let Some(definition) = class_definition(&module, class) else {
        return false;
    };
    if ["setattr", "__dict__", "vars("]
        .iter()
        .any(|marker| owner_source.contains(marker))
        || class_scope_bindings(&module, class, field) != 0
        || module_writes_through_class(&module, class)
    {
        return false;
    }
    let attribute = format!("self.{field}");
    for statement in &definition.body {
        let (name, body) = match statement {
            Stmt::FunctionDef(function) => (function.name.as_str(), &function.body),
            Stmt::AsyncFunctionDef(function) => (function.name.as_str(), &function.body),
            _ => continue,
        };
        if name == "__init__" {
            continue;
        }
        let mut stored = Vec::new();
        if collect_stores(body, &mut stored).is_none()
            || stored
                .iter()
                .any(|target| *target == attribute || target == "self")
            || self_escapes(body)
        {
            return false;
        }
    }
    true
}

/// Whether any statement of the owner's module, at any depth, assigns,
/// augments or deletes an attribute reached through the class name
/// (`Account.__init__ = _init`, `Account.balance = property(..)`,
/// `m.Account.x += 1`, `del Account.balance`). Such a write after the class
/// block can change what the constructor stores or what the field reads.
fn module_writes_through_class(module: &rustpython_parser::ast::Mod, class: &str) -> bool {
    let rustpython_parser::ast::Mod::Module(module) = module else {
        return true;
    };
    let mut writes = false;
    crate::analysis::language::python::module_constants::visit_statements(
        &module.body,
        &mut |statement| {
            writes |= match statement {
                Stmt::Assign(assign) => assign
                    .targets
                    .iter()
                    .any(|target| target_reaches_class(target, class)),
                Stmt::AugAssign(assign) => target_reaches_class(&assign.target, class),
                Stmt::AnnAssign(assign) => target_reaches_class(&assign.target, class),
                Stmt::Delete(delete) => delete
                    .targets
                    .iter()
                    .any(|target| target_reaches_class(target, class)),
                Stmt::For(for_statement) => target_reaches_class(&for_statement.target, class),
                Stmt::AsyncFor(for_statement) => target_reaches_class(&for_statement.target, class),
                Stmt::With(with) => with.items.iter().any(|item| {
                    item.optional_vars
                        .as_deref()
                        .is_some_and(|target| target_reaches_class(target, class))
                }),
                Stmt::AsyncWith(with) => with.items.iter().any(|item| {
                    item.optional_vars
                        .as_deref()
                        .is_some_and(|target| target_reaches_class(target, class))
                }),
                _ => false,
            };
        },
    );
    writes
}

/// Whether a store target is an attribute or item of an object reached
/// through the class name: `Account.x`, `m.Account.x`, `Account.x.y`,
/// `Account.table[k]`, including inside a tuple or starred target.
fn target_reaches_class(target: &Expr, class: &str) -> bool {
    fn names_class(expression: &Expr, class: &str) -> bool {
        match expression {
            Expr::Name(name) => name.id.as_str() == class,
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == class || names_class(&attribute.value, class)
            }
            Expr::Subscript(subscript) => names_class(&subscript.value, class),
            _ => false,
        }
    }
    match target {
        Expr::Attribute(attribute) => names_class(&attribute.value, class),
        Expr::Subscript(subscript) => names_class(&subscript.value, class),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .any(|element| target_reaches_class(element, class)),
        Expr::List(list) => list
            .elts
            .iter()
            .any(|element| target_reaches_class(element, class)),
        Expr::Starred(starred) => target_reaches_class(&starred.value, class),
        _ => false,
    }
}

/// Whether the test body builds the class once (a call through one of
/// `names`) and calls `method` only on that object, inline or through one
/// local bound to it and used for nothing else.
fn calls_only_on_the_one_build(body_text: &str, names: &[String], method: &str) -> bool {
    let Some((_, body)) = parse_test_function_scope(body_text) else {
        return false;
    };
    let is_build = |expression: &Expr| {
        matches!(expression, Expr::Call(call) if matches!(
            call.func.as_ref(),
            Expr::Name(name) if names.iter().any(|spelling| spelling == name.id.as_str())
        ))
    };
    let mut builds = 0usize;
    let mut nested = false;
    visit_exprs_in_statements(&body, &mut |expression| {
        builds += usize::from(is_build(expression));
        nested |= matches!(expression, Expr::Lambda(_));
    });
    let mut nested_statement = false;
    crate::analysis::language::python::module_constants::visit_statements(
        &body,
        &mut |statement| {
            nested_statement |= matches!(
                statement,
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
            );
        },
    );
    if builds != 1 || nested || nested_statement {
        return false;
    }
    // The one local bound to the build, if any: `acct = Account(100)` at the
    // top level of the body.
    let local = body.iter().find_map(|statement| match statement {
        Stmt::Assign(assign) if is_build(&assign.value) => match assign.targets.as_slice() {
            [Expr::Name(name)] => Some(name.id.to_string()),
            _ => None,
        },
        _ => None,
    });
    if let Some(local) = &local
        && count_bindings(&body, local) != 1
    {
        return false;
    }
    let mut method_calls = 0usize;
    let mut on_build = 0usize;
    let mut local_loads = 0usize;
    let mut local_receivers = 0usize;
    visit_exprs_in_statements(&body, &mut |expression| {
        if let Expr::Name(name) = expression
            && local.as_deref() == Some(name.id.as_str())
            && matches!(name.ctx, rustpython_parser::ast::ExprContext::Load)
        {
            local_loads += 1;
        }
        let Expr::Call(call) = expression else {
            return;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return;
        };
        if attribute.attr.as_str() != method {
            return;
        }
        method_calls += 1;
        let receiver = attribute.value.as_ref();
        if is_build(receiver) {
            on_build += 1;
        } else if let Expr::Name(name) = receiver
            && local.as_deref() == Some(name.id.as_str())
        {
            on_build += 1;
            local_receivers += 1;
        }
    });
    method_calls > 0 && on_build == method_calls && local_loads == local_receivers
}
