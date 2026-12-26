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
//!   the class name (`Account.__init__ = _init`), hands the class on as a
//!   value (`patch(Account)`, `A = Account`) or binds its name again, and the
//!   module names no `setattr`, `__dict__` or `vars(`;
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
//! The changed comparison must also decide its line alone
//! ([`comparison_decides_line`]): in `flag and self.x > 4` the other operand
//! can settle the condition before the field is compared. And a call must
//! reach the line ([`gates_of_line`]): every `if` around it takes the arm
//! that holds it and every earlier `if` that leaves the method is not taken,
//! read from that call's own arguments. A loop, `try`, or any guard the
//! reader cannot decide lends no value.
//!
//! Any other shape leaves the rows as they were, so the gate keeps its
//! reading. A receiver supplied by a fixture or a setup hook is not read.

use super::super::{CallRow, PythonModuleConstant, PythonOwner, PythonRelatedCandidate};
use super::{
    candidate_call_rows, class_definition, class_scope_bindings, collect_stores,
    file_names_class_outside_tests, imports_class_from_elsewhere, init_inputs, may_build_otherwise,
    owner_call_names, reads_value_built_elsewhere, self_escapes,
};
use crate::analysis::language::python::OwnerKind;
use crate::analysis::language::python::bool_oracle::count_bindings;
use crate::analysis::language::python::guard_atoms::guard_condition_holds;
use crate::analysis::language::python::guard_credit::condition_literals_supported;
use crate::analysis::language::python::module_constants::{
    visit_exprs_in_statements, visit_statement_exprs, visit_statements, walk_expr,
};
use crate::analysis::language::python::related_tests::import_source_module_matches_owner;
use crate::analysis::language::python::sink_alignment::parse_test_function_scope;
use crate::analysis::language::python::source_facts::{extract_source_facts, parse_module_result};
use rustpython_parser::ast::{Expr, Ranged, Stmt};
use std::collections::BTreeSet;

/// Whether the changed line is one whole statement whose comparison nothing
/// else on it can skip: no `and`/`or`, comprehension or lambda, and at most
/// one conditional expression. A line that is part of a longer statement (`self.x > 4):`
/// under `if (flag and`) is not whole, so what precedes it is unknown.
fn comparison_decides_line(line_text: &str) -> bool {
    let line = line_text.trim();
    let line = match line.strip_prefix("el") {
        Some(rest) if rest.starts_with("if ") || rest.starts_with("if(") => rest,
        _ => line,
    };
    let path = std::path::Path::new("line.py");
    // A header needs a body to parse.
    let Ok(rustpython_parser::ast::Mod::Module(module)) = parse_module_result(path, line)
        .or_else(|_| parse_module_result(path, &format!("{line}\n    pass\n")))
    else {
        return false;
    };
    let [statement] = module.body.as_slice() else {
        return false;
    };
    let mut chained = matches!(statement, Stmt::Expr(_));
    let mut conditionals = 0usize;
    visit_statement_exprs(statement, &mut |expression| match expression {
        Expr::BoolOp(_)
        | Expr::Lambda(_)
        | Expr::ListComp(_)
        | Expr::SetComp(_)
        | Expr::DictComp(_)
        | Expr::GeneratorExp(_) => chained = true,
        Expr::IfExp(_) => conditionals += 1,
        _ => {}
    });
    !chained && conditionals <= 1
}

/// One `if` a call must decide a known way before the changed line runs.
struct Gate {
    condition: String,
    /// 0-based index of its header line.
    line: usize,
    taken: bool,
}

impl Gate {
    /// Whether the call of `row` provably decides this `if` that way.
    fn passed_by(
        &self,
        owner: &PythonOwner,
        source: &str,
        row: &CallRow,
        constants: &[PythonModuleConstant],
    ) -> bool {
        let plain = self
            .condition
            .strip_prefix("not ")
            .unwrap_or(&self.condition);
        condition_literals_supported(plain, row, constants)
            && guard_condition_holds(owner, &self.condition, self.line, row, constants, source)
                == Some(self.taken)
    }
}

/// The `if` statements that decide whether the method runs the changed line,
/// or None when anything else can: a loop, `try` or `with` around it, an
/// earlier statement other than a plain `if` that may leave the
/// method, a body written on the header's own line, or a changed line the
/// method holds more than once.
fn gates_of_line(owner: &PythonOwner, source: &str, line_text: &str) -> Option<Vec<Gate>> {
    let mut same = source
        .lines()
        .enumerate()
        .skip(owner.start_line.checked_sub(1)?)
        .take((owner.end_line + 1).checked_sub(owner.start_line)?)
        .filter(|(_, line)| line.trim() == line_text.trim());
    let (target, _) = same.next()?;
    if same.next().is_some() {
        return None;
    }
    let line_of = |offset: rustpython_parser::text_size::TextSize| {
        source
            .get(..usize::from(offset))
            .map(|before| before.matches('\n').count())
    };
    let module = parse_module_result(&owner.file, source).ok()?;
    let mut body = class_definition(&module, &owner.class_path)?
        .body
        .iter()
        .find_map(|statement| match statement {
            Stmt::FunctionDef(function)
                if function.name.as_str() == owner.name
                    && function
                        .body
                        .last()
                        .and_then(|last| line_of(last.end()))
                        .is_some_and(|end| target <= end)
                    && line_of(function.start()).is_some_and(|start| start < target) =>
            {
                Some(function.body.as_slice())
            }
            _ => None,
        })?;
    let mut gates = Vec::new();
    let gate = |block: &rustpython_parser::ast::StmtIf, taken: bool| -> Option<Gate> {
        let line = line_of(block.start())?;
        let test = block.test.as_ref();
        // The guard readers see one header line, and the body below it.
        (line_of(test.end())? == line && line_of(block.body.first()?.start())? > line)
            .then_some(())?;
        Some(Gate {
            condition: source
                .get(usize::from(test.start())..usize::from(test.end()))?
                .to_string(),
            line,
            taken,
        })
    };
    'level: loop {
        for statement in body {
            let start = line_of(statement.start())?;
            if start == target {
                let inline = match statement {
                    Stmt::If(block) => line_of(block.body.first()?.start())? == target,
                    Stmt::While(block) => line_of(block.body.first()?.start())? == target,
                    _ => false,
                };
                return (!inline).then_some(gates);
            }
            if line_of(statement.end())? >= target {
                // The line sits inside this statement.
                let Stmt::If(block) = statement else {
                    return None;
                };
                // Past the body, the line is in the `elif` or `else` arm, which
                // runs when this test is false.
                let taken = target <= line_of(block.body.last()?.end())?;
                gates.push(gate(block, taken)?);
                body = if taken { &block.body } else { &block.orelse };
                continue 'level;
            }
            let mut leaves = false;
            visit_statements(std::slice::from_ref(statement), &mut |inner| {
                leaves |= matches!(inner, Stmt::Return(_) | Stmt::Raise(_) | Stmt::Assert(_));
            });
            if !leaves {
                continue;
            }
            match statement {
                Stmt::If(block) if block.orelse.is_empty() => gates.push(gate(block, false)?),
                _ => return None,
            }
        }
        return None;
    }
}

