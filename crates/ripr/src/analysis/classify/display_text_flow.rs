//! #5334: a test that pins the whole text of a value reaches the
//! `Display::fmt` that writes it.
//!
//! `assert_eq!(parse("").unwrap_err().to_string(), "empty input")` names
//! neither `fmt` nor the error's type, so no name-based relation finds it. This
//! module reads one closed shape:
//!
//! - the owner is `impl Display for T { fn fmt }` whose body only selects, by
//!   `match` and `if`, one `write!(f, "..", ..)` or `f.write_str("..")`, or
//!   the literal that a tail writer prints from a `let`. Any other branch may
//!   write anything;
//! - the test formats, whole, either the `Err` value of a call that runs a
//!   workspace function returning `Result<_, T>` (a free one declared beside
//!   that `impl`, or one that [`raised`] follows by name), or a `T` that it
//!   builds or that a function returns ([`built`]);
//! - the asserted text can be written by the changed line and by no other
//!   writer of the new `fmt`, and by no writer at all of the old `fmt` (or the
//!   other way round, for a test that still expects the old text).
//!
//! The text itself then shows which writer ran, so nothing about the test's
//! input is read but the variant it spells: the assertion cannot hold with both
//! texts. Whether the test
//! gets that far (a panic or a failing `?` before the assertion) is not read, as
//! for any other pin. Anything else yields `None`, and the finding keeps its
//! ordinary reading.

mod before;
mod built;
pub(in crate::analysis::classify) mod names;
pub(in crate::analysis::classify) mod raised;

use self::before::Before;
use self::built::Built;
use self::names::Builds;
use self::raised::Raised;
use super::gap_admission::is_ignored;
use super::owner_pin::{
    OwnerPinSyntax, declaring_file_rebinds, file_aliases_type, file_renames_to, globs_outside_std,
    targeted_free_call_reaches_owner, type_declared_in_workspace, whole_word_offsets,
};
use super::related_tests::is_display_fmt_owner;
use super::reveal::assertion_comparison_operands;
use crate::analysis::diff::{ChangedFile, ModuleDeclarations, OwnerChanges, verified_base_owner};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, OracleFact, TestSummary};
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use crate::analysis::syntax::{macro_binding_candidates, parse_clean_source_file};
use crate::domain::{OracleKind, OracleStrength, Probe, ProbeFamily};
use ra_ap_syntax::ast::{HasArgList, HasGenericParams, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, AstToken, SyntaxNode, ast};

/// The assertion that tells the old and the new text apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct DisplayTextFlow {
    pub test: String,
    pub file: std::path::PathBuf,
    pub line: usize,
    pub assertion: String,
    /// The function whose error the test formats, or the value as spelled.
    pub producer: String,
    /// Whether the test formats the value itself, not a call's error.
    pub built: bool,
    /// The type the changed `fmt` belongs to.
    pub type_name: String,
    /// The whole text the test expects.
    pub text: String,
    /// The changed line's new text can be the expected text; otherwise only
    /// the replaced text can.
    pub expects_new: bool,
}

/// What the tests that format the changed type say about the changed text.
pub(in crate::analysis) struct DisplayTextReading<'a> {
    /// The flow of the first test in `tests`.
    pub flow: Option<DisplayTextFlow>,
    /// The tests whose assertion pins the text the changed line writes.
    pub tests: Vec<&'a TestSummary>,
    /// The tests that only pin a value whose name gave another type before the
    /// diff (#22321). They may have passed on the whole old version, so a match
    /// on the type's name must not credit them either.
    pub renamed: Vec<&'a TestSummary>,
}

