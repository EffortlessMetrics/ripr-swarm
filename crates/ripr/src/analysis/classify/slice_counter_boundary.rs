//! Per-byte loop counters on immutable slice inputs (#5346, grid-bits-length-pinned).
//! When tests call the owner with literal slice or byte-string arguments whose
//! lengths become the counter after one increment per element, bracket the
//! changed boundary without treating repeat lengths as direct scalar inputs.

use super::activation::{ActivationWithBoundaryInput, comparison_operands, sort_value_facts};
use super::context::ProbeContext;
use super::owner_pin::{OwnerPinSyntax, targeted_free_call_reaches_owner};
use super::reach::relation_establishes_reach;
use super::slice_boundary::slice_argument_byte_length;
use crate::analysis::facts::{
    FunctionImplContext, FunctionSummary, OracleFact, RustIndex, TestSummary,
};
use crate::analysis::syntax::{owner_reference_count, parse_clean_source_file};
use crate::domain::{
    Confidence, Probe, ProbeFamily, StageEvidence, StageState, SymbolId, ValueContext,
};
use crate::value_origins::LocatedValueFact as ValueFact;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasLoopBody, HasName},
};
use std::path::PathBuf;

const MAX_ROWS: usize = 64;

pub(in crate::analysis) struct SliceCounterBoundary {
    owner: SymbolId,
    expression: String,
    predicate_line: usize,
    counter: String,
    rows: Vec<SliceCounterRow>,
}

struct SliceCounterRow {
    count: usize,
    /// The slice's elements, each normalized (`b'f'`, `0x66` and the byte of
    /// `b"f"` read alike); `None` when an element is not a literal.
    elements: Option<Vec<String>>,
    test_file: PathBuf,
    call_line: usize,
    call_text: String,
}

impl SliceCounterBoundary {
    fn valid_for(&self, probe: &Probe, owner: &FunctionSummary) -> bool {
        probe.family == ProbeFamily::Predicate
            && probe.owner.as_ref() == Some(&self.owner)
            && owner.id == self.owner
            && probe.location.line == self.predicate_line
            && probe.expression == self.expression
    }

    pub(in crate::analysis) fn infection(
        &self,
        probe: &Probe,
        owner: &FunctionSummary,
    ) -> Option<StageEvidence> {
        if !self.valid_for(probe, owner) {
            return None;
        }
        let mut outcomes = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            let ever_true = predicate_ever_true(&self.expression, &self.counter, row.count)?;
            outcomes.push((row.count, ever_true, row.elements.as_deref()));
        }
        adjacent_flip(&outcomes).then(|| {
            StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "Literal slice inputs at adjacent lengths flip the per-byte counter predicate",
            )
        })
    }

    pub(in crate::analysis) fn pairs(
        &self,
        probe: &Probe,
        owner: &FunctionSummary,
        tests: &[&TestSummary],
        index: &RustIndex,
        assertion_admitted: &dyn Fn(&TestSummary, &OracleFact) -> bool,
        owner_pinned: &dyn Fn(&TestSummary, &OracleFact) -> bool,
    ) -> bool {
        self.valid_for(probe, owner)
            && self.rows.iter().any(|row| {
                tests.iter().any(|test| {
                    test.file == row.test_file
                        && index.files().get(&test.file).is_some_and(|_| {
                            test.assertions.iter().any(|assertion| {
                                assertion_admitted(test, assertion)
                                    && (owner_pinned(test, assertion)
                                        || assertion.text.contains(&format!("{}(", owner.name)))
                                    && assertion.text.contains(row.call_text.as_str())
                            })
                        })
                })
            })
    }
}

