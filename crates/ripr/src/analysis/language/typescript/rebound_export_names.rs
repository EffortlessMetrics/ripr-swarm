//! Export names a module binds to a value other than the same-named
//! declaration (#17992).
//!
//! A test that imports `price` reaches the value the module exports under
//! `price`, which need not be the module's `function price`:
//!
//! ```js
//! function price(q) { return q * 3; }   // edited
//! function flat(q) { return 6; }
//! module.exports = { price: flat, raw: price };
//! // test: const { price } = require('../lib/calc'); price(2)
//! ```
//!
//! The test calls `flat`, so an edit to `function price` cannot change what
//! it observes. The relation matched the imported name against the
//! declaration name, and the export map was never consulted for a declared
//! function, so the finding read `exposed` while the test passed before and
//! after the edit.
//!
//! This module names every export slot a top-level write binds to anything
//! other than the bare same-named identifier. The owner side then stops a
//! named import or namespace member from reaching the declared function of
//! that name. Reading is fail-closed: any write of a different value (another
//! identifier, a function or arrow, a conditional, a method, a chained
//! assignment) is enough, whatever order the writes come in, because which
//! write a test observes depends on control flow this walk does not model.
//!
//! - CommonJS (no ES export statement): `module.exports = { ... }` object
//!   entries, `exports.N = v`, `module.exports.N = v` and `exports['N'] = v`.
//!   A bare `exports.N` write is skipped when `module.exports` is reassigned
//!   and `exports` never re-pointed: it lands on an orphaned object.
//! - ES modules: `export { local as N }` with `local != N`, and
//!   `export { x as N } from '...'`, which binds `N` to another module's value.
//!   Type-only exports are erased and never count. A local also exported
//!   under another name (`export { price as raw, flat as price }`) is not
//!   named: the marker would cut the alias's barrel and wrapper paths too.
//!
//! Out of scope (left as before): spread entries and computed keys in a
//! whole-export object, `Object.assign` / `Object.defineProperty` writes, and
//! writes inside functions or branches.

use oxc_ast::ast::{
    AssignmentExpression, AssignmentOperator, AssignmentTarget, Expression, ObjectPropertyKind,
    PropertyKey, PropertyKind, Statement,
};
use std::collections::BTreeSet;

/// Export slots rebound to another value, and locals also exported under
/// another public name (ESM only).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ModuleReboundExports {
    pub slots: BTreeSet<String>,
    pub aliased_locals: BTreeSet<String>,
}

/// The export names that `statements` bind to something other than the
/// same-named top-level binding.
pub(super) fn module_rebound_exports(statements: &[Statement<'_>]) -> ModuleReboundExports {
    let mut rebound = BTreeSet::new();
    let es_module = statements.iter().any(|statement| {
        matches!(
            statement,
            Statement::ExportNamedDeclaration(_)
                | Statement::ExportDefaultDeclaration(_)
                | Statement::ExportAllDeclaration(_)
        )
    });
    if es_module {
        let mut aliased = BTreeSet::new();
        for statement in statements {
            let Statement::ExportNamedDeclaration(export) = statement else {
                continue;
            };
            // A type-only export is erased and never replaces a runtime value.
            if export.export_kind.is_type() {
                continue;
            }
            for specifier in export
                .specifiers
                .iter()
                .filter(|specifier| !specifier.export_kind.is_type())
            {
                let (Some(local), Some(exported)) = (
                    super::owners::module_export_name_text(&specifier.local),
                    super::owners::module_export_name_text(&specifier.exported),
                ) else {
                    continue;
                };
                if export.source.is_some() || local != exported {
                    if export.source.is_none() && local != exported {
                        aliased.insert(local);
                    }
                    rebound.insert(exported);
                }
            }
        }
        // A declaration still exported under another name stays reachable
        // through it, and the owner marker would also cut that alias's
        // barrel and wrapper paths, so those declarations are not marked
        // `commonjs_whole_function`; the rebound slot list still blocks a
        // test that imports the rebound public name (#19408).
        return ModuleReboundExports {
            slots: rebound,
            aliased_locals: aliased,
        };
    }
    let assignments: Vec<&AssignmentExpression<'_>> = statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::ExpressionStatement(expression) => match &expression.expression {
                Expression::AssignmentExpression(assign) => Some(&**assign),
                _ => None,
            },
            _ => None,
        })
        .collect();
    // Once `module.exports` is reassigned, a bare `exports.N` write lands on
    // the orphaned original object and never reaches an importer, whether it
    // comes before or after the reassignment, unless the module points
    // `exports` back at the new object (`exports = module.exports = {...}`).
    let bare_exports_detached = assignments
        .iter()
        .any(|assign| chain_writes(assign, is_module_exports_target))
        && !assignments
            .iter()
            .any(|assign| chain_writes(assign, is_exports_identifier_target));
    for assign in assignments {
        record_assignment_chain(assign, bare_exports_detached, &mut rebound);
    }
    ModuleReboundExports {
        slots: rebound,
        aliased_locals: BTreeSet::new(),
    }
}