/// Read every test that pins the text the changed line writes.
pub(in crate::analysis) fn evaluate_display_text_flow<'a>(
    probe: &Probe,
    owner: &FunctionSummary,
    changes: &OwnerChanges<'_>,
    index: &'a RustIndex,
    syntax: &OwnerPinSyntax,
    modules: &ModuleDeclarations,
    workspace_complete: bool,
) -> Option<DisplayTextReading<'a>> {
    let changed = changes.file;
    if !workspace_complete
        || !is_display_fmt_owner(owner)
        || probe.owner.as_ref() != Some(&owner.id)
        || !changed
            .added_lines
            .iter()
            .any(|added| added.line == probe.location.line && added.text.contains('"'))
    {
        return None;
    }
    let facts = find_file_facts(index, &owner.file)?;
    if facts.used_lexical_fallback || !attributes_keep_items(&facts.source) {
        return None;
    }
    let base = verified_base_owner(
        changes,
        &owner.file,
        modules,
        &owner.name,
        owner.start_line,
        owner.end_line,
    )?;
    // A `to_string` of the type that this diff removes answered the old pin.
    if changed
        .removed_lines
        .iter()
        .any(|line| line.text.contains("fn to_string"))
    {
        return None;
    }
    let source = parse_clean_source_file(&facts.source)?;
    let file = source.tree();
    let (type_name, display) = impl_of_owner(&file, owner, &facts.source)?;
    let mut new = writers(&base.new_text, base.new_first_line, &type_name)?;
    let mut old = writers(&base.old_text, base.old_first_line, &type_name)?;
    // With one line put back, an arm whose pattern the diff changed may leave the
    // value to an arm below it.
    if !new
        .iter()
        .map(|writer| &writer.path)
        .eq(old.iter().map(|writer| &writer.path))
    {
        for writer in new.iter_mut().chain(&mut old) {
            writer.taken_before.clear();
        }
        // A line that ends inside a pattern joins the pattern below it.
        if old.iter().any(|writer| writer.path.contains('\n')) {
            for writer in new.iter_mut().chain(&mut old) {
                writer.takes = None;
            }
        }
    }
    let mut on_line = new.iter().filter(|writer| {
        writer
            .lines
            .as_ref()
            .is_some_and(|lines| lines.contains(&probe.location.line))
    });
    let (Some(edited), None) = (on_line.next(), on_line.next()) else {
        return None;
    };
    if !edited.text_is_changed_on(probe.location.line, changed, &old) {
        return None;
    }
    // A text shows which branch wrote it, not where a changed condition turns.
    if probe.family == ProbeFamily::Predicate
        && !old
            .iter()
            .any(|writer| writer.path == edited.path && writer.arguments == edited.arguments)
    {
        return None;
    }

    if macro_binding_candidates(&file).may_bind("write") {
        return None;
    }
    let scope = display.syntax().parent()?;
    let producers = if base.cfg_gated {
        Vec::new()
    } else {
        producers(&type_name, &scope, owner, index)
    };
    // These read the whole workspace, so only once a text matches.
    let workspace_admits = std::cell::OnceCell::new();
    let result_is_standard = std::cell::OnceCell::new();
    let old_sources = modules.old_sources()?;
    let mut before = Before::new(
        Builds::before(old_sources),
        &owner.file,
        base.old_first_line..=base.old_first_line + base.old_text.matches('\n').count(),
    );
    let mut returns = std::collections::BTreeMap::new();
    let mut built_values = std::collections::BTreeMap::new();
    let mut builds = Builds::default();

    let replaced = old.iter().find(|writer| writer.path == edited.path);
    let mut found: Option<DisplayTextFlow> = None;
    let mut tests = Vec::new();
    let mut renamed = Vec::new();
    let mut renamed_values = std::collections::BTreeSet::new();
    let mut std_format = std::collections::BTreeMap::new();
    for test in index.tests() {
        if !(test.body.contains("_err")
            || test.body.contains(".err()")
            || edited.may_be_spelled_in(&test.body)
            || replaced.is_some_and(|replaced| replaced.may_be_spelled_in(&test.body)))
            || test.generated.is_some()
            || is_ignored(test)
            || !test.attrs.iter().all(|attr| plain_test_attribute(attr))
        {
            continue;
        }
        let Some(body) = TestBody::read(test) else {
            continue;
        };
        let mut renamed_pins = 0;
        for oracle in &test.assertions {
            let Some(PinnedText {
                value,
                text,
                by_format,
            }) = body.pinned_text(oracle)
            else {
                continue;
            };
            // A branch that takes only other variants than a built one cannot run.
            let variant = match &value {
                Value::Raised(_) => None,
                Value::Built(built) => {
                    if !edited.may_write(&text)
                        && !replaced.is_some_and(|replaced| replaced.may_write(&text))
                    {
                        continue;
                    }
                    let key = (&test.file, test.start_line, built.clone());
                    before.met_other_type = false;
                    let formatted = built_values.entry(key.clone()).or_insert_with(|| {
                        built.formats(test, &display, &owner.file, index, &mut builds, &mut before)
                    });
                    match formatted {
                        Some(formatted) => formatted.variant.clone(),
                        None => {
                            if before.met_other_type {
                                renamed_values.insert(key.clone());
                            }
                            renamed_pins += usize::from(renamed_values.contains(&key));
                            continue;
                        }
                    }
                }
            };
            let may_write = |writer: &Writer| {
                variant
                    .as_ref()
                    .is_none_or(|variant| writer.may_take(variant))
                    && writer.may_write(&text)
            };
            let writes_alone = |writer: &Writer, all: &[Writer]| {
                may_write(writer) && all.iter().filter(|other| may_write(other)).count() == 1
            };
            let expects_new = if writes_alone(edited, &new) && !old.iter().any(may_write) {
                true
            } else if !new.iter().any(may_write)
                && replaced.is_some_and(|replaced| writes_alone(replaced, &old))
            {
                false
            } else {
                continue;
            };
            if !*workspace_admits.get_or_init(|| {
                !workspace_defines_write(index) && to_string_is_display(&type_name, index)
            }) {
                return None;
            }
            let reaches = match &value {
                Value::Built(_) => true,
                Value::Raised(raised) => {
                    raised.call().is_some_and(|(name, qualifier)| {
                        producers
                            .iter()
                            .find(|function| function.name == name)
                            .is_some_and(|function| {
                                *result_is_standard.get_or_init(|| {
                                    result_is_standard_beside(&scope, &facts.source, index, syntax)
                                }) && targeted_free_call_reaches_owner(
                                    test,
                                    function,
                                    qualifier.as_deref(),
                                    index,
                                    syntax,
                                )
                            })
                    }) || *returns
                        .entry((&test.file, test.start_line, raised.clone()))
                        .or_insert_with(|| {
                            raised.returns(
                                test,
                                &display,
                                &owner.file,
                                index,
                                &mut builds,
                                &mut before,
                            )
                        })
                }
            };
            if !reaches
                || !syntax.admits_tier_return_assertion(test, oracle, index)
                // Reads the whole test file, so it comes last.
                || (by_format
                    && !*std_format
                        .entry(test.file.as_path())
                        .or_insert_with(|| format_is_std(&test.file, index)))
            {
                continue;
            }
            tests.push(test);
            if found.is_none() {
                found = Some(DisplayTextFlow {
                    test: test.name.clone(),
                    file: test.file.clone(),
                    line: test.start_line,
                    assertion: oracle.text.clone(),
                    producer: value.spelled(),
                    built: matches!(value, Value::Built(_)),
                    type_name: type_name.clone(),
                    text,
                    expects_new,
                });
            }
            break;
        }
        if renamed_pins > 0 && renamed_pins == test.assertions.len() {
            renamed.push(test);
        }
    }
    Some(DisplayTextReading {
        flow: found,
        tests,
        renamed,
    })
}

/// Whether no attribute of `source` can rewrite an item: a proc macro could
/// return other text. A `cfg_attr` counts when all it adds is inert, such as
/// `#[cfg_attr(docsrs, doc(cfg(feature = "std")))]`.
fn attributes_keep_items(source: &str) -> bool {
    super::attributes_inert(source)
        || parse_clean_source_file(source).is_some_and(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::Attr::cast)
                .all(|attr| names::is_inert(&attr))
        })
}

/// Whether `Result<_, _>` in the item list of the `impl` is the standard one.
fn result_is_standard_beside(
    scope: &SyntaxNode,
    source: &str,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    // A macro in the item list, or in a module that the list globs, could
    // declare the module's own `Result`.
    let macro_items = scope.children().any(|item| {
        ast::MacroCall::can_cast(item.kind())
            || (ast::Use::can_cast(item.kind()) && globs_outside_std(&item.text().to_string()))
    });
    !declaring_file_rebinds(source, "Result", false, index)
        && !type_declared_in_workspace("Result", index)
        && !(macro_items && syntax.macro_may_declare("Result", index))
}

