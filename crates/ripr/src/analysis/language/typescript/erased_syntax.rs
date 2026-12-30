//! Edits of erased syntax inside an expression (#20897).
//!
//! TypeScript drops `x!`, `x as T`, `x satisfies T`, `<T>x` and explicit type
//! arguments when it compiles, so an edit of only these emits the same
//! JavaScript and no test can notice it. `annotation_only.rs` covers the
//! annotations of one line and `type_only_lines.rs` the lines inside one type.
//! Here both versions of the file are parsed, the syntax above is taken out of
//! both trees, and the trees are compared, so precedence and every other token
//! that reaches the output still count.
//!
//! The rule fails closed. A plain JavaScript file, a version that does not
//! parse, or a decorator anywhere (decorator metadata reads types) keeps every
//! line probed. Enum and namespace bodies are compared as written.

use super::comment_whitespace_only::reconstruct_old_source;
use super::parse::{nesting_over_budget, parse_on_worker, source_may_contain_jsx};
use super::source_type_for;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use oxc_allocator::{Allocator, TakeIn};
use oxc_ast::ast::{
    CallExpression, ChainElement, ChainExpression, Class, Decorator, Expression, JSXOpeningElement,
    NewExpression, Program, TSEnumDeclaration, TSModuleDeclaration, TaggedTemplateExpression,
};
use oxc_ast_visit::{VisitMut, walk_mut};
use oxc_parser::{ParseOptions, Parser};
use oxc_span::ContentEq;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Most lines tried one by one when the file also holds another change.
const MAX_LINES_TRIED: usize = 32;

/// The changed lines that rewrote only erased syntax.
#[derive(Debug, Default)]
pub(super) struct ErasedEdit {
    /// Every change in the file is of that kind, removed lines included.
    pub(super) whole_file: bool,
    /// New-side lines of that kind.
    pub(super) added_lines: BTreeSet<usize>,
}

pub(super) fn erased_syntax_edit(
    changed: &ChangedFile,
    new_source: &str,
    counterparts: &BTreeMap<usize, &ChangedLine>,
) -> ErasedEdit {
    let typescript = changed
        .path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "ts" | "tsx" | "mts" | "cts"));
    let mut lines = changed.added_lines.iter().chain(&changed.removed_lines);
    if !typescript || !lines.any(|line| may_hold_erased_syntax(&line.text)) {
        return ErasedEdit::default();
    }
    let Some(old_source) =
        reconstruct_old_source(new_source, &changed.added_lines, &changed.removed_lines)
    else {
        return ErasedEdit::default();
    };
    // One line ending on both sides: the rebuilt old version has only `\n`.
    let new_lines: Vec<&str> = new_source.lines().collect();
    let new = joined(&new_lines);
    let old = joined(&old_source.lines().collect::<Vec<_>>());
    if only_erased_syntax_differs(&changed.path, &old, &new) {
        return ErasedEdit {
            whole_file: true,
            added_lines: changed.added_lines.iter().map(|line| line.line).collect(),
        };
    }

    // The file holds another change too. A line counts when putting its old
    // text back leaves the emitted JavaScript as it is.
    let reverted = |lines: &[(usize, &str)]| {
        let mut text = new_lines.clone();
        for (line, old_text) in lines {
            if let Some(slot) = line.checked_sub(1).and_then(|index| text.get_mut(index)) {
                *slot = old_text.trim_end_matches('\r');
            }
        }
        joined(&text)
    };
    let erased: Vec<(usize, &str)> = counterparts
        .iter()
        .filter(|(line, removed)| {
            new_lines
                .get(line.wrapping_sub(1))
                .is_some_and(|text| *text != removed.text.trim_end_matches('\r'))
                && (may_hold_erased_syntax(&removed.text)
                    || may_hold_erased_syntax(new_lines[**line - 1]))
        })
        .take(MAX_LINES_TRIED)
        .map(|(&line, removed)| (line, removed.text.as_str()))
        .filter(|one| only_erased_syntax_differs(&changed.path, &reverted(&[*one]), &new))
        .collect();
    // Each line alone is not enough: put them all back at once.
    if erased.is_empty() || !only_erased_syntax_differs(&changed.path, &reverted(&erased), &new) {
        return ErasedEdit::default();
    }
    ErasedEdit {
        whole_file: false,
        added_lines: erased.into_iter().map(|(line, _)| line).collect(),
    }
}

fn joined(lines: &[&str]) -> String {
    lines.join("\n")
}

/// A cheap first look; the parse decides.
fn may_hold_erased_syntax(text: &str) -> bool {
    text.contains(['!', '<', '>'])
        || text
            .split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
            .any(|word| matches!(word, "as" | "satisfies"))
}