/// Whether one write in the whole file fills the export `slot`: the top-level
/// one that makes its owner (#23588), statement `own`. `code` is `source` with its strings and
/// comments blanked, at the same offsets.
///
/// Another name for the exported object could write the slot unseen, so each
/// `exports` and `module` has to stand in a form that is known to make none,
/// and `.slot =` may stand once, whatever is before it.
pub(super) fn slot_is_written_once(
    statements: &[Statement<'_>],
    own: usize,
    source: &str,
    code: &str,
    slot: &str,
) -> bool {
    let written = |statement: &Statement<'_>, target: fn(&AssignmentTarget<'_>) -> bool| {
        matches!(statement, Statement::ExpressionStatement(expression)
            if matches!(&expression.expression, Expression::AssignmentExpression(assign)
                if chain_writes(assign, target)))
    };
    // A new whole export has to stand before the slot's own statement, and that
    // has to write the new object: `module.exports.f = ..`, or `exports.f = ..`
    // after `exports = module.exports = ..`.
    let on_module = statements.get(own).is_some_and(|own| {
        written(own, |target| {
            matches!(target, AssignmentTarget::StaticMemberExpression(member)
                if is_exports_object(&member.object, true))
        })
    });
    let mut whole = 0;
    for (at, statement) in statements.iter().enumerate() {
        if written(statement, is_module_exports_target) {
            if at > own || !(on_module || written(statement, is_exports_identifier_target)) {
                return false;
            }
            whole += 1;
        }
    }
    let writes = code
        .match_indices('.')
        .filter_map(|(at, _)| after_word(code[at + 1..].trim_start(), slot))
        .filter(|rest| is_assigned(rest))
        .count();
    writes == 1
        && super::commonjs_entries::module_exports_writes_in_text(code) == whole
        && words(code, "exports").all(|at| exports_makes_no_alias(source, code, at, slot))
        && words(code, "module").all(|at| {
            code[at + "module".len()..].trim_start().starts_with('.')
                // `require.main === module`, `typeof module`
                || code[..at].trim_end().ends_with("==")
                || code[..at].trim_end().ends_with("typeof")
        })
}

/// Where `word` stands in `code` as a name of its own, not as a member; the
/// `exports` of `module.exports` counts.
fn words<'c>(code: &'c str, word: &'static str) -> impl Iterator<Item = usize> + 'c {
    code.match_indices(word)
        .map(|(at, _)| at)
        .filter(move |at| {
            let before = &code[..*at];
            let member = before.ends_with('.') && !before.ends_with("module.");
            !member
                && !before.ends_with(super::is_javascript_identifier_char)
                && after_word(&code[*at..], word).is_some()
        })
}

/// What follows `word` at the start of `text`, when the name ends there.
fn after_word<'c>(text: &'c str, word: &str) -> Option<&'c str> {
    text.strip_prefix(word)
        .filter(|rest| !rest.starts_with(super::is_javascript_identifier_char))
        .map(str::trim_start)
}

fn is_assigned(rest: &str) -> bool {
    let operator = rest.trim_start_matches(['|', '&', '?', '+']);
    operator.starts_with('=') && !operator.starts_with("==") && !operator.starts_with("=>")
}

/// Whether the `exports` at `at` is one of the forms that write another slot,
/// read one, or are counted elsewhere.
fn exports_makes_no_alias(source: &str, code: &str, at: usize, slot: &str) -> bool {
    let rest = code[at + "exports".len()..].trim_start();
    let before = code[..at].strip_suffix("module.").unwrap_or(&code[..at]);
    let before = before.trim_end();
    if let Some(member) = rest.strip_prefix('.') {
        let Some(rest) = after_word(member.trim_start(), slot) else {
            return true;
        };
        // `[exports.f] = ..` and `for (exports.f of ..)` write it too.
        return is_assigned(rest)
            || rest.starts_with(['(', '.'])
            || before.ends_with('=')
            || before.ends_with("return");
    }
    if is_assigned(rest) {
        // `exports = module.exports = f`, not `app = exports = ..`.
        return before
            .strip_suffix('=')
            .is_none_or(|before| before.trim_end().ends_with("exports"));
    }
    // `Object.defineProperty(exports, "__esModule", ..)`
    before.ends_with("Object.defineProperty(")
        && rest.starts_with(',')
        && source
            .get(code.len() - rest.len() + 1..)
            .is_some_and(|name| {
                let name = name.trim_start();
                let quote = name.chars().next().filter(|it| matches!(it, '"' | '\''));
                quote.is_some_and(|quote| {
                    let name = name[1..].split(quote).next().unwrap_or(slot);
                    name != slot && !name.contains('\\')
                })
            })
}

