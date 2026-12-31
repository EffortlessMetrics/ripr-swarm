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
//! The rule fails closed. A plain JavaScript file on either side of a rename,
//! a version that does not parse, or a decorator anywhere (decorator metadata reads types) keeps every
//! line probed. Enum and namespace bodies are compared as written.

use super::comment_whitespace_only::reconstruct_old_source;
use super::deleted_lines::{added_lines_without_code, recorded_removed_lines};
use super::parse::{nesting_over_budget, parse_on_worker, source_may_contain_jsx};
use super::probe_shape::should_ignore_typescript_changed_line;
use super::types::TypeScriptOwner;
use super::{normalized_path, source_type_for};
use crate::analysis::diff::ChangedFile;
use oxc_allocator::{Allocator, TakeIn};
use oxc_ast::ast::{
    ArrowFunctionExpression, CallExpression, ChainElement, ChainExpression, Class, Decorator,
    Expression, Function, JSXOpeningElement, NewExpression, Program, TSEnumDeclaration,
    TSModuleDeclaration, TaggedTemplateExpression,
};
use oxc_ast_visit::{Visit, VisitMut, walk_mut};
use oxc_parser::{ParseOptions, Parser};
use oxc_span::ContentEq;
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Most changed runs tried when the file also holds another change.
const MAX_RUNS_TRIED: usize = 32;

/// The changed lines that rewrote only erased syntax.
#[derive(Debug, Default)]
pub(super) struct ErasedEdit {
    /// Every change in the file is of that kind, removed lines included.
    pub(super) whole_file: bool,
    /// New-side lines of that kind.
    pub(super) added_lines: BTreeSet<usize>,
    /// Old-side lines of that kind.
    pub(super) removed_lines: BTreeSet<usize>,
}

/// One unbroken block of changed lines: where it starts on each side
/// (0-based) and how many lines it holds there.
#[derive(Clone, Copy)]
struct Run {
    old: usize,
    removed: usize,
    new: usize,
    added: usize,
}

impl Run {
    fn old_range(&self) -> std::ops::Range<usize> {
        self.old..self.old + self.removed
    }

    fn new_range(&self) -> std::ops::Range<usize> {
        self.new..self.new + self.added
    }
}

/// `renames` holds the diff's (old, new) paths, `owners` the workspace owners,
/// and `is_private` says whether a new-side line is refused a finding.
pub(super) fn erased_syntax_edit(
    changed: &ChangedFile,
    new_source: &str,
    renames: &[(PathBuf, PathBuf)],
    owners: &[TypeScriptOwner],
    is_private: impl Fn(usize) -> bool,
) -> ErasedEdit {
    // A renamed file's old version is read with the new path's parser.
    let typescript = is_typescript(&changed.path)
        && renames
            .iter()
            .filter(|(_, new)| new.ends_with(&changed.path) || changed.path.ends_with(new))
            .all(|(old, _)| is_typescript(old));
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
    let old_lines: Vec<&str> = old_source.lines().collect();
    let new = joined(&new_lines);
    let old = joined(&old_lines);
    if only_erased_syntax_differs(&changed.path, &old, &new) {
        return ErasedEdit {
            whole_file: true,
            added_lines: changed.added_lines.iter().map(|line| line.line).collect(),
            removed_lines: changed.removed_lines.iter().map(|line| line.line).collect(),
        };
    }

    // The file holds another change too. A run counts when its edit alone is
    // of this kind both ways: undone inside the new version, and made inside
    // the old one. One line is not enough, since another line of its run (a
    // comment delimiter, a `} else {`) can carry the change and never be
    // probed; the old version catches the same from another run.
    // The new version with `runs` undone, and the old one with them made.
    let swapped = |runs: &[Run]| {
        let (mut undone, mut made) = (new_lines.clone(), old_lines.clone());
        // Last first, so that earlier positions stay put.
        for run in runs.iter().rev() {
            let removed = old_lines.get(run.old_range())?;
            let added = new_lines.get(run.new_range())?;
            undone.splice(run.new_range(), removed.iter().copied());
            made.splice(run.old_range(), added.iter().copied());
        }
        Some((joined(&undone), joined(&made)))
    };
    let erased_only = |runs: &[Run]| {
        swapped(runs).is_some_and(|(undone, made)| {
            only_erased_syntax_differs(&changed.path, &undone, &new)
                && only_erased_syntax_differs(&changed.path, &old, &made)
        })
    };
    let runs = changed_runs(changed, old_lines.len(), new_lines.len());
    let erased: Vec<Run> = runs
        .iter()
        .copied()
        .filter(|run| {
            old_lines
                .get(run.old_range())
                .into_iter()
                .chain(new_lines.get(run.new_range()))
                .flatten()
                .any(|line| may_hold_erased_syntax(line))
        })
        .take(MAX_RUNS_TRIED)
        .filter(|run| erased_only(&[*run]))
        .collect();
    // Each run alone is not enough: take them all at once.
    if erased.is_empty() || !erased_only(&erased) {
        return ErasedEdit::default();
    }
    // Every other run must be able to carry a finding of its own, or else be
    // without effect: a moved `}` or `)` is never probed, and the `!` line
    // it regroups may be the only one that is.
    let carrying = carrying_lines(changed, new_source, owners, is_private);
    let silent: Vec<Run> = runs
        .into_iter()
        .filter(|run| {
            !erased
                .iter()
                .any(|dropped| dropped.new == run.new && dropped.old == run.old)
        })
        .filter(|run| {
            !run.new_range()
                .any(|index| carrying.added.contains(&(index + 1)))
                && !run
                    .old_range()
                    .any(|index| carrying.removed.contains(&(index + 1)))
        })
        .collect();
    let without_effect = |runs: &[Run]| {
        swapped(runs).is_some_and(|(undone, made)| {
            same_as_written(&changed.path, &undone, &new)
                && same_as_written(&changed.path, &old, &made)
        })
    };
    if silent.len() > MAX_RUNS_TRIED
        || !silent.iter().all(|run| without_effect(&[*run]))
        || !(silent.is_empty() || without_effect(&silent))
    {
        return ErasedEdit::default();
    }
    ErasedEdit {
        whole_file: false,
        added_lines: erased
            .iter()
            .flat_map(Run::new_range)
            .map(|index| index + 1)
            .collect(),
        removed_lines: erased
            .iter()
            .flat_map(Run::old_range)
            .map(|index| index + 1)
            .collect(),
    }
}

