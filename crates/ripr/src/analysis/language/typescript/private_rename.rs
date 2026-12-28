//! #20251: an unexported module-level name renamed throughout its file.
//!
//! `const RE = /^\.\//` renamed to `LEADING` at its declaration and its uses
//! runs the same code, so none of those lines has a behavior for a test to
//! notice. The rename counts only when all of this holds, on both sides:
//!
//! - the file parses and is a module (it imports or exports something), so
//!   its top-level names are not globals another script can read;
//! - the name is bound once, by an unexported top-level `const`, `let` or
//!   `function` on a paired line;
//! - the old name is gone from the new file and the new name was not in the
//!   old one, comments and strings included;
//! - the name is never a JSX tag or attribute, a property, a shorthand property (`{ RE }`), a label
//!   or an export specifier, and is not inside a string, a template's text,
//!   JSX text or a regular expression;
//! - a renamed function (or a variable that holds one) is only ever called:
//!   passed as a value, its `.name` travels with it. A variable that holds a
//!   class is never read as renamed;
//! - no function or class is assigned to the variable later (`x = () => 1`
//!   names the function `x`);
//! - neither name is one a compiled JSX element refers to (`React`, `h`),
//!   and the file itself uses the name: one it does not may be the project's
//!   own `jsxFactory`;
//! - the file does not call `eval`, and writes no variable's name with an
//!   escape (`N\u0045W`).
//!
//! Not covered: a test that reads the private name by its text from another
//! file (`rewire`), and a stack trace that prints a function's name.

use super::super::private_rename::{around_name, rename_only_lines, spells};
use super::comment_whitespace_only::reconstruct_old_source;
use super::*;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, AssignmentTargetPropertyIdentifier,
    AssignmentTargetWithDefault, BindingIdentifier, BindingPattern, CallExpression,
    ExportSpecifier, Expression, IdentifierName, IdentifierReference, JSXIdentifier, JSXText,
    LabelIdentifier, Program, RegExpLiteral, Statement, StringLiteral, TemplateElement,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::{BTreeMap, BTreeSet};

/// Added lines of `changed` that only apply an established private rename.
pub(crate) fn private_rename_lines(
    changed: &ChangedFile,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    new_source: Option<&str>,
) -> BTreeSet<usize> {
    let Some(new_source) = new_source else {
        return BTreeSet::new();
    };
    let mut old_source: Option<Option<String>> = None;
    rename_only_lines(
        &changed.added_lines,
        counterparts,
        declares,
        |from, to, old_line, new_line| {
            let Some(old_source) = old_source
                .get_or_insert_with(|| {
                    reconstruct_old_source(new_source, &changed.added_lines, &changed.removed_lines)
                })
                .as_deref()
            else {
                return false;
            };
            !JSX_FACTORIES.contains(&from)
                && !JSX_FACTORIES.contains(&to)
                && !spells(new_source, from)
                && !spells(old_source, to)
                && renamed_binding(&changed.path, old_source, from, old_line)
                    .zip(renamed_binding(&changed.path, new_source, to, new_line))
                    .is_some_and(|(old, new)| old == new)
        },
    )
}

/// Names a compiled JSX element may refer to without the file spelling them.
const JSX_FACTORIES: [&str; 3] = ["React", "h", "jsx"];

/// Whether `line` can open a declaration of `name`; the syntax tree decides.
/// Most changed lines are uses and need no parse.
fn declares(line: &str, name: &str) -> bool {
    around_name(line, name)
        .and_then(|(before, _)| before)
        .is_some_and(|word| matches!(word, "const" | "let" | "function"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Binding {
    Function,
    Value,
}

/// How `source` binds `name` at top level on `line`, when that is its only
/// binding and no use of it can observe the spelling.
fn renamed_binding(file: &Path, source: &str, name: &str, line: usize) -> Option<Binding> {
    let name = name.to_owned();
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() || ret.panicked {
            return None;
        }
        let is_module = ret
            .program
            .body
            .iter()
            .any(|statement| statement.as_module_declaration().is_some());
        let binding = is_module
            .then(|| top_level_binding(&ret.program, source, &name, line))
            .flatten()?;
        let mut uses = Uses {
            name: &name,
            source,
            bindings: 0,
            references: 0,
            calls: 0,
            observed: false,
        };
        uses.visit_program(&ret.program);
        (!uses.observed
            && uses.bindings == 1
            && uses.references > 0
            && (binding == Binding::Value || uses.references == uses.calls))
            .then_some(binding)
    })
    .ok()
    .flatten()
}

fn top_level_binding(
    program: &Program<'_>,
    source: &str,
    name: &str,
    line: usize,
) -> Option<Binding> {
    let on_line = |id: &BindingIdentifier<'_>| {
        id.name.as_str() == name
            && source
                .get(..id.span.start as usize)
                .is_some_and(|before| before.matches('\n').count() + 1 == line)
    };
    program.body.iter().find_map(|statement| match statement {
        Statement::FunctionDeclaration(function) => (function.body.is_some()
            && function.id.as_ref().is_some_and(on_line))
        .then_some(Binding::Function),
        Statement::VariableDeclaration(declaration) if !declaration.declare => {
            let [declarator] = declaration.declarations.as_slice() else {
                return None;
            };
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            if !on_line(id) || declaration.kind.is_var() {
                return None;
            }
            match declarator.init.as_ref()?.get_inner_expression() {
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                    Some(Binding::Function)
                }
                Expression::ClassExpression(_) => None,
                _ => Some(Binding::Value),
            }
        }
        _ => None,
    })
}