pub(in crate::analysis) fn refine_slice_counter_boundary(
    context: &ProbeContext<'_>,
    syntax: &OwnerPinSyntax,
    gathered: &mut ActivationWithBoundaryInput,
) {
    let Some(boundary) = boundary(context, syntax) else {
        return;
    };
    gathered.unresolved_boundary = None;
    gathered.activation.missing_discriminators.retain(|fact| {
        !fact.value.contains(&boundary.counter) && !fact.reason.contains("boundary operand")
    });
    for row in &boundary.rows {
        gathered.activation.observed_values.push(ValueFact {
            file: Some(row.test_file.clone()),
            line: row.call_line,
            text: format!(
                "{} | slice input byte length {} maps to counter `{}` after one increment per element",
                row.call_text, row.count, boundary.counter
            ),
            value: format!("{} = {}", boundary.counter, row.count),
            context: ValueContext::FunctionArgument,
        });
    }
    sort_value_facts(&mut gathered.activation.observed_values);
    gathered.slice_counter_boundary = Some(boundary);
}

fn boundary(context: &ProbeContext<'_>, syntax: &OwnerPinSyntax) -> Option<SliceCounterBoundary> {
    let owner = context.owner_fn?;
    if context.probe.family != ProbeFamily::Predicate
        || context.probe.owner.as_ref() != Some(&owner.id)
        || !context.workspace_complete
        || context.helper_chain.is_some()
        || owner.impl_context != FunctionImplContext::Free
        || !owner.attrs.is_empty()
    {
        return None;
    }
    let (slice_param, counter, guard_value) =
        per_byte_counter_shape(owner, &context.probe.expression)?;
    let slice_position = immutable_slice_parameter(owner, &slice_param)?;
    let mut rows = Vec::new();
    let mut admitted_calls = 0usize;
    let mut rebinds = std::collections::HashMap::new();
    for (test, reason) in &context.related_tests {
        if !relation_establishes_reach(*reason, true) {
            continue;
        }
        if !targeted_free_call_reaches_owner(test, owner, None, context.index, syntax) {
            continue;
        }
        for call in test.body_calls().filter(|call| call.name == owner.name) {
            let arguments = super::activation::call_arguments(&call.text, &call.name)?;
            let argument = arguments.get(slice_position)?.trim();
            let length = slice_argument_byte_length(argument)?;
            if length == 0 {
                return None;
            }
            admitted_calls += 1;
            // The row counts only when its own `assert_eq!` agrees with the
            // counter model (#14372): see `row_agrees_with_counter_model`.
            if !row_agrees_with_counter_model(
                context,
                owner,
                test,
                &call.text,
                guard_value.as_deref(),
                predicate_ever_true(&context.probe.expression, &counter, length)?,
                &mut rebinds,
            ) {
                continue;
            }
            rows.push(SliceCounterRow {
                count: length,
                elements: slice_elements(argument),
                test_file: test.file.clone(),
                call_line: call.line,
                call_text: call.text.to_string(),
            });
            if rows.len() > MAX_ROWS {
                return None;
            }
        }
    }
    if rows.is_empty() {
        return None;
    }
    let mut reference_files = std::collections::HashSet::new();
    reference_files.insert(owner.file.clone());
    for row in &rows {
        reference_files.insert(row.test_file.clone());
    }
    let references = reference_files.iter().try_fold(0usize, |count, path| {
        let facts = context.index.files().get(path)?;
        count.checked_add(owner_reference_count(&facts.source, &owner.name)?)
    });
    if let (Some(references), Some(expected)) = (references, admitted_calls.checked_add(1))
        && references != expected
    {
        return None;
    }
    rows.sort_by(|left, right| (left.count, &left.elements).cmp(&(right.count, &right.elements)));
    rows.dedup_by(|left, right| left.count == right.count && left.elements == right.elements);
    Some(SliceCounterBoundary {
        owner: owner.id.clone(),
        expression: context.probe.expression.clone(),
        predicate_line: context.probe.location.line,
        counter,
        rows,
    })
}