/// One `write!(f, "..", ..)` or `f.write_str("..")` the body may end in, or a
/// branch that is neither and may write anything.
#[derive(Debug, PartialEq, Eq)]
struct Writer {
    /// The variants of the type that the outermost arm takes, when the body is a
    /// `match` on `self` and the arm's pattern names nothing else.
    takes: Option<Vec<String>>,
    /// The variants that an earlier arm of that `match` always takes; empty when
    /// the diff changes which value comes to which branch.
    taken_before: Vec<String>,
    /// The patterns and conditions that select it.
    path: String,
    /// The fixed text around the placeholders, in order.
    fixed: Vec<String>,
    /// The literal's own part of it, without the text a tail prints around it.
    own: Vec<String>,
    /// The values of its placeholders, as spelled.
    arguments: String,
    /// The lines of the text literal; `None` for a branch that is not read.
    lines: Option<std::ops::RangeInclusive<usize>>,
    /// The lines of the tail's format literal around a selected text.
    around: Option<std::ops::RangeInclusive<usize>>,
}

impl Writer {
    /// Whether some value of the placeholders makes this writer's text
    /// `text`. A placeholder may write anything.
    fn may_write(&self, text: &str) -> bool {
        let [first, rest @ ..] = self.fixed.as_slice() else {
            return true;
        };
        let Some(mut remaining) = text.strip_prefix(first.as_str()) else {
            return false;
        };
        let Some((last, middle)) = rest.split_last() else {
            return remaining.is_empty();
        };
        for part in middle {
            let Some(at) = remaining.find(part.as_str()) else {
                return false;
            };
            remaining = &remaining[at + part.len()..];
        }
        remaining.ends_with(last.as_str())
    }

    /// Whether `line` is the one changed line this writer's text comes from. If
    /// another line changed the text too, or only the text a tail prints around
    /// an unchanged literal did, a test of the text says nothing about this line.
    fn text_is_changed_on(&self, line: usize, changed: &ChangedFile, old: &[Writer]) -> bool {
        let Some(lines) = &self.lines else {
            return false;
        };
        let elsewhere = changed.added_lines.iter().any(|added| {
            added.line != line
                && (lines.contains(&added.line)
                    || self
                        .around
                        .as_ref()
                        .is_some_and(|around| around.contains(&added.line)))
        });
        // A line taken out of a longer literal leaves no added line.
        let height = |lines: &std::ops::RangeInclusive<usize>| lines.end() - lines.start();
        let removed = height(lines) > 0
            && !old.iter().any(|writer| {
                writer.path == self.path && writer.lines.as_ref().map(height) == Some(height(lines))
            })
            || self
                .around
                .as_ref()
                .is_some_and(|around| around.end() > around.start());
        !elsewhere && !removed && old.iter().all(|writer| writer.own != self.own)
    }

    /// Whether a value of `variant` may come to this branch. A name that is no
    /// variant of the type may be a constant of any value.
    fn may_take(&self, variant: &Variant) -> bool {
        !self.taken_before.contains(&variant.name)
            && self.takes.as_ref().is_none_or(|takes| {
                takes.contains(&variant.name)
                    || !takes.iter().all(|name| variant.declared.contains(name))
            })
    }

    /// Whether a test with this body may spell a text of this branch in one
    /// literal. A text with an escape is not looked for.
    fn may_be_spelled_in(&self, test: &str) -> bool {
        self.fixed
            .iter()
            .max_by_key(|part| part.len())
            .is_none_or(|part| {
                test.contains(part.as_str())
                    || part
                        .contains(|c: char| c.is_control() || !c.is_ascii() || "\"\\".contains(c))
            })
    }
}

/// The variant a test spells, and all that its type declares in every build.
#[derive(Clone)]
struct Variant {
    name: String,
    declared: Vec<String>,
}

/// Every writer the `fmt` item can end in, or `None` when its body holds
/// anything but `match`, `if` and one writer in each branch.
fn writers(item: &str, first_line: usize, type_name: &str) -> Option<Vec<Writer>> {
    // A method's `self` parameter needs an `impl` around it to parse cleanly.
    let wrapped = format!("impl T {{ {item}\n}}");
    let shift = "impl T { ".len();
    let parse = parse_clean_source_file(&wrapped)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.generic_param_list().is_some() {
        return None;
    }
    let mut params = function.param_list()?.params();
    let (Some(formatter), None) = (params.next(), params.next()) else {
        return None;
    };
    let ast::Pat::IdentPat(formatter) = formatter.pat()? else {
        return None;
    };
    let formatter = formatter.name()?.text().to_string();
    let body = function.body()?;
    // A gated arm may not be in the build.
    if body
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    // An arm that binds the formatter's name writes somewhere else.
    if body
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|pattern| pattern.name().is_some_and(|name| name.text() == formatter))
    {
        return None;
    }
    let reader = WriterReader {
        formatter: &formatter,
        source: &wrapped,
        shift,
        first_line,
        type_name,
    };
    let mut found = Vec::new();
    reader.expression(&ast::Expr::BlockExpr(body), &Branch::default(), &mut found)?;
    Some(found)
}

struct WriterReader<'a> {
    formatter: &'a str,
    source: &'a str,
    shift: usize,
    first_line: usize,
    type_name: &'a str,
}

/// What selects one end of the body.
#[derive(Clone, Default)]
struct Branch {
    /// The patterns and conditions, as spelled.
    path: String,
    /// See [`Writer::takes`].
    takes: Option<Vec<String>>,
    /// See [`Writer::taken_before`].
    taken_before: Vec<String>,
}

impl Branch {
    fn on(&self, selector: &str) -> Self {
        Self {
            path: format!("{}|{selector}", self.path),
            ..self.clone()
        }
    }
}

