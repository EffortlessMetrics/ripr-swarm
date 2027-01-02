//! Conditions that hold nothing the test file made (#23010).
//!
//! `if (Date.now() > 0) return;` and `if (load(0) > 0) return;` decide like
//! `if (process.env.CI) return;`: the answer comes from outside the test, and
//! a taken guard skips the assertion without a word. A condition on a value
//! the file holds (`if (!result.ok) return;`) is the test's own data and is
//! not read here.

use super::super::related_tests::is_javascript_identifier_char;
use oxc_ast::ast::{
    ArrowFunctionExpression, Expression, Function, IdentifierReference, StaticMemberExpression,
    ThisExpression, UnaryExpression, UnaryOperator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// Globals that hold nothing a test puts there.
const GLOBALS: [&str; 30] = [
    "Array",
    "BigInt",
    "Boolean",
    "Buffer",
    "Bun",
    "Date",
    "Deno",
    "Infinity",
    "Intl",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Reflect",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "crypto",
    "globalThis",
    "isNaN",
    "navigator",
    "os",
    "parseFloat",
    "parseInt",
    "performance",
    "process",
    "undefined",
];

/// The names a condition reads, when nothing but an import can make it the
/// test's own: each one then has to be imported.
#[derive(Default)]
struct Names {
    imported: Vec<String>,
    /// It reads something that is no import: a member of a module's object, a
    /// function written in place, `this`.
    own: bool,
}

impl<'a> Visit<'a> for Names {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        let name = name.name.as_str();
        if !GLOBALS.contains(&name) && !self.imported.iter().any(|known| known == name) {
            self.imported.push(name.to_string());
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `store.ready` may hold what the test did to `store`.
        if let Expression::Identifier(object) = member.object.get_inner_expression() {
            self.own |= !GLOBALS.contains(&object.name.as_str());
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        // `typeof window` asks which host runs the test.
        if unary.operator == UnaryOperator::Typeof
            && matches!(&unary.argument, Expression::Identifier(name)
                if matches!(name.name.as_str(), "window" | "document"))
        {
            return;
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.own = true;
    }

    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {
        self.own = true;
    }

    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {
        self.own = true;
    }
}

/// Whether `condition` reads nothing the test file made. `leaves` says whether
/// the branch it guards can end the test and is asked before the imports are.
/// Whether a name is imported and never redeclared depends only on this file.
/// Reuse that answer within a single chain, never the whole condition's verdict.
pub(super) fn decides_from_outside(
    condition: &Expression<'_>,
    source: &str,
    outside_names: &mut std::collections::BTreeMap<String, bool>,
    leaves: impl FnOnce() -> bool,
) -> bool {
    let mut names = Names::default();
    names.visit_expression(condition);
    !names.own
        && leaves()
        && names.imported.into_iter().all(|name| {
            *outside_names
                .entry(name)
                .or_insert_with_key(|name| is_imported(source, name) && !is_declared(source, name))
        })
}

fn has_name(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        !text[..at].ends_with(is_javascript_identifier_char)
            && !text[at + name.len()..].starts_with(is_javascript_identifier_char)
    })
}

/// Whether an `import .. from` of the file, or a `const .. = require(..)`,
/// names `name`.
fn is_imported(source: &str, name: &str) -> bool {
    #[cfg(test)]
    super::OUTSIDE_NAME_READS.set(super::OUTSIDE_NAME_READS.get() + 1);
    let by_import = source.match_indices("import").any(|(at, word)| {
        let starts = source[..at]
            .chars()
            .next_back()
            .is_none_or(|before| matches!(before, '\n' | ';' | ' ' | '\t' | '\r'));
        let clause = &source[at + word.len()..];
        starts
            && clause
                .find(" from")
                .or_else(|| clause.find("}from"))
                .is_some_and(|end| {
                    !clause[..end].contains(['(', ';', '=']) && has_name(&clause[..end], name)
                })
    });
    by_import
        || source.match_indices("require(").any(|(at, _)| {
            let before = &source[..at];
            let start = ["const ", "let ", "var "]
                .iter()
                .filter_map(|word| before.rfind(word))
                .max();
            start.is_some_and(|start| {
                before[start..]
                    .trim_end()
                    .strip_suffix('=')
                    .is_some_and(|binding| !binding.contains([';', '(']) && has_name(binding, name))
            })
        })
}

/// Whether the file declares `name` again: `const f = ..` over an import `f`.
fn is_declared(source: &str, name: &str) -> bool {
    source.match_indices(name).any(|(at, _)| {
        let before = source[..at].trim_end();
        let word = ["const", "let", "var", "function"]
            .into_iter()
            .any(|word| before.ends_with(word) && before.len() < at);
        let rest = source[at + name.len()..].trim_start();
        word && !rest.starts_with(is_javascript_identifier_char)
            && !rest
                .strip_prefix('=')
                .is_some_and(|value| value.trim_start().starts_with("require("))
    })
}