/// Whether one literal-slice call row of the owner is evidence for the
/// per-byte counter model (#14372). The call's line must be an `assert_eq!`
/// whose other operand (the expected value) is read:
///
/// * it does not mention the owner, so the call is not compared with itself;
/// * a mentioned `Ok` or `Err` is the prelude's: neither the test's file nor
///   the owner's file declares, imports or glob-imports another of that name;
/// * a row whose counter reaches the predicate expects exactly the value the
///   guard returns, and any other row expects neither that value nor an
///   `Err(..)`. A row that fails earlier for another reason (a bad element
///   behind `?`, say) never reaches the counter's boundary, so both versions
///   of the predicate return the same thing for it.
///
/// A row that is not read this way is dropped, which can only withhold the
/// boundary credit.
fn row_agrees_with_counter_model(
    context: &ProbeContext<'_>,
    owner: &FunctionSummary,
    test: &TestSummary,
    call_line: &str,
    guard_value: Option<&str>,
    fires: bool,
    rebinds: &mut std::collections::HashMap<(PathBuf, &'static str), bool>,
) -> bool {
    let Some(expected) = asserted_expected(call_line, &owner.name) else {
        return false;
    };
    if mentions_word(&expected, &owner.name) {
        return false;
    }
    for constructor in ["Ok", "Err"] {
        if mentions_word(&expected, constructor)
            && [&test.file, &owner.file].iter().any(|path| {
                // Each file is parsed once per name and probe.
                *rebinds
                    .entry(((*path).clone(), constructor))
                    .or_insert_with(|| {
                        context
                            .index
                            .files()
                            .get(path)
                            .is_none_or(|facts| rebinds_name(&facts.source, constructor))
                    })
            })
        {
            return false;
        }
    }
    if !names_only_constants(&expected) {
        return false;
    }
    let expected = normalized_value(&expected);
    if fires {
        guard_value.is_some_and(|guard| normalized_value(guard) == expected)
    } else {
        non_firing_expected_reads_as_completion(&expected, guard_value)
    }
}

/// Whether a normalized expected value on a row below the counter limit can
/// only come from a loop that ran to completion. Any `Err` or `None` segment
/// refuses, so an alias spelling such as `MyResult::Err(..)` cannot pass a
/// masked early exit as a completed loop (#14372 review).
fn non_firing_expected_reads_as_completion(expected: &str, guard_value: Option<&str>) -> bool {
    !mentions_word(expected, "Err")
        && !mentions_word(expected, "None")
        && guard_value.is_none_or(|guard| normalized_value(guard) != expected)
}

/// The operand of the `assert_eq!` on `line` that does not call `owner`.
fn asserted_expected(line: &str, owner: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with("assert_eq!(") {
        return None;
    }
    let arguments = super::activation::call_arguments(trimmed, "assert_eq!")?;
    let [left, right, ..] = arguments.as_slice() else {
        return None;
    };
    let calls = |text: &str| text.contains(&format!("{owner}("));
    match (calls(left), calls(right)) {
        (true, false) => Some(right.clone()),
        (false, true) => Some(left.clone()),
        _ => None,
    }
}

/// Whether every identifier in an expected value names a constant the test
/// cannot have computed from the owner: a capitalised path segment (a type or
/// variant such as `Ok`, `ChunkError::TooLong`), any segment after `::`
/// (`u64::MAX`), a primitive type name, `true`, `false` or `as`. A
/// lower-case local, a function call or a free `SCREAMING` constant (which a
/// `const fn` owner could have computed) is refused.
fn names_only_constants(text: &str) -> bool {
    const PRIMITIVES: &[&str] = &[
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        "f32", "f64", "char", "bool",
    ];
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let chars: Vec<(usize, char)> = masked.char_indices().collect();
    let mut index = 0;
    while index < chars.len() {
        let (start, ch) = chars[index];
        if !(ch.is_alphabetic() || ch == '_') {
            // Skip a numeric literal with its suffix (`255u64`, `0xff`).
            if ch.is_ascii_digit() {
                while index < chars.len()
                    && (crate::analysis::is_name_letter(chars[index].1) || chars[index].1 == '_')
                {
                    index += 1;
                }
                continue;
            }
            index += 1;
            continue;
        }
        let mut end = index;
        while end < chars.len()
            && (crate::analysis::is_name_letter(chars[end].1) || chars[end].1 == '_')
        {
            end += 1;
        }
        let stop = chars.get(end).map_or(masked.len(), |(offset, _)| *offset);
        let word = &masked[start..stop];
        let after_path = masked[..start].trim_end().ends_with("::");
        let before_path = masked[stop..].trim_start().starts_with("::");
        let byte_literal =
            word == "b" && text.get(stop..).is_some_and(|rest| rest.starts_with('\''));
        let capitalised = word.starts_with(|ch: char| ch.is_uppercase());
        let free_screaming =
            word.len() > 1 && word.chars().all(|ch| !ch.is_lowercase()) && !before_path;
        let allowed = after_path
            || byte_literal
            || matches!(word, "true" | "false" | "as")
            || PRIMITIVES.contains(&word)
            || (capitalised && !free_screaming);
        if !allowed {
            return false;
        }
        index = end;
    }
    true
}

/// Whether `word` appears in `text` as a whole identifier.
fn mentions_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + word.len()..].chars().next();
        !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            && !after.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    })
}