impl WriterReader<'_> {
    fn expression(&self, expr: &ast::Expr, on: &Branch, found: &mut Vec<Writer>) -> Option<()> {
        self.select(expr, on, &mut |leaf, on| {
            let mut read = Vec::new();
            if self.leaf(leaf, on, &mut read).is_some() {
                found.append(&mut read);
            } else {
                found.push(Writer {
                    takes: on.takes.clone(),
                    taken_before: on.taken_before.clone(),
                    path: on.path.clone(),
                    fixed: vec![String::new(); 2],
                    own: vec![String::new(); 2],
                    arguments: String::new(),
                    lines: None,
                    around: None,
                });
            }
            Some(())
        })
    }

    /// The writers one end of the body holds, when this reader knows them.
    fn leaf(&self, leaf: &ast::Expr, on: &Branch, found: &mut Vec<Writer>) -> Option<()> {
        match leaf {
            // A block that ends in more than a branch or a writer.
            ast::Expr::BlockExpr(block) => {
                let list = block.stmt_list()?;
                let mut statements = list.statements();
                let (Some(ast::Stmt::LetStmt(text)), None) = (statements.next(), statements.next())
                else {
                    return None;
                };
                self.selected_text(&text, &list.tail_expr()?, on, found)
            }
            ast::Expr::MacroExpr(call) => {
                let (literal, arguments) = self.write_arguments(call)?;
                let fixed = fixed_text(&literal.value().ok()?)?;
                found.push(Writer {
                    takes: on.takes.clone(),
                    taken_before: on.taken_before.clone(),
                    path: on.path.clone(),
                    own: fixed.clone(),
                    fixed,
                    arguments,
                    lines: Some(self.lines_of(literal.syntax())?),
                    around: None,
                });
                Some(())
            }
            ast::Expr::MethodCallExpr(call) => {
                let mut arguments = self.write_str_arguments(call)?;
                let (Some(text), None) = (arguments.next(), arguments.next()) else {
                    return None;
                };
                self.literals(&text, on, found)
            }
            _ => None,
        }
    }

    /// Visit every expression that `expr` may end in, with the patterns and
    /// conditions that select it.
    fn select(
        &self,
        expr: &ast::Expr,
        on: &Branch,
        leaf: &mut dyn FnMut(&ast::Expr, &Branch) -> Option<()>,
    ) -> Option<()> {
        match expr {
            ast::Expr::BlockExpr(block) => {
                if block.modifier().is_some() || block.label().is_some() {
                    return None;
                }
                let list = block.stmt_list()?;
                if list.statements().next().is_some() {
                    return leaf(expr, on);
                }
                self.select(&list.tail_expr()?, on, leaf)
            }
            ast::Expr::MatchExpr(selected) => {
                let value = selected.expr()?;
                self.writes_nothing(value.syntax())?;
                let value = value.syntax().text().to_string();
                let on_self = on.path.is_empty() && matches!(value.as_str(), "self" | "*self");
                let mut taken_before = Vec::new();
                for arm in selected.match_arm_list()?.arms() {
                    let pattern = arm.pat()?;
                    let mut selector = format!("{value} is {}", pattern.syntax().text());
                    if let Some(guard) = arm.guard() {
                        self.writes_nothing(guard.syntax())?;
                        selector.push_str(&guard.syntax().text().to_string());
                    }
                    let mut on = on.on(&selector);
                    if on_self {
                        on.takes = variants_taken(&pattern, self.type_name);
                        on.taken_before = taken_before.clone();
                        if arm.guard().is_none() && takes_any_payload(&pattern) {
                            taken_before.extend(on.takes.iter().flatten().cloned());
                        }
                    }
                    self.select(&arm.expr()?, &on, leaf)?;
                }
                Some(())
            }
            ast::Expr::IfExpr(branch) => {
                let condition = branch.condition()?;
                self.writes_nothing(condition.syntax())?;
                let selector = condition.syntax().text().to_string();
                self.select(
                    &ast::Expr::BlockExpr(branch.then_branch()?),
                    &on.on(&format!("if {selector}")),
                    leaf,
                )?;
                let other = match branch.else_branch()? {
                    ast::ElseBranch::Block(block) => ast::Expr::BlockExpr(block),
                    ast::ElseBranch::IfExpr(nested) => ast::Expr::IfExpr(nested),
                };
                self.select(&other, &on.on(&format!("else {selector}")), leaf)
            }
            leaf_expr => leaf(leaf_expr, on),
        }
    }

    /// `let text = match self { .. => "..", };` and a tail that writes `text`
    /// once: each literal is a writer of its own line.
    fn selected_text(
        &self,
        binding: &ast::LetStmt,
        tail: &ast::Expr,
        on: &Branch,
        found: &mut Vec<Writer>,
    ) -> Option<()> {
        let ast::Pat::IdentPat(name) = binding.pat()? else {
            return None;
        };
        if name.mut_token().is_some()
            || name.ref_token().is_some()
            || name.at_token().is_some()
            || binding.let_else().is_some()
        {
            return None;
        }
        let name = name.name()?.text().to_string();
        let (before, after, around) = match tail {
            ast::Expr::MethodCallExpr(call) => {
                let mut arguments = self.write_str_arguments(call)?;
                let (Some(text), None) = (arguments.next(), arguments.next()) else {
                    return None;
                };
                (text.syntax().text() == name.as_str()).then(Default::default)?
            }
            ast::Expr::MacroExpr(call) => {
                let (literal, arguments) = self.write_arguments(call)?;
                let format = literal.value().ok()?;
                let hole = if arguments.is_empty() {
                    format!("{{{name}}}")
                } else if arguments.trim_end_matches(',') == name {
                    "{}".to_string()
                } else {
                    return None;
                };
                let (before, after) = format.split_once(&hole)?;
                let whole = |part: &str| match fixed_text(part)?.as_slice() {
                    [text] => Some(text.clone()),
                    _ => None,
                };
                let around = self.lines_of(literal.syntax())?;
                (whole(before)?, whole(after)?, Some(around))
            }
            _ => return None,
        };
        let mut texts = Vec::new();
        self.literals(&binding.initializer()?, on, &mut texts)?;
        for mut writer in texts {
            let [text] = writer.fixed.as_mut_slice() else {
                return None;
            };
            *text = format!("{before}{text}{after}");
            writer.around = around.clone();
            found.push(writer);
        }
        Some(())
    }

    /// The string literals a `match` or `if` of plain literals selects from.
    fn literals(&self, expr: &ast::Expr, on: &Branch, found: &mut Vec<Writer>) -> Option<()> {
        self.select(expr, on, &mut |leaf, on| {
            let ast::Expr::Literal(text) = leaf else {
                return None;
            };
            let ast::LiteralKind::String(literal) = text.kind() else {
                return None;
            };
            let fixed = vec![literal.value().ok()?.into_owned()];
            found.push(Writer {
                takes: on.takes.clone(),
                taken_before: on.taken_before.clone(),
                path: on.path.clone(),
                own: fixed.clone(),
                fixed,
                arguments: String::new(),
                lines: Some(self.lines_of(literal.syntax())?),
                around: None,
            });
            Some(())
        })
    }

    fn write_str_arguments(
        &self,
        call: &ast::MethodCallExpr,
    ) -> Option<ast::AstChildren<ast::Expr>> {
        (call.receiver()?.syntax().text() == self.formatter
            // `pad` writes the text alone when the value is formatted without a width.
            && ["write_str", "pad"].contains(&call.name_ref()?.text().to_string().as_str()))
        .then(|| call.arg_list().map(|list| list.args()))?
    }

    /// The format literal of `write!(f, "..", ..)` and its other arguments.
    fn write_arguments(&self, call: &ast::MacroExpr) -> Option<(ast::String, String)> {
        let call = call.macro_call()?;
        if call.path()?.syntax().text() != "write" {
            return None;
        }
        let tree = call.token_tree()?;
        tree.l_paren_token()?;
        let mut tokens = tree
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .skip(1);
        if tokens.next()?.text() != self.formatter || tokens.next()?.text() != "," {
            return None;
        }
        let literal = ast::String::cast(tokens.next()?)?;
        let next = tokens.next()?;
        if !matches!(next.text(), "," | ")") {
            return None;
        }
        let mut arguments: String = tokens.map(|token| token.text().to_string()).collect();
        // The macro's own closing parenthesis.
        arguments.pop();
        Some((literal, arguments))
    }

    /// A selector that names the formatter could write before the branch.
    fn writes_nothing(&self, node: &SyntaxNode) -> Option<()> {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .all(|token| token.text() != self.formatter)
            .then_some(())
    }

    fn lines_of(
        &self,
        token: &ra_ap_syntax::SyntaxToken,
    ) -> Option<std::ops::RangeInclusive<usize>> {
        let start = usize::from(token.text_range().start());
        let before = self.source.get(self.shift..start)?;
        let first = self.first_line + before.matches('\n').count();
        Some(first..=first + token.text().matches('\n').count())
    }
}

