//! Receivers that start a repair card but never prove exposure (#18811).
//!
//! [`test_calls_method_on_bound_receiver`] is the relation-layer identity
//! evidence: it can support an `exposed` classification, so it stays narrow.
//! A weakly exposed finding only needs a place to start a repair, and a test
//! that visibly declares or derives its receiver from the owner's class is
//! good enough for that. The shapes read here are declarations and derived
//! bindings, not proof that the receiver is an instance of the owner class,
//! so they never feed classification:
//!
//! - an annotated local, `t: Target = <expr>`, bound once;
//! - a module global bound once to a construction, `SUBJECT = Target()`;
//! - an instance of a module-level class that has one plain base, the owner's
//!   class, and does not define the method itself;
//! - an instance built by a classmethod of the owner's class whose every
//!   return is `return cls(...)`.
//!
//! A receiver this reader cannot place (an unannotated factory, a loop
//! element, a foreign class) stays unbound.

use super::{
    PythonOwner, PythonTest, assignment_count, binding_target_for_construction,
    binds_other_than_assignment, construct_result_calls_method, contains_attribute_call,
    is_python_identifier_char, line_prefix_looks_like_comment_or_string, owner_class_locals,
    python_callee_start_has_boundary, test_calls_method_on_bound_receiver, text_binds_name,
};