/// A value's text without whitespace or a leading `crate::`, `self::` or
/// `super::` path, so `super::E::A` and `E::A` compare equal.
fn normalized_value(text: &str) -> String {
    let mut value = compact(text);
    // `Result::Err(..)`, `std::option::Option::None` and the like spell the
    // prelude variants: read them as `Err(..)` and `None` (#14372 review).
    for prefix in [
        "::std::result::Result::",
        "::core::result::Result::",
        "std::result::Result::",
        "core::result::Result::",
        "Result::",
        "::std::option::Option::",
        "::core::option::Option::",
        "std::option::Option::",
        "core::option::Option::",
        "Option::",
        "crate::",
        "super::",
        "self::",
    ] {
        value = remove_path_prefix(&value, prefix);
    }
    value
}

/// `text` with every `prefix` that starts at an identifier boundary removed,
/// so `Result::` is stripped from `Result::Err` but not from `MyResult::Err`.
fn remove_path_prefix(text: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(prefix) {
        let boundary = !rest[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':');
        out.push_str(&rest[..at]);
        if !boundary {
            out.push_str(prefix);
        }
        rest = &rest[at + prefix.len()..];
    }
    out.push_str(rest);
    out
}

/// Whether `source` may bind `name` to something other than the prelude's
/// `Result` variant: an item, variant, field-less binding or pattern of that
/// name, a `use` leaf or rename to it, or a glob of a path whose last segment
/// is capitalised (an enum's variants), other than `Result`'s own.
/// Unparseable source counts as rebinding.
fn rebinds_name(source: &str, name: &str) -> bool {
    let Some(parse) = parse_clean_source_file(source) else {
        return true;
    };
    let root = parse.tree().syntax().clone();
    root.descendants().any(|node| {
        if let Some(declared) = ast::Name::cast(node.clone()) {
            return declared.text() == name;
        }
        let Some(tree) = ast::UseTree::cast(node) else {
            return false;
        };
        let last = tree
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|segment| segment.text().to_string());
        if tree.star_token().is_some() {
            return last.is_some_and(|segment| {
                segment != "Result" && segment.starts_with(|ch: char| ch.is_ascii_uppercase())
            });
        }
        tree.use_tree_list().is_none() && last.as_deref() == Some(name)
    })
}