/// Adds a `self.<field>` binding to each of `rows` whose test builds the
/// owner's receiver in a way this module reads. `fields` are the attribute
/// names the changed comparison reads through `self`.
pub(in crate::analysis::language::python) fn bind_receiver_fields(
    owner: &PythonOwner,
    owner_source: &str,
    line_text: &str,
    constants: &[PythonModuleConstant],
    strong_candidates: &[&PythonRelatedCandidate<'_>],
    rows: &mut [CallRow],
    fields: &[&str],
) {
    if fields.is_empty()
        || !comparison_decides_line(line_text)
        || owner.owner_kind != Some(OwnerKind::Method)
        || owner.class_path.is_empty()
        || owner.class_path.contains('.')
        || owner.name.starts_with("__")
        || !owner.decorators.is_empty()
        || owner.parameters.first().map(|p| p.name.as_str()) != Some("self")
    {
        return;
    }
    let Some(gates) = gates_of_line(owner, owner_source, line_text) else {
        return;
    };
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
        let names = owner_call_names(&stand_in, test, false);
        if names.is_empty()
            || may_build_otherwise(test, &names)
            || reads_value_built_elsewhere(test, &names)
            || file_names_class_outside_tests(test, class, &names)
            || imports_class_from_elsewhere(test, &stand_in, class)
            || !imports_class_from_owner_module(test, &stand_in, class)
            || !calls_only_on_the_one_build(&test.body_text, &names, &owner.name)
        {
            continue;
        }
        let (built, gaps, unread) =
            candidate_call_rows(&stand_in, constants, candidate, false, 0, false);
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
            if !gates
                .iter()
                .all(|gate| gate.passed_by(owner, owner_source, row, constants))
            {
                continue;
            }
            for (attribute, binding) in &values {
                row.bindings.insert(attribute.clone(), binding.clone());
            }
        }
    }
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
        || module_hands_class_on(&module, class)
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
    visit_statements(&module.body, &mut |statement| {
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
    });
    writes
}

/// Whether the module binds the class name again (`Account = Low`) or uses the
/// class as a value that code may change under another name: `A = Account`,
/// `patch(Account)`, `for c in (Account,)`. A build, a read of an attribute, an
/// `isinstance` check, a base class and an annotation leave the class alone.
fn module_hands_class_on(module: &rustpython_parser::ast::Mod, class: &str) -> bool {
    let rustpython_parser::ast::Mod::Module(module) = module else {
        return true;
    };
    if count_bindings(&module.body, class) != 1 {
        return true;
    }
    let mut harmless = BTreeSet::new();
    let mut read = BTreeSet::new();
    let named = |expression: &Expr| match expression {
        Expr::Name(name) if name.id.as_str() == class => Some(name.range.start()),
        _ => None,
    };
    let annotations = |statement: &Stmt| match statement {
        Stmt::FunctionDef(function) => function.returns.clone(),
        Stmt::AsyncFunctionDef(function) => function.returns.clone(),
        Stmt::AnnAssign(assign) => Some(assign.annotation.clone()),
        _ => None,
    };
    visit_statements(&module.body, &mut |statement| {
        if let Stmt::ClassDef(definition) = statement {
            harmless.extend(definition.bases.iter().filter_map(named));
        }
        if let Some(annotation) = annotations(statement) {
            walk_expr(&annotation, &mut |part| harmless.extend(named(part)));
        }
        visit_statement_exprs(statement, &mut |expression| {
            read.extend(named(expression));
            match expression {
                Expr::Attribute(attribute) => harmless.extend(named(&attribute.value)),
                Expr::Call(call) => {
                    harmless.extend(named(&call.func));
                    let checks = matches!(call.func.as_ref(), Expr::Name(function)
                        if matches!(function.id.as_str(), "isinstance" | "issubclass"));
                    if checks {
                        for argument in &call.args {
                            walk_expr(argument, &mut |part| harmless.extend(named(part)));
                        }
                    }
                }
                _ => {}
            }
        });
    });
    !read.is_subset(&harmless)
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
    visit_statements(&body, &mut |statement| {
        nested_statement |= matches!(
            statement,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        );
    });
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