/// The variants of `type_name` that `pattern` takes, when it names only variants
/// by their path. A bare name may bind any value.
fn variants_taken(pattern: &ast::Pat, type_name: &str) -> Option<Vec<String>> {
    let path = match pattern {
        ast::Pat::ParenPat(inner) => return variants_taken(&inner.pat()?, type_name),
        ast::Pat::RefPat(inner) => return variants_taken(&inner.pat()?, type_name),
        ast::Pat::OrPat(alternatives) => {
            let mut taken = Vec::new();
            for alternative in alternatives.pats() {
                taken.extend(variants_taken(&alternative, type_name)?);
            }
            return Some(taken);
        }
        ast::Pat::PathPat(pattern) => pattern.path()?,
        ast::Pat::TupleStructPat(pattern) => pattern.path()?,
        ast::Pat::RecordPat(pattern) => pattern.path()?,
        _ => return None,
    };
    let owner = path.qualifier()?.as_single_name_ref()?.text().to_string();
    (owner == "Self" || owner == type_name)
        .then(|| Some(vec![names::plain(path.segment()?.name_ref()?.text())]))?
}

/// Whether `pattern` takes every value of the variants it names. A bare name may
/// be a constant or a variant that an import, a macro or another file provides;
/// one behind `ref` or `mut` can only bind.
fn takes_any_payload(pattern: &ast::Pat) -> bool {
    let binds = |field: ast::Pat| match field {
        ast::Pat::WildcardPat(_) | ast::Pat::RestPat(_) => true,
        ast::Pat::IdentPat(name) => {
            name.at_token().is_none() && (name.ref_token().is_some() || name.mut_token().is_some())
        }
        _ => false,
    };
    match pattern {
        ast::Pat::ParenPat(inner) => inner.pat().is_some_and(|inner| takes_any_payload(&inner)),
        ast::Pat::RefPat(inner) => inner.pat().is_some_and(|inner| takes_any_payload(&inner)),
        ast::Pat::OrPat(alternatives) => alternatives.pats().all(|inner| takes_any_payload(&inner)),
        ast::Pat::PathPat(_) => true,
        ast::Pat::TupleStructPat(tuple) => tuple.fields().all(binds),
        ast::Pat::RecordPat(record) => record
            .record_pat_field_list()
            .is_some_and(|list| list.fields().all(|field| field.pat().is_some_and(binds))),
        _ => false,
    }
}

/// The fixed text of a format string, split at its placeholders.
fn fixed_text(format: &str) -> Option<Vec<String>> {
    let mut fixed = vec![String::new()];
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' if chars.peek() == Some(&c) => {
                chars.next();
                fixed.last_mut()?.push(c);
            }
            '{' => {
                if !chars.by_ref().any(|c| c == '}') {
                    return None;
                }
                fixed.push(String::new());
            }
            '}' => return None,
            _ => fixed.last_mut()?.push(c),
        }
    }
    Some(fixed)
}

/// The self type `impl Display for T` spells as one bare name, and the `impl`.
pub(in crate::analysis::classify) fn impl_of_owner(
    file: &ast::SourceFile,
    owner: &FunctionSummary,
    source: &str,
) -> Option<(String, ast::Impl)> {
    let mut impls = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function.name().is_some_and(|name| {
                name.text() == owner.name
                    && line_at(source, name.syntax())
                        .is_some_and(|line| (owner.start_line..=owner.end_line).contains(&line))
            })
        })
        .filter_map(|function| function.syntax().ancestors().find_map(ast::Impl::cast));
    let (Some(item), None) = (impls.next(), impls.next()) else {
        return None;
    };
    if item.generic_param_list().is_some() || item.where_clause().is_some() {
        return None;
    }
    let ast::Type::PathType(path) = item.self_ty()? else {
        return None;
    };
    let name = path.syntax().text().to_string();
    let bare = path.path()?.as_single_name_ref()?.text() == name.as_str();
    bare.then_some((name, item))
}