/// The per-byte counter loop's slice parameter, its counter, and the value
/// the changed guard returns (`None` when its branch is not `return value`).
fn per_byte_counter_shape(
    owner: &FunctionSummary,
    expression: &str,
) -> Option<(String, String, Option<String>)> {
    let parse = parse_clean_source_file(&owner.body)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    if function.async_token().is_some() || function.attrs().next().is_some() {
        return None;
    }
    let (left, right) = comparison_operands(expression)?;
    let counter = if is_simple_identifier(&left) && !is_simple_identifier(&right) {
        left
    } else if is_simple_identifier(&right) && !is_simple_identifier(&left) {
        right
    } else {
        return None;
    };
    let body = function.body()?;
    let statements = body.stmt_list()?.statements().collect::<Vec<_>>();
    // Exactly one binding of the counter name among the top-level lets, and it
    // is `let mut <counter> = 0;`. An uninitialised or otherwise-initialised
    // counter, or a second binding of the name, fails closed. Other locals do
    // not matter here.
    let mut counter_bindings = 0usize;
    for statement in &statements {
        let ast::Stmt::LetStmt(binding) = statement else {
            continue;
        };
        if binding.attrs().next().is_some() || binding.let_else().is_some() {
            return None;
        }
        let ast::Pat::IdentPat(local) = binding.pat()? else {
            continue;
        };
        if local.name()?.text() != counter.as_str() {
            continue;
        }
        let zero_init = binding
            .initializer()
            .is_some_and(|init| compact(&init.syntax().text().to_string()) == "0");
        if local.mut_token().is_none() || !zero_init {
            return None;
        }
        counter_bindings += 1;
    }
    if counter_bindings != 1 {
        return None;
    }
    let function_node = function.syntax();
    // The counter is bound once: a shadowing `let`, a closure or loop pattern
    // naming it would make the increment count something else.
    let bindings = function_node
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| {
            pattern
                .name()
                .is_some_and(|name| name.text() == counter.as_str())
        })
        .count();
    if bindings != 1 {
        return None;
    }
    // Exactly one loop in the function: the per-byte `for` over the slice.
    let loops = function_node
        .descendants()
        .filter(|node| {
            ast::ForExpr::can_cast(node.kind())
                || ast::WhileExpr::can_cast(node.kind())
                || ast::LoopExpr::can_cast(node.kind())
        })
        .count();
    if loops != 1 {
        return None;
    }
    let mut loop_statements = statements.iter().filter_map(|statement| match statement {
        ast::Stmt::ExprStmt(expr_stmt) => match expr_stmt.expr()? {
            ast::Expr::ForExpr(for_loop) => Some(for_loop),
            _ => None,
        },
        _ => None,
    });
    let for_loop = loop_statements.next()?;
    if loop_statements.next().is_some() {
        return None;
    }
    let pat = compact(&for_loop.pat()?.syntax().text().to_string());
    if pat != "_" && pat != "b" && pat != "&b" {
        return None;
    }
    let ast::Expr::PathExpr(path) = for_loop.iterable()? else {
        return None;
    };
    let slice = path.path()?.syntax().text().to_string();
    let loop_body = for_loop.loop_body()?;
    let loop_node = loop_body.syntax();
    // A `break` or `continue` can skip the increment or the predicate, so the
    // loop body's length no longer follows the slice's.
    if loop_node.descendants().any(|node| {
        ast::BreakExpr::can_cast(node.kind()) || ast::ContinueExpr::can_cast(node.kind())
    }) {
        return None;
    }
    // The counter is never borrowed mutably (it could change out of sight).
    if function_node
        .descendants()
        .filter_map(ast::RefExpr::cast)
        .any(|reference| {
            reference.mut_token().is_some()
                && reference
                    .expr()
                    .is_some_and(|inner| compact(&inner.syntax().text().to_string()) == counter)
        })
    {
        return None;
    }
    // Exactly one assignment to the counter in the whole function, and it is
    // the body's top-level `counter += 1;`, which runs once per element:
    // no conditional increment, reset or second update.
    let assignments = function_node
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|expr| {
            matches!(expr.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                && expr
                    .lhs()
                    .is_some_and(|lhs| compact(&lhs.syntax().text().to_string()) == counter)
        })
        .collect::<Vec<_>>();
    let [assignment] = assignments.as_slice() else {
        return None;
    };
    let items = loop_items(&loop_body);
    let increment_text = format!("{counter}+=1");
    let increment_at = items.iter().position(|item| {
        top_level_expr(item).is_some_and(|expr| {
            expr.syntax() == assignment.syntax()
                && compact(&expr.syntax().text().to_string()) == increment_text
        })
    })?;
    // The predicate is a top-level `if` after the increment, so it sees the
    // counter at 1..=n, and nothing before it can leave the loop early.
    let predicate = compact(expression);
    let (predicate_at, guard) =
        items
            .iter()
            .enumerate()
            .skip(increment_at + 1)
            .find_map(|(position, item)| match top_level_expr(item)? {
                ast::Expr::IfExpr(if_expr) => {
                    (compact(&if_expr.condition()?.syntax().text().to_string()) == predicate)
                        .then_some((position, if_expr))
                }
                _ => None,
            })?;
    let guard_value = guard_returned_value(&guard);
    let exits_early = items.iter().take(predicate_at).any(|item| {
        item.descendants().any(|node| {
            ast::ReturnExpr::can_cast(node.kind()) || ast::TryExpr::can_cast(node.kind())
        })
    });
    if exits_early {
        return None;
    }
    // Statements outside the loop (before it, or after it) must not leave the
    // function early either: an early `return` or `?` there means the loop and
    // its counter need not run for the literal inputs. A fallible step inside
    // the loop after the predicate stays accepted: it only matters for element
    // values that the test's own paired assertion on the call result pins.
    let statement_exits = statements.iter().any(|statement| {
        !statement
            .syntax()
            .text_range()
            .contains_range(for_loop.syntax().text_range())
            && statement.syntax().descendants().any(|node| {
                ast::ReturnExpr::can_cast(node.kind()) || ast::TryExpr::can_cast(node.kind())
            })
    });
    if statement_exits {
        return None;
    }
    Some((slice, counter, guard_value))
}

