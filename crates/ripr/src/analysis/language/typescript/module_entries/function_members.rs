//! Functions assigned to a property of a top-level function (#20609).
//!
//! ```js
//! const picomatch = (glob, options) => picomatch.makeRe(glob, options);
//! picomatch.makeRe = (input, options) => parse(input, options);
//! module.exports = picomatch;
//! ```
//!
//! `picomatch.makeRe` is a function of this module like any declaration, so
//! it is a node of the entry graph keyed by its spelling, and a call of
//! `picomatch.makeRe(...)` is an edge to it.
//!
//! Fail-closed: the property must be written once in the whole module, and
//! the module may use the function only by calling it, by naming one of its
//! properties and by exporting it. Handing it on (`Object.assign(fn, x)`,
//! `patch(fn)`, `fn[key] = x`) could replace the property.

use super::super::tests_extract::identifier_occurrences;
use super::{
    CallText, ModuleNode, collect_arrow_as, collect_function_as, is_javascript_identifier_char,
    span_text, unwrap_type_wrappers,
};
use oxc_ast::ast::{AssignmentOperator, AssignmentTarget, Expression, Statement};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// One `fn.member = <function>` of the module.
pub(super) struct FunctionMember<'a> {
    /// The node key, `fn.member`, borrowed from the source.
    pub(super) key: &'a str,
    function: &'a str,
}

/// Adds a node for each function the top level assigns to a property of a
/// function declared in this module, and returns them.
pub(super) fn collect_function_members<'a>(
    statements: &'a [Statement<'a>],
    source: &'a str,
    reassigned: &HashSet<&str>,
    nodes: &mut BTreeMap<&'a str, ModuleNode<'a>>,
) -> Vec<FunctionMember<'a>> {
    let mut members = Vec::new();
    let mut masked: Option<String> = None;
    for statement in statements {
        let Statement::ExpressionStatement(statement) = statement else {
            continue;
        };
        let Expression::AssignmentExpression(assign) = &statement.expression else {
            continue;
        };
        let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
            continue;
        };
        let Expression::Identifier(object) = &target.object else {
            continue;
        };
        let function = object.name.as_str();
        let member = target.property.name.as_str();
        let key = span_text(source, target.span);
        let named_here = nodes
            .get(function)
            .is_some_and(|node| node.factory.is_none() && !node.call_texts.is_empty());
        if assign.operator != AssignmentOperator::Assign
            || !named_here
            || reassigned.contains(function)
            || nodes.contains_key(key)
            // `fn . member` or a comment between the parts: the key would not
            // be the spelling a call uses.
            || key.strip_prefix(function).and_then(|rest| rest.strip_prefix('.')) != Some(member)
        {
            continue;
        }
        let value = unwrap_type_wrappers(&assign.right);
        if !matches!(
            value,
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
        ) {
            continue;
        }
        let masked = masked
            .get_or_insert_with(|| super::super::classifier::ts_mask_literals_and_comments(source));
        if !stays_in_this_module(masked, function) || writes_of(masked, function, member) != 1 {
            continue;
        }
        let collected = match value {
            Expression::FunctionExpression(func) => collect_function_as(func, key, source, nodes),
            Expression::ArrowFunctionExpression(arrow) => {
                collect_arrow_as(arrow, key, source, nodes);
                true
            }
            _ => false,
        };
        if collected {
            members.push(FunctionMember { key, function });
        }
    }
    members
}

/// Every mention of `function` declares it, calls it, names a property of it
/// or is the exported value.
pub(in super::super) fn stays_in_this_module(masked: &str, function: &str) -> bool {
    identifier_occurrences(masked, function).all(|at| {
        let after = masked[at + function.len()..].trim_start();
        if after.starts_with('(') || after.starts_with("?.") {
            return true;
        }
        if after.starts_with('.') {
            return !after.starts_with("..");
        }
        let before = masked[..at].trim_end();
        let declared = ["const", "let", "var", "function"]
            .iter()
            .any(|keyword| before.ends_with(keyword));
        let exported = before.ends_with("export default")
            || before
                .strip_suffix('=')
                .is_some_and(|rest| rest.trim_end().ends_with("module.exports"));
        declared || exported
    })
}

/// How often the module writes or deletes `function.member`.
fn writes_of(masked: &str, function: &str, member: &str) -> usize {
    identifier_occurrences(masked, function)
        .filter(|at| {
            let Some(rest) = masked[at + function.len()..]
                .trim_start()
                .strip_prefix('.')
                .and_then(|rest| rest.trim_start().strip_prefix(member))
                .filter(|rest| !rest.starts_with(is_javascript_identifier_char))
            else {
                return false;
            };
            let rest = rest.trim_start();
            let operator =
                rest.trim_start_matches(['+', '-', '*', '/', '%', '&', '|', '^', '?', '<', '>']);
            let assigned = operator.starts_with('=')
                && !operator.starts_with("==")
                && !operator.starts_with("=>")
                && !(rest.starts_with("<=") || rest.starts_with(">="));
            let updated = rest.starts_with("++")
                || rest.starts_with("--")
                || masked[..*at].trim_end().ends_with("++")
                || masked[..*at].trim_end().ends_with("--");
            assigned || updated || masked[..*at].trim_end().ends_with("delete")
        })
        .count()
}

/// The members `node` calls as `fn.member(...)` while `fn` is still the
/// module's function there: a parameter, a local or any other use of the
/// name in the enclosing function gives no edge.
pub(super) fn member_calls<'m>(
    node: &ModuleNode<'_>,
    nodes: &BTreeMap<&str, ModuleNode<'_>>,
    members: &'m [FunctionMember<'_>],
) -> BTreeSet<&'m str> {
    let texts: Vec<&CallText<'_>> = match node.factory {
        Some(factory) => nodes
            .get(factory)
            .map(|factory| factory.returned_texts.iter().collect())
            .unwrap_or_default(),
        None => node.call_texts.iter().collect(),
    };
    let mut called = BTreeSet::new();
    for text in texts {
        for member in members {
            if called.contains(member.key) || !text.calls.contains(member.key) {
                continue;
            }
            let calls = super::super::classifier::ts_mask_literals_and_comments(&text.calls);
            let runs = identifier_occurrences(&calls, member.function)
                .into_iter()
                .any(|at| {
                    calls[at..]
                        .strip_prefix(member.key)
                        .is_some_and(|rest| rest.starts_with('(') || rest.starts_with("?.("))
                });
            let scope = super::super::classifier::ts_mask_literals_and_comments(text.scope);
            if runs && stays_the_module_function(&scope, member.function) {
                called.insert(member.key);
            }
        }
    }
    called
}

/// Every mention of `function` in `scope` is a call or names a property.
fn stays_the_module_function(scope: &str, function: &str) -> bool {
    identifier_occurrences(scope, function).all(|at| {
        let after = scope[at + function.len()..].trim_start();
        let before = scope[..at].trim();
        // Another declaration of the name; the scope may open with the
        // function's own one.
        let declared =
            before.ends_with("function") && !matches!(before, "function" | "async function");
        !declared
            && (after.starts_with('(')
                || after.starts_with("?.")
                || (after.starts_with('.') && !after.starts_with("..")))
    })
}