fn line_at(source: &str, node: &SyntaxNode) -> Option<usize> {
    let start = usize::from(node.text_range().start());
    Some(source.get(..start)?.matches('\n').count() + 1)
}

/// Whether `.to_string()` on a `T` and a `Display` impl of it mean the
/// standard ones: no `to_string` of the type or of a trait can win the call,
/// and no workspace trait is named `Display`.
fn to_string_is_display(error_type: &str, index: &RustIndex) -> bool {
    let mut indexed = 0;
    for function in index.functions().iter() {
        if function.name == "to_string" {
            indexed += 1;
            if super::related_tests::owner_trait_name(&function.id.0).is_some()
                || !function.id.0.contains("::impl ")
                || super::impl_self_type_name(&function.id.0)
                    .is_none_or(|name| name == error_type || !names_its_own_type(&name, index))
            {
                return false;
            }
        }
    }
    // The one on the type may name it differently than the `Display` impl does.
    if indexed > 0 && !names_its_own_type(error_type, index) {
        return false;
    }
    let mut declared = 0;
    for facts in index.files().values() {
        if facts.source.contains("trait Display") {
            return false;
        }
        if !facts.source.contains("to_string") {
            continue;
        }
        let masked = mask_comments_and_strings(&facts.source);
        for at in whole_word_offsets(&masked, "to_string") {
            let before = masked[..at].trim_end();
            if before.ends_with("fn") {
                declared += 1;
            } else if !before.ends_with(['.', ':']) {
                // The bare name handed to a macro may become a method.
                return false;
            }
        }
    }
    // A declaration the index does not hold is a macro's.
    declared == indexed
}

/// Whether every item named `name` is a type of its own, not another name of
/// one (`type Failure = Error;`, `use super::Error as Failure;`).
fn names_its_own_type(name: &str, index: &RustIndex) -> bool {
    type_declared_in_workspace(name, index)
        && !index.files().values().any(|facts| {
            facts.source.contains(name)
                && ((file_aliases_type(&facts.source, name)
                    && file_aliases_type(&without_associated_types(&facts.source, name), name))
                    || file_renames_to(&facts.source, name))
        })
}

/// `source` without its associated types `name` (`type Error = ..;` in an
/// `impl`), which no bare name reaches.
fn without_associated_types(source: &str, name: &str) -> String {
    let mut rest = source.to_string();
    let Some(file) = parse_clean_source_file(source) else {
        return rest;
    };
    let mut associated: Vec<_> = file
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::AssocItemList::cast)
        .flat_map(|list| list.assoc_items())
        .filter(|item| {
            matches!(item, ast::AssocItem::TypeAlias(alias)
                if alias.name().is_some_and(|own| own.text() == name))
        })
        .map(|item| std::ops::Range::<usize>::from(item.syntax().text_range()))
        .collect();
    // One may hold another, in a block of its type; the outer list comes first.
    associated.sort_by_key(|range| range.start);
    let mut end = 0;
    associated.retain(|range| {
        let outermost = range.start >= end;
        if outermost {
            end = range.end;
        }
        outermost
    });
    for range in associated.into_iter().rev() {
        rest.replace_range(range, "");
    }
    rest
}

/// A `macro_rules! write` in a file that declares the owner's module is in
/// scope there without an import.
fn workspace_defines_write(index: &RustIndex) -> bool {
    index.files().values().any(|facts| {
        facts.source.contains("macro_rules") && {
            let masked = mask_comments_and_strings(&facts.source);
            whole_word_offsets(&masked, "macro_rules")
                .into_iter()
                .any(|at| {
                    masked[at + "macro_rules".len()..]
                        .trim_start()
                        .strip_prefix('!')
                        .and_then(|rest| rest.trim_start().strip_prefix("write"))
                        .is_some_and(|rest| {
                            !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                        })
                })
        }
    })
}

/// The free functions declared in `scope` that return `Result<_, T>`. The
/// `impl` header and their signatures are in one module, so they name one `T`.
fn producers<'i>(
    error_type: &str,
    scope: &SyntaxNode,
    owner: &FunctionSummary,
    index: &'i RustIndex,
) -> Vec<&'i FunctionSummary> {
    let names: Vec<String> = scope
        .children()
        .filter_map(ast::Fn::cast)
        .filter(|function| returns_error(function, error_type, scope))
        .filter_map(|function| Some(function.name()?.text().to_string()))
        .collect();
    index
        .functions()
        .iter()
        .filter(|function| {
            function.file == owner.file
                && names.contains(&function.name)
                && matches!(
                    function.impl_context,
                    crate::analysis::facts::FunctionImplContext::Free
                )
        })
        .collect()
}

fn returns_error(function: &ast::Fn, error_type: &str, scope: &SyntaxNode) -> bool {
    if function.async_token().is_some() {
        return false;
    }
    let Some(returned) = function.ret_type().and_then(|ty| ty.ty()) else {
        return false;
    };
    let shadows = |name: &str| {
        function.generic_param_list().is_some_and(|list| {
            list.syntax()
                .descendants()
                .filter_map(ast::Name::cast)
                .any(|param| param.text() == name)
        })
    };
    if shadows(error_type) || shadows("Result") {
        return false;
    }
    if is_result_of(&returned, error_type) {
        return true;
    }
    // `pub type HammingResult = Result<usize, StrSimError>;` beside them.
    let alias = returned.syntax().text().to_string();
    let mut declared = scope
        .children()
        .filter_map(ast::TypeAlias::cast)
        .filter(|item| {
            item.name()
                .is_some_and(|name| name.text() == alias.as_str())
        });
    let (Some(declared), None) = (declared.next(), declared.next()) else {
        return false;
    };
    !shadows(&alias)
        && declared.generic_param_list().is_none()
        && declared
            .ty()
            .is_some_and(|ty| is_result_of(&ty, error_type))
}