/// The value a guard `if` returns: its then-branch is exactly `return value;`
/// (or `return value` as the tail) and it has no `else`.
fn guard_returned_value(guard: &ast::IfExpr) -> Option<String> {
    if guard.else_branch().is_some() {
        return None;
    }
    let list = guard.then_branch()?.stmt_list()?;
    let mut statements = list.statements();
    let returned = match (statements.next(), statements.next(), list.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(statement)), None, None) => statement.expr()?,
        (None, None, Some(tail)) => tail,
        _ => return None,
    };
    let ast::Expr::ReturnExpr(returned) = returned else {
        return None;
    };
    Some(returned.expr()?.syntax().text().to_string())
}

/// The loop body's top-level statements and tail expression, in order.
fn loop_items(body: &ast::BlockExpr) -> Vec<ra_ap_syntax::SyntaxNode> {
    let Some(list) = body.stmt_list() else {
        return Vec::new();
    };
    let mut items = list
        .statements()
        .map(|statement| statement.syntax().clone())
        .collect::<Vec<_>>();
    if let Some(tail) = list.tail_expr() {
        items.push(tail.syntax().clone());
    }
    items
}

/// The expression a top-level item is, as a statement or the tail.
fn top_level_expr(item: &ra_ap_syntax::SyntaxNode) -> Option<ast::Expr> {
    match ast::ExprStmt::cast(item.clone()) {
        Some(statement) => statement.expr(),
        None => ast::Expr::cast(item.clone()),
    }
}

fn immutable_slice_parameter(owner: &FunctionSummary, name: &str) -> Option<usize> {
    let parse = parse_clean_source_file(&owner.body)?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let params = function.param_list()?;
    if params.self_param().is_some() {
        return None;
    }
    params.params().enumerate().find_map(|(position, param)| {
        let ast::Pat::IdentPat(pattern) = param.pat()? else {
            return None;
        };
        if pattern.name()?.text() != name
            || pattern.mut_token().is_some()
            || pattern.ref_token().is_some()
        {
            return None;
        }
        let ast::Type::RefType(reference) = param.ty()? else {
            return None;
        };
        (reference.mut_token().is_none() && matches!(reference.ty(), Some(ast::Type::SliceType(_))))
            .then_some(position)
    })
}

fn is_simple_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