/// Whether a repair may start from `test`: the narrow bound-receiver evidence
/// or one of the declared and derived receiver shapes above.
pub(super) fn test_calls_method_on_repair_bound_receiver(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> bool {
    test_calls_method_on_bound_receiver(test, owner, class, method)
        || widened_receiver(test, owner, class, method)
}

fn widened_receiver(test: &PythonTest, owner: &PythonOwner, class: &str, method: &str) -> bool {
    let class_locals = owner_class_locals(test, owner, class);
    if class_locals.is_empty() {
        return false;
    }
    let subclasses = bound_subclasses(test, &class_locals, method);
    // Spellings whose call builds an instance of the owner's class or of a
    // subclass that inherits the method.
    let mut constructors: Vec<String> = class_locals.clone();
    constructors.extend(subclasses.iter().cloned());
    for local in &class_locals {
        for constructor in owner.class_facts.constructor_classmethods.iter() {
            constructors.push(format!("{local}.{constructor}"));
        }
    }
    constructors
        .iter()
        .any(|constructor| constructor_feeds_receiver(test, constructor, method))
        || module_global_receiver(test, &constructors, method)
        || annotated_receiver(test, &class_locals, &subclasses, method)
}

/// Module-level classes of the test's module with one plain base that is the
/// owner's class and that do not define `method`: an instance runs the
/// owner's method. A class the test body or module rebinds is not read.
fn bound_subclasses(test: &PythonTest, class_locals: &[String], method: &str) -> Vec<String> {
    let rebinding = &test.constant_rebinding;
    if rebinding.opaque {
        return Vec::new();
    }
    rebinding
        .module_subclasses
        .iter()
        .filter(|subclass| {
            class_locals.contains(&subclass.base)
                && module_name_is_stable(test, &subclass.base)
                && !subclass.defined.iter().any(|defined| defined == method)
                && !rebinding.rebinds(&subclass.name)
                && !text_binds_name(&test.body_text, &subclass.name)
        })
        .map(|subclass| subclass.name.clone())
        .collect()
}

/// The first dotted segment of `name` is bound at module scope of the test's
/// file and nothing rebinds it there, so a class spelled in a module-level
/// statement means what the test's imports say.
fn module_name_is_stable(test: &PythonTest, name: &str) -> bool {
    let root = name.split('.').next().unwrap_or(name);
    let rebinding = &test.constant_rebinding;
    !rebinding.module_opaque
        && rebinding.module_bound.iter().any(|bound| bound == root)
        && !rebinding.module_rebinds(root)
}

/// The local the test binds once to `constructor(...)` and calls `method` on,
/// or an inline `constructor(...).method(...)`.
fn constructor_feeds_receiver(test: &PythonTest, constructor: &str, method: &str) -> bool {
    let body = test.body_text.as_str();
    let construct = format!("{constructor}(");
    body.match_indices(&construct).any(|(idx, _)| {
        if !python_callee_start_has_boundary(body, idx)
            || line_prefix_looks_like_comment_or_string(body, idx)
        {
            return false;
        }
        construct_result_calls_method(body, idx + construct.len() - 1, method)
            || binding_target_for_construction(body, idx).is_some_and(|var| {
                bound_once_by_assignment(test, &var) && contains_attribute_call(body, &var, method)
            })
    })
}

/// `var` is assigned exactly once in the test body, by a plain assignment,
/// and is not a parameter or bound any other way.
fn bound_once_by_assignment(test: &PythonTest, var: &str) -> bool {
    assignment_count(&test.body_text, var) == 1
        && annotated_declarations(&test.body_text)
            .iter()
            .all(|declaration| declaration.var != var)
        && !binds_other_than_assignment(test, var)
        && !is_parameter(test, var)
}

fn is_parameter(test: &PythonTest, name: &str) -> bool {
    test.fixtures.iter().any(|fixture| fixture == name)
        || test.takes_parametrize_value(name)
        || test.generated_inputs.iter().any(|input| input == name)
}

/// A module global the test's module binds once to a construction, which the
/// test reads and calls `method` on without shadowing it.
fn module_global_receiver(test: &PythonTest, constructors: &[String], method: &str) -> bool {
    let rebinding = &test.constant_rebinding;
    rebinding.module_instances.iter().any(|instance| {
        constructors.contains(&instance.callee)
            && module_name_is_stable(test, &instance.callee)
            && !rebinding.rebinds(&instance.name)
            && !is_parameter(test, &instance.name)
            && !text_binds_name(&test.body_text, &instance.name)
            && contains_attribute_call(&test.body_text, &instance.name, method)
    })
}

/// A local declared `t: Target = <expr>` exactly once, with `Target` the
/// owner's class (or a subclass above) and no other binding of `t`.
fn annotated_receiver(
    test: &PythonTest,
    class_locals: &[String],
    subclasses: &[String],
    method: &str,
) -> bool {
    let body = test.body_text.as_str();
    let declarations = annotated_declarations(body);
    declarations.iter().any(|declaration| {
        declaration.has_value
            && (subclasses.contains(&declaration.annotation)
                || (class_locals.contains(&declaration.annotation)
                    && module_name_is_stable(test, &declaration.annotation)))
            && declarations
                .iter()
                .filter(|other| other.var == declaration.var)
                .count()
                == 1
            && assignment_count(body, &declaration.var) == 0
            && !binds_other_than_assignment(test, &declaration.var)
            && !is_parameter(test, &declaration.var)
            && contains_attribute_call(body, &declaration.var, method)
    })
}

/// One `name: Annotation [= value]` line of a test body.
struct AnnotatedDeclaration {
    var: String,
    annotation: String,
    has_value: bool,
}

/// Every line that opens with `identifier :` and a dotted-name annotation.
/// Lines with another shape after the colon (`else: x = 1`, a lambda) are not
/// declarations and are skipped.
fn annotated_declarations(body: &str) -> Vec<AnnotatedDeclaration> {
    let mut declarations = Vec::new();
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let var: String = trimmed
            .chars()
            .take_while(|ch| is_python_identifier_char(*ch))
            .collect();
        if var.is_empty()
            || var.chars().next().is_some_and(|ch| ch.is_ascii_digit())
            || line_prefix_looks_like_comment_or_string(body, line_start + indent)
        {
            continue;
        }
        let Some(rest) = trimmed[var.len()..].trim_start().strip_prefix(':') else {
            continue;
        };
        if rest.starts_with('=') {
            continue;
        }
        let (annotation, has_value) = match rest.split_once('=') {
            Some((annotation, _)) => (annotation, true),
            None => (rest, false),
        };
        let annotation = annotation.trim();
        if annotation.is_empty()
            || !annotation
                .chars()
                .all(|ch| is_python_identifier_char(ch) || ch == '.')
        {
            continue;
        }
        declarations.push(AnnotatedDeclaration {
            var,
            annotation: annotation.to_string(),
            has_value,
        });
    }
    declarations
}