/// Whether `assign` or an assignment chained on its right side writes a
/// target matching `matches`.
fn chain_writes(
    assign: &AssignmentExpression<'_>,
    matches: impl Fn(&AssignmentTarget<'_>) -> bool,
) -> bool {
    let mut current = assign;
    loop {
        if current.operator == AssignmentOperator::Assign && matches(&current.left) {
            return true;
        }
        match current.right.get_inner_expression() {
            Expression::AssignmentExpression(inner) => current = inner,
            _ => return false,
        }
    }
}

fn is_module_exports_target(target: &AssignmentTarget<'_>) -> bool {
    matches!(target, AssignmentTarget::StaticMemberExpression(member) if is_module_exports(member))
}

fn is_exports_identifier_target(target: &AssignmentTarget<'_>) -> bool {
    matches!(target, AssignmentTarget::AssignmentTargetIdentifier(identifier) if identifier.name == "exports")
}

/// Record every export slot written by `assign` and the assignments chained
/// on its right side (`exports.a = exports.b = value`); each target holds the
/// innermost value.
/// A bare `exports.N` write is skipped when `bare_exports_detached`.
fn record_assignment_chain(
    assign: &AssignmentExpression<'_>,
    bare_exports_detached: bool,
    rebound: &mut BTreeSet<String>,
) {
    let mut targets = vec![assign];
    let mut value = &assign.right;
    // A compound inner assignment (`exports.cost ||= price`, `+=`) yields the
    // slot's combined value, not its right side, so the chain stops there and
    // the outer targets hold that expression (#19408).
    while let Expression::AssignmentExpression(inner) = value.get_inner_expression()
        && inner.operator == AssignmentOperator::Assign
    {
        targets.push(inner);
        value = &inner.right;
    }
    let value = value.get_inner_expression();
    let value_name = match value {
        Expression::Identifier(identifier) => Some(identifier.name.as_str()),
        _ => None,
    };
    for target in targets {
        if target.operator != AssignmentOperator::Assign {
            continue;
        }
        match &target.left {
            AssignmentTarget::StaticMemberExpression(member) if is_module_exports(member) => {
                if let Expression::ObjectExpression(object) = value {
                    record_object_entries(object, rebound);
                }
            }
            AssignmentTarget::StaticMemberExpression(member)
                if is_exports_object(&member.object, bare_exports_detached) =>
            {
                record_slot(member.property.name.as_str(), value_name, rebound);
            }
            AssignmentTarget::ComputedMemberExpression(member)
                if is_exports_object(&member.object, bare_exports_detached) =>
            {
                if let Expression::StringLiteral(key) = &member.expression {
                    record_slot(key.value.as_str(), value_name, rebound);
                }
            }
            _ => {}
        }
    }
}

/// The entries of a whole-export object literal: `{ price }` binds `price`
/// to itself, while `{ price: flat }`, `{ price: () => 6 }` and
/// `{ price() {} }` bind it to another value.
fn record_object_entries(
    object: &oxc_ast::ast::ObjectExpression<'_>,
    rebound: &mut BTreeSet<String>,
) {
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            continue;
        };
        if property.computed {
            continue;
        }
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.as_str(),
            PropertyKey::StringLiteral(key) => key.value.as_str(),
            _ => continue,
        };
        let value_name = match property.value.get_inner_expression() {
            Expression::Identifier(identifier)
                if property.kind == PropertyKind::Init && !property.method =>
            {
                Some(identifier.name.as_str())
            }
            _ => None,
        };
        record_slot(key, value_name, rebound);
    }
}

fn record_slot(slot: &str, value_name: Option<&str>, rebound: &mut BTreeSet<String>) {
    if value_name != Some(slot) {
        rebound.insert(slot.to_string());
    }
}

/// `exports` (unless detached from the module's exports) or `module.exports`.
fn is_exports_object(object: &Expression<'_>, bare_exports_detached: bool) -> bool {
    match object.get_inner_expression() {
        Expression::Identifier(object) => !bare_exports_detached && object.name == "exports",
        Expression::StaticMemberExpression(inner) => is_module_exports(inner),
        _ => false,
    }
}

fn is_module_exports(member: &oxc_ast::ast::StaticMemberExpression<'_>) -> bool {
    member.property.name == "exports"
        && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
}

#[cfg(test)]
mod tests;