fn evaluates_predicate(expression: &str, counter: &str, value: usize) -> Option<bool> {
    let (left, right) = comparison_operands(expression)?;
    let substitute = |operand: &str| -> Option<usize> {
        if operand == counter {
            Some(value)
        } else {
            operand.parse().ok()
        }
    };
    let left = substitute(&left)?;
    let right = substitute(&right)?;
    if expression.contains("<=") {
        return Some(left <= right);
    }
    if expression.contains(">=") {
        return Some(left >= right);
    }
    if expression.contains("==") {
        return Some(left == right);
    }
    if expression.contains("!=") {
        return Some(left != right);
    }
    if expression.contains('<') {
        return Some(left < right);
    }
    if expression.contains('>') {
        return Some(left > right);
    }
    None
}

/// Whether two rows with adjacent lengths `k` and `k + 1` flip the predicate
/// from never-true to true. Non-adjacent lengths straddling the predicate do not
/// pin the boundary: neither could tell `64 < count` from `64 <= count`.
///
/// The longer row's first `k` elements must be the shorter row's (#14372).
/// The shorter row's asserted value shows its loop ran all `k` iterations
/// without leaving early, so the longer row, starting from the same elements
/// and state, reaches iteration `k + 1`, where the predicate is the first
/// thing that can leave. Without that, an element that leaves early through
/// `?` (a `None`, or an error equal to the guard's) could stand in for the
/// guard's value.
fn adjacent_flip(outcomes: &[(usize, bool, Option<&[String]>)]) -> bool {
    outcomes.iter().any(|(low, low_true, low_elements)| {
        !low_true
            && outcomes.iter().any(|(high, high_true, high_elements)| {
                *high == low.saturating_add(1)
                    && *high_true
                    && matches!(
                        (low_elements, high_elements),
                        (Some(low), Some(high)) if high.starts_with(low)
                    )
            })
    })
}

/// The elements of a literal slice argument (`&[b'f'; 16]`, `&[1, 2]`,
/// `b"ff"`), each normalized to its numeric value where it is a byte, char
/// or integer literal, else its compact text. `None` for anything else.
fn slice_elements(argument: &str) -> Option<Vec<String>> {
    if argument.len() > 4096 {
        return None;
    }
    let parse = parse_clean_source_file(&format!("fn input() {{ let value = {argument}; }}"))?;
    let binding = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?;
    let element = |expr: &ast::Expr| -> Option<String> {
        let ast::Expr::Literal(literal) = expr else {
            return Some(compact(&expr.syntax().text().to_string()));
        };
        Some(match literal.kind() {
            ast::LiteralKind::Byte(byte) => byte.value().ok()?.to_string(),
            ast::LiteralKind::Char(ch) => u32::from(ch.value().ok()?).to_string(),
            ast::LiteralKind::IntNumber(number) => number.value().ok()?.to_string(),
            _ => compact(&literal.syntax().text().to_string()),
        })
    };
    match binding.initializer()? {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::ByteString(text) => {
                Some(text.value().ok()?.iter().map(u8::to_string).collect())
            }
            _ => None,
        },
        ast::Expr::RefExpr(reference) => {
            let ast::Expr::ArrayExpr(array) = reference.expr()? else {
                return None;
            };
            let exprs: Vec<_> = array.exprs().collect();
            if array.semicolon_token().is_some() {
                let [value, repeat] = exprs.as_slice() else {
                    return None;
                };
                let ast::Expr::Literal(repeat) = repeat else {
                    return None;
                };
                let ast::LiteralKind::IntNumber(number) = repeat.kind() else {
                    return None;
                };
                let repeat = usize::try_from(number.value().ok()?).ok()?;
                if repeat > 256 {
                    return None;
                }
                Some(vec![element(value)?; repeat])
            } else {
                exprs.iter().map(element).collect()
            }
        }
        _ => None,
    }
}

/// Whether the predicate is true for any counter value the loop reaches on a
/// slice of `length` elements: the increment precedes the predicate, so the
/// counter takes `1..=length`, not only its final value.
fn predicate_ever_true(expression: &str, counter: &str, length: usize) -> Option<bool> {
    let mut seen_true = false;
    for value in 1..=length {
        seen_true |= evaluates_predicate(expression, counter, value)?;
    }
    Some(seen_true)
}

#[cfg(test)]
mod tests;
