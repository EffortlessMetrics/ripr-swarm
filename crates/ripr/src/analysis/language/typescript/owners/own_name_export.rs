//! A whole export that also hands itself out under its own name:
//! `module.exports = parse; module.exports.parse = parse;` or
//! `parse.parse = parse;` (RIPR-SPEC-0243 rule 19).
//!
//! `require()` then hands back the function, and `require().parse` is the
//! same function, so both readings name the owner.

use super::super::commonjs_default_class::{member_chain_is_assigned, object_call_on_binding};
use super::is_module_exports;
use oxc_ast::ast::{
    AssignmentExpression, AssignmentOperator, AssignmentTarget, Expression, Program, Statement,
};
use std::ops::Range;

/// The top-level statements that give the whole export `name` a property of
/// its own name holding `name` itself. `None` when there is none, or when
/// another write may give that property another value.
///
/// `code` is the masked source; the caller has checked the file-level gate.
pub(super) fn own_name_writes(
    program: &Program<'_>,
    name: &str,
    code: &str,
) -> Option<Vec<Range<usize>>> {
    let mut replaced_at = None;
    let mut writes: Vec<(usize, Range<usize>)> = Vec::new();
    for (index, statement) in program.body.iter().enumerate() {
        let Statement::ExpressionStatement(expression) = statement else {
            continue;
        };
        let Expression::AssignmentExpression(assign) = &expression.expression else {
            continue;
        };
        if matches!(&assign.left, AssignmentTarget::StaticMemberExpression(member) if is_module_exports(member))
        {
            replaced_at = Some(index);
        }
        let Some(on_module) = writes_own_name(assign, name) else {
            continue;
        };
        // `module.exports.parse = parse` before `module.exports = parse`
        // lands on the object that is thrown away.
        if on_module && replaced_at.is_none() {
            return None;
        }
        let span = expression.span;
        writes.push((index, span.start as usize..span.end as usize));
    }
    let [(_, write)] = writes.as_slice() else {
        return None;
    };
    // A second `module.exports = ..` may hand out something else.
    let whole = |text: &str| {
        let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
        let writes = compact.match_indices("module.exports=");
        writes
            .filter(|(at, found)| !compact[at + found.len()..].starts_with('='))
            .count()
    };
    if whole(code) > 1 {
        return None;
    }
    // Outside that statement nothing may write the property.
    let rest = super::super::tests_extract::blank_ranges(code, std::slice::from_ref(write));
    let compact: String = rest.chars().filter(|ch| !ch.is_whitespace()).collect();
    let word = |ch: char| ch == '_' || ch == '$' || ch.is_alphanumeric();
    // `JSON.parse(text)` reads a property of that name, it does not write one.
    let named_again = compact.match_indices(name).any(|(at, _)| {
        let member = &compact[at + name.len()..];
        compact[..at].ends_with('.')
            && !member.starts_with(word)
            && member_chain_is_assigned(&compact[at - 1..])
    });
    let written_whole = compact.contains("exports[")
        || compact.contains(&format!("{name}["))
        || [name, "module.exports", "exports"]
            .iter()
            .any(|target| object_call_on_binding(&compact, target));
    // The property itself may be called and nothing else: it can be the target
    // of a destructuring (`({ a: module.exports.parse } = ..)`) or a loop.
    let handled = [name, "module.exports", "exports"].iter().any(|target| {
        let property = format!("{target}.{name}");
        compact.match_indices(&property).any(|(at, _)| {
            let after = &compact[at + property.len()..];
            !compact[..at].ends_with(word) && !after.starts_with(word) && !after.starts_with('(')
        })
    });
    let removed = compact.contains("Reflect.")
        || compact.contains("delete(")
        || [name, "module.exports", "exports"].iter().any(|target| {
            compact.contains(&format!("delete{target}"))
                || compact.contains(&format!("{target}.__proto__"))
        });
    (!named_again && !written_whole && !handled && !removed)
        .then(|| writes.into_iter().map(|(_, write)| write).collect())
}

/// Whether `assign` (or a write further right in its chain) is
/// `module.exports.<name> = name` (`Some(true)`) or `name.<name> = name`
/// (`Some(false)`).
fn writes_own_name(assign: &AssignmentExpression<'_>, name: &str) -> Option<bool> {
    let mut link = assign;
    let mut on_module = None;
    loop {
        if link.operator != AssignmentOperator::Assign {
            return None;
        }
        if let AssignmentTarget::StaticMemberExpression(member) = &link.left
            && member.property.name == name
        {
            match member.object.get_inner_expression() {
                Expression::Identifier(object) if object.name == name => on_module = Some(false),
                Expression::StaticMemberExpression(object) if is_module_exports(object) => {
                    on_module = Some(true);
                }
                _ => return None,
            }
        }
        match link.right.get_inner_expression() {
            Expression::AssignmentExpression(next) => link = next,
            Expression::Identifier(value) if value.name == name => return on_module,
            _ => return None,
        }
    }
}