/// The runs of the diff, in file order. Lines it neither added nor removed
/// stand in the same order on both sides and end a run.
fn changed_runs(changed: &ChangedFile, old_len: usize, new_len: usize) -> Vec<Run> {
    let added: BTreeSet<usize> = changed.added_lines.iter().map(|line| line.line).collect();
    let removed: BTreeSet<usize> = changed.removed_lines.iter().map(|line| line.line).collect();
    let (mut old, mut new) = (0, 0);
    let mut runs = Vec::new();
    while old < old_len || new < new_len {
        let mut run = Run {
            old,
            removed: 0,
            new,
            added: 0,
        };
        while old < old_len && removed.contains(&(old + 1)) {
            old += 1;
            run.removed += 1;
        }
        while new < new_len && added.contains(&(new + 1)) {
            new += 1;
            run.added += 1;
        }
        if run.removed + run.added > 0 {
            runs.push(run);
        } else {
            old += 1;
            new += 1;
        }
    }
    runs
}

fn is_typescript(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "ts" | "tsx" | "mts" | "cts"))
}

/// The lines that can get a finding: new-side numbers and old-side numbers.
struct CarryingLines {
    added: BTreeSet<usize>,
    removed: BTreeSet<usize>,
}

fn carrying_lines(
    changed: &ChangedFile,
    new_source: &str,
    owners: &[TypeScriptOwner],
    is_private: impl Fn(usize) -> bool,
) -> CarryingLines {
    let without_code = added_lines_without_code(changed, Some(new_source));
    let file = normalized_path(&changed.path);
    let file_owners: Vec<&TypeScriptOwner> = owners
        .iter()
        .filter(|owner| normalized_path(&owner.file) == file)
        .collect();
    let added = changed
        .added_lines
        .iter()
        .filter(|line| {
            !should_ignore_typescript_changed_line(&line.text)
                && !without_code.contains(&line.line)
                && !is_private(line.line)
                && file_owners
                    .iter()
                    .any(|owner| (owner.start_line..=owner.end_line).contains(&line.line))
        })
        .map(|line| line.line)
        .collect();
    let mut counterparts = changed.aligned_counterparts();
    let codeless = changed.added_lines_in_quiet_runs(|added| without_code.contains(&added.line));
    counterparts.retain(|line, _| !codeless.contains(line));
    let removed =
        recorded_removed_lines(changed, &counterparts, Some(new_source), owners, is_private);
    CarryingLines { added, removed }
}

fn joined(lines: &[&str]) -> String {
    lines.join("\n")
}

/// A cheap first look; the parse decides. Saying no keeps every finding and
/// posts no parse, so an ordinary edit of a comparison must not pass: `!=`,
/// `!==`, `>`, `<=` and a `<` with a space after it are operators, while type
/// arguments and casts are written `<T`.
pub(super) fn may_hold_erased_syntax(text: &str) -> bool {
    let text = text.trim_end();
    let non_null_or_not =
        text.contains('!') && text.replace("!==", " ").replace("!=", " ").contains('!');
    let opens_type = text.match_indices('<').any(|(at, _)| {
        !text[at + 1..].starts_with(|next: char| next.is_whitespace() || next == '=')
    });
    non_null_or_not
        || opens_type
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

/// Whether both versions parse to one tree, types and all.
fn same_as_written(file: &Path, old: &str, new: &str) -> bool {
    if nesting_over_budget(old, source_may_contain_jsx(file)).is_some() {
        return false;
    }
    let old = old.to_string();
    parse_on_worker(file, new, move |file, new, allocator| {
        match (
            program(file, &old, allocator),
            program(file, new, allocator),
        ) {
            (Some(old), Some(new)) => old.content_eq(&new),
            _ => false,
        }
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
    // Looked for first: the eraser does not enter a namespace.
    let mut decorators = Decorators { found: false };
    decorators.visit_program(program);
    if decorators.found {
        return false;
    }
    Eraser { allocator }.visit_program(program);
    true
}

struct Decorators {
    found: bool,
}

impl<'a> Visit<'a> for Decorators {
    fn visit_decorator(&mut self, _: &Decorator<'a>) {
        self.found = true;
    }
}

struct Eraser<'a> {
    allocator: &'a Allocator,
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

    // `pife` only records that a function stood in parentheses.
    fn visit_arrow_function_expression(&mut self, it: &mut ArrowFunctionExpression<'a>) {
        it.pife = false;
        walk_mut::walk_arrow_function_expression(self, it);
    }

    fn visit_function(&mut self, it: &mut Function<'a>, flags: ScopeFlags) {
        it.pife = false;
        walk_mut::walk_function(self, it, flags);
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

    // Both emit code from what they hold, so their bodies stay as written.
    fn visit_ts_enum_declaration(&mut self, _: &mut TSEnumDeclaration<'a>) {}

    fn visit_ts_module_declaration(&mut self, _: &mut TSModuleDeclaration<'a>) {}
}