/// Every place one file spells the name.
struct Uses<'s> {
    name: &'s str,
    source: &'s str,
    bindings: usize,
    references: usize,
    /// References that are the callee of a call.
    calls: usize,
    /// The spelling is read somewhere, or may be.
    observed: bool,
}

impl Uses<'_> {
    fn is_named(&self, target: &AssignmentTarget<'_>) -> bool {
        matches!(target, AssignmentTarget::AssignmentTargetIdentifier(it) if it.name.as_str() == self.name)
    }
    /// `N\u0045W` is a use of `NEW` that a search of the text cannot see.
    fn escaped(&mut self, start: u32, name: &str) {
        self.observed |= self
            .source
            .get(start as usize..)
            .is_none_or(|text| !text.starts_with(name));
    }
    fn text(&mut self, start: u32, end: u32) {
        self.observed |= self
            .source
            .get(start as usize..end as usize)
            .is_none_or(|text| spells(text, self.name));
    }
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.bindings += usize::from(it.name.as_str() == self.name);
        self.escaped(it.span.start, it.name.as_str());
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.references += usize::from(it.name.as_str() == self.name);
        self.escaped(it.span.start, it.name.as_str());
        self.observed |= it.name.as_str() == "eval";
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::Identifier(callee) = &it.callee {
            self.calls += usize::from(callee.name.as_str() == self.name);
        }
        walk::walk_call_expression(self, it);
    }
    fn visit_identifier_name(&mut self, it: &IdentifierName<'a>) {
        self.observed |= it.name.as_str() == self.name;
    }
    fn visit_jsx_identifier(&mut self, it: &JSXIdentifier<'a>) {
        self.observed |= it.name.as_str() == self.name;
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        self.observed |= self.is_named(&it.left)
            && matches!(
                it.right.get_inner_expression(),
                Expression::ArrowFunctionExpression(_)
                    | Expression::FunctionExpression(_)
                    | Expression::ClassExpression(_)
            );
        walk::walk_assignment_expression(self, it);
    }
    fn visit_assignment_target_with_default(&mut self, it: &AssignmentTargetWithDefault<'a>) {
        self.observed |= self.is_named(&it.binding);
        walk::walk_assignment_target_with_default(self, it);
    }
    fn visit_label_identifier(&mut self, it: &LabelIdentifier<'a>) {
        self.observed |= it.name.as_str() == self.name;
    }
    fn visit_assignment_target_property_identifier(
        &mut self,
        it: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.observed |= it.binding.name.as_str() == self.name;
        walk::walk_assignment_target_property_identifier(self, it);
    }
    fn visit_export_specifier(&mut self, it: &ExportSpecifier<'a>) {
        self.text(it.span.start, it.span.end);
        // `export { O\u004CD }` exports `OLD`.
        self.observed |= self
            .source
            .get(it.span.start as usize..it.span.end as usize)
            .is_none_or(|text| text.contains('\\'));
    }
    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        self.text(it.span.start, it.span.end);
    }
    fn visit_template_element(&mut self, it: &TemplateElement<'a>) {
        self.text(it.span.start, it.span.end);
    }
    fn visit_jsx_text(&mut self, it: &JSXText<'a>) {
        self.text(it.span.start, it.span.end);
    }
    fn visit_reg_exp_literal(&mut self, it: &RegExpLiteral<'a>) {
        self.text(it.span.start, it.span.end);
    }
}

#[cfg(test)]
mod tests;