/// Whether two TypeScript sources differ as written and emit the same
/// JavaScript once the erased expression syntax is gone. A change of layout
/// alone does not differ as written, so other rules keep that line. `false`
/// when either cannot be read.
fn only_erased_syntax_differs(file: &Path, old: &str, new: &str) -> bool {
    if nesting_over_budget(old, source_may_contain_jsx(file)).is_some() {
        return false;
    }
    let old = old.to_string();
    parse_on_worker(file, new, move |file, new, allocator| {
        let (Some(mut old), Some(mut new)) = (
            program(file, &old, allocator),
            program(file, new, allocator),
        ) else {
            return false;
        };
        !old.content_eq(&new)
            && erase(&mut old, allocator)
            && erase(&mut new, allocator)
            && old.content_eq(&new)
    })
    .unwrap_or(false)
}

fn program<'a>(file: &Path, source: &str, allocator: &'a Allocator) -> Option<Program<'a>> {
    let source = allocator.alloc_str(source);
    let parsed = Parser::new(allocator, source, source_type_for(file))
        .with_options(ParseOptions {
            // `(n + 1) as any` and `n + 1` are one tree without the parens.
            preserve_parens: false,
            ..ParseOptions::default()
        })
        .parse();
    (!parsed.panicked && parsed.errors.is_empty()).then_some(parsed.program)
}

/// Takes the erased syntax out of `program`. `false` when it holds a
/// decorator, whose metadata reads types.
fn erase<'a>(program: &mut Program<'a>, allocator: &'a Allocator) -> bool {
    let mut eraser = Eraser {
        allocator,
        decorated: false,
    };
    eraser.visit_program(program);
    !eraser.decorated
}

struct Eraser<'a> {
    allocator: &'a Allocator,
    decorated: bool,
}

impl<'a> VisitMut<'a> for Eraser<'a> {
    fn visit_expression(&mut self, it: &mut Expression<'a>) {
        loop {
            let inner = match it {
                Expression::TSAsExpression(wrapper) => &mut wrapper.expression,
                Expression::TSSatisfiesExpression(wrapper) => &mut wrapper.expression,
                Expression::TSNonNullExpression(wrapper) => &mut wrapper.expression,
                Expression::TSTypeAssertion(wrapper) => &mut wrapper.expression,
                Expression::TSInstantiationExpression(wrapper) => &mut wrapper.expression,
                _ => break,
            }
            .take_in(self.allocator);
            *it = inner;
        }
        walk_mut::walk_expression(self, it);
    }

    /// `a?.b!` puts the `!` on the chain itself.
    fn visit_chain_expression(&mut self, it: &mut ChainExpression<'a>) {
        if let ChainElement::TSNonNullExpression(wrapper) = &mut it.expression {
            match wrapper.expression.take_in(self.allocator) {
                Expression::CallExpression(call) => {
                    it.expression = ChainElement::CallExpression(call);
                }
                Expression::StaticMemberExpression(member) => {
                    it.expression = ChainElement::StaticMemberExpression(member);
                }
                Expression::ComputedMemberExpression(member) => {
                    it.expression = ChainElement::ComputedMemberExpression(member);
                }
                Expression::PrivateFieldExpression(member) => {
                    it.expression = ChainElement::PrivateFieldExpression(member);
                }
                other => wrapper.expression = other,
            }
        }
        walk_mut::walk_chain_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
        it.type_arguments = None;
        walk_mut::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &mut NewExpression<'a>) {
        it.type_arguments = None;
        walk_mut::walk_new_expression(self, it);
    }

    fn visit_tagged_template_expression(&mut self, it: &mut TaggedTemplateExpression<'a>) {
        it.type_arguments = None;
        walk_mut::walk_tagged_template_expression(self, it);
    }

    fn visit_jsx_opening_element(&mut self, it: &mut JSXOpeningElement<'a>) {
        it.type_arguments = None;
        walk_mut::walk_jsx_opening_element(self, it);
    }

    fn visit_class(&mut self, it: &mut Class<'a>) {
        it.super_type_arguments = None;
        walk_mut::walk_class(self, it);
    }

    fn visit_decorator(&mut self, _: &mut Decorator<'a>) {
        self.decorated = true;
    }

    // Both emit code from what they hold, so their bodies stay as written.
    fn visit_ts_enum_declaration(&mut self, _: &mut TSEnumDeclaration<'a>) {}

    fn visit_ts_module_declaration(&mut self, _: &mut TSModuleDeclaration<'a>) {}
}