/// `Result<_, T>` or `std::result::Result<_, T>`, with `T` spelled bare.
fn is_result_of(ty: &ast::Type, error_type: &str) -> bool {
    let ast::Type::PathType(returned) = ty else {
        return false;
    };
    let Some(path) = returned.path().filter(|path| {
        path.qualifier().is_none_or(|root| {
            matches!(
                root.syntax().text().to_string().as_str(),
                "std::result" | "core::result"
            )
        })
    }) else {
        return false;
    };
    let Some(segment) = path.segment() else {
        return false;
    };
    if segment
        .name_ref()
        .is_none_or(|name| name.text() != "Result")
    {
        return false;
    }
    let Some(arguments) = segment
        .syntax()
        .children()
        .find_map(ast::GenericArgList::cast)
    else {
        return false;
    };
    let mut arguments = arguments.generic_args();
    let (Some(_), Some(error), None) = (arguments.next(), arguments.next(), arguments.next())
    else {
        return false;
    };
    error.syntax().text() == error_type
}

/// `#[test]` and attributes that change nothing about the run.
pub(in crate::analysis::classify) fn plain_test_attribute(attr: &str) -> bool {
    let attr = attr.trim();
    attr == "#[test]" || attr.starts_with("#[allow(") || attr.starts_with("#[doc")
}

/// What `assert_eq!(<value>.to_string(), "text")` pins.
struct PinnedText {
    value: Value,
    /// The whole expected text.
    text: String,
    /// The value is printed by a `format!` whose binding is not read yet.
    by_format: bool,
}

/// The value a test formats.
enum Value {
    /// The error of a call.
    Raised(Raised),
    /// One the test builds, or that a call returns.
    Built(Built),
}

impl Value {
    fn spelled(&self) -> String {
        match self {
            Self::Raised(raised) => raised.spelled(),
            Self::Built(built) => built.spelled(),
        }
    }
}

/// The top-level statements of one test.
pub(in crate::analysis::classify) struct TestBody {
    function: ast::Fn,
    /// How often each macro call is a statement of the body, without spaces;
    /// empty when an attribute gates the body.
    calls: std::cell::OnceCell<std::collections::BTreeMap<String, usize>>,
}

impl TestBody {
    pub(in crate::analysis::classify) fn read(test: &TestSummary) -> Option<Self> {
        let parse = parse_clean_source_file(&test.body)?;
        let mut functions = parse.tree().items().filter_map(|item| match item {
            ast::Item::Fn(function) => Some(function),
            _ => None,
        });
        let function = functions.next()?;
        // A `return` could leave a passing test before the assertion.
        if functions.next().is_some()
            || function
                .syntax()
                .descendants()
                .any(|node| ast::ReturnExpr::can_cast(node.kind()))
        {
            return None;
        }
        Some(Self {
            function,
            calls: std::cell::OnceCell::new(),
        })
    }

    /// Read `assert_eq!(<value>.to_string(), "text")`.
    fn pinned_text(&self, oracle: &OracleFact) -> Option<PinnedText> {
        if !matches!(
            oracle.kind,
            OracleKind::ExactValue | OracleKind::WholeObjectEquality
        ) || oracle.strength != OracleStrength::Strong
            || !oracle.text.trim_start().starts_with("assert_eq!")
            || !self.runs_at_top_level(oracle)
        {
            return None;
        }
        let [left, right] = assertion_comparison_operands(&oracle.text)?;
        let (formatted, text) = match (expected_text(left), expected_text(right)) {
            (None, Some(text)) => (left, text),
            (Some(text), None) => (right, text),
            _ => return None,
        };
        let mut formatted = parse_expression(formatted)?;
        if let Some(name) = bare_name(&formatted) {
            formatted = self.sole_binding(&name, false)?;
        }
        let value = formatted_value(&formatted)?;
        // Any other value put in a `mut` binding has the same type.
        let bound = bare_name(&value).and_then(|name| {
            let fixed = self.sole_let(&name, false);
            let settled = fixed.is_some();
            let binding = fixed.or_else(|| self.sole_let(&name, true))?;
            Some((binding.initializer()?, binding.ty(), settled))
        });
        let (value, annotation, settled) = bound.unwrap_or((value, None, true));
        let value = match error_call(&value) {
            Some(call) => Value::Raised(Raised::read(&call)?),
            None => Value::Built(Built::read(&value, annotation.as_ref(), settled)?),
        };
        Some(PinnedText {
            value,
            text,
            by_format: matches!(formatted, ast::Expr::MacroExpr(_)),
        })
    }

    /// The assertion is a statement of the test's own body, exactly once.
    pub(in crate::analysis::classify) fn runs_at_top_level(&self, oracle: &OracleFact) -> bool {
        let wanted = compact(oracle.text.trim().trim_end_matches(';'));
        self.calls
            .get_or_init(|| self.top_level_calls().unwrap_or_default())
            .get(&wanted)
            == Some(&1)
    }

    fn top_level_calls(&self) -> Option<std::collections::BTreeMap<String, usize>> {
        let list = self.function.body()?.stmt_list()?;
        // `#![cfg(..)]` at the top of the body gates the whole test.
        let gated = list
            .syntax()
            .children()
            .filter_map(ast::Attr::cast)
            .any(|attr| {
                let text = names::spelled(&attr);
                (text.starts_with("cfg(") && text != "cfg(test)") || !names::is_inert(&attr)
            });
        if gated {
            return None;
        }
        let mut calls = std::collections::BTreeMap::new();
        let statements = list.statements().filter_map(|statement| match statement {
            ast::Stmt::ExprStmt(statement) => statement.expr(),
            _ => None,
        });
        for expr in statements.chain(list.tail_expr()) {
            if let ast::Expr::MacroExpr(call) = expr {
                *calls
                    .entry(compact(&call.syntax().text().to_string()))
                    .or_insert(0) += 1;
            }
        }
        Some(calls)
    }

    /// The initializer of the test's only binding of `name`, a top-level
    /// `let`. Its type cannot change afterwards, whatever the test does with
    /// it; its value can only when it is `mut`.
    fn sole_binding(&self, name: &str, allow_mut: bool) -> Option<ast::Expr> {
        self.sole_let(name, allow_mut)?.initializer()
    }

    pub(in crate::analysis::classify) fn sole_let(
        &self,
        name: &str,
        allow_mut: bool,
    ) -> Option<ast::LetStmt> {
        let mut bindings = self
            .function
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
        let (Some(pattern), None) = (bindings.next(), bindings.next()) else {
            return None;
        };
        if pattern.ref_token().is_some()
            || pattern.at_token().is_some()
            || (pattern.mut_token().is_some() && !allow_mut)
        {
            return None;
        }
        // A macro that is given the name could bind it again.
        let rebound = self
            .function
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .any(|call| {
                !call
                    .path()
                    .is_some_and(|path| known_macro(&path.syntax().text().to_string()))
                    && call.token_tree().is_some_and(|tree| {
                        tree.syntax()
                            .descendants_with_tokens()
                            .filter_map(|element| element.into_token())
                            .any(|token| token.text() == name)
                    })
            });
        let binding = ast::LetStmt::cast(pattern.syntax().parent()?)?;
        let top_level = binding.syntax().parent().is_some_and(|list| {
            self.function
                .body()
                .and_then(|body| body.stmt_list())
                .is_some_and(|body| *body.syntax() == list)
        });
        // `let text: &str = &Name(..);` reads the value through a `Deref`.
        let coerced = binding
            .ty()
            .is_some_and(|ty| !matches!(ty, ast::Type::PathType(_)));
        if rebound || !top_level || coerced || binding.let_else().is_some() {
            return None;
        }
        Some(binding)
    }
}

pub(in crate::analysis::classify) fn bare_name(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    Some(path.path()?.as_single_name_ref()?.text().to_string())
}

fn known_macro(name: &str) -> bool {
    matches!(
        name,
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "dbg"
            | "eprintln"
            | "format"
            | "matches"
            | "panic"
            | "println"
            | "vec"
    )
}

fn compact(text: &str) -> String {
    text.split_whitespace().collect()
}

/// A plain string literal, or one made a `String`.
fn expected_text(operand: &str) -> Option<String> {
    let mut expr = parse_expression(operand)?;
    if let ast::Expr::MethodCallExpr(call) = &expr {
        if !matches!(
            call.name_ref()?.text().to_string().as_str(),
            "to_string" | "to_owned"
        ) || call.arg_list()?.args().next().is_some()
        {
            return None;
        }
        expr = call.receiver()?;
    }
    let ast::Expr::Literal(literal) = expr else {
        return None;
    };
    let ast::LiteralKind::String(text) = literal.kind() else {
        return None;
    };
    Some(text.value().ok()?.into_owned())
}

/// The value whose whole `Display` text the operand is: `v.to_string()`,
/// `format!("{}", v)` or `format!("{v}")`.
fn formatted_value(operand: &ast::Expr) -> Option<ast::Expr> {
    match operand {
        ast::Expr::MethodCallExpr(call) => {
            if call.name_ref()?.text() != "to_string"
                || call.arg_list()?.args().next().is_some()
                || call
                    .syntax()
                    .children()
                    .any(|node| ast::GenericArgList::can_cast(node.kind()))
            {
                return None;
            }
            call.receiver()
        }
        ast::Expr::MacroExpr(call) => {
            let call = call.macro_call()?;
            if call.path()?.syntax().text() != "format" {
                return None;
            }
            let arguments = call.token_tree()?.syntax().text().to_string();
            let inner = arguments.strip_prefix('(')?.strip_suffix(')')?;
            if let Some(value) = inner.trim_start().strip_prefix("\"{}\"") {
                let value = value.trim_start().strip_prefix(',')?.trim();
                return parse_expression(value.trim_end_matches(','));
            }
            let name = inner.trim().strip_prefix("\"{")?.strip_suffix("}\"")?;
            name.chars()
                .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
                .then(|| parse_expression(name))?
        }
        _ => None,
    }
}

/// Whether `format!` in the file is the standard macro.
fn format_is_std(file: &std::path::Path, index: &RustIndex) -> bool {
    find_file_facts(index, file)
        .and_then(|facts| {
            let source = parse_clean_source_file(&facts.source)?;
            parse_clean_source_file(&without_format_calls_in_known_macros(
                &facts.source,
                &source.tree(),
            ))
        })
        .is_some_and(|source| !macro_binding_candidates(&source.tree()).may_bind("format"))
}

/// `source` with the name of every `format!` call among the arguments of a
/// well-known macro blanked: `assert_eq!(format!("{v}"), "x")` binds no macro.
fn without_format_calls_in_known_macros(source: &str, file: &ast::SourceFile) -> String {
    let mut text = source.to_string();
    let calls = file
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            call.path()
                .is_some_and(|path| known_macro(&path.syntax().text().to_string()))
        });
    for tree in calls.filter_map(|call| call.token_tree()) {
        let tokens: Vec<_> = tree
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect();
        for pair in tokens.windows(2) {
            if let [name, bang] = pair
                && name.text() == "format"
                && bang.text() == "!"
            {
                text.replace_range(std::ops::Range::<usize>::from(name.text_range()), "______");
            }
        }
    }
    text
}

/// The expression whose `Err` value `expr` is: `f(..).unwrap_err()`,
/// `f(..).expect_err("..")`, `f(..).err().unwrap()`.
fn error_call(expr: &ast::Expr) -> Option<ast::Expr> {
    let ast::Expr::MethodCallExpr(outer) = expr else {
        return None;
    };
    let receiver = outer.receiver()?;
    match outer.name_ref()?.text().to_string().as_str() {
        "unwrap_err" | "expect_err" => Some(receiver),
        "unwrap" | "expect" => {
            let ast::Expr::MethodCallExpr(error) = receiver else {
                return None;
            };
            if error.name_ref()?.text() != "err" {
                return None;
            }
            error.receiver()
        }
        _ => None,
    }
}

pub(in crate::analysis::classify) fn parse_expression(text: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file(&format!("fn expression() {{ {text} }}"))?;
    let mut items = parse.tree().items();
    let (Some(ast::Item::Fn(function)), None) = (items.next(), items.next()) else {
        return None;
    };
    let list = function.body()?.stmt_list()?;
    if list.statements().next().is_some() {
        return None;
    }
    list.tail_expr()
}
