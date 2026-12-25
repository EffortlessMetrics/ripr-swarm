//! #14206: an assertion that calls the changed function but cannot observe
//! the call's value.
//!
//! A predicate probe takes the strong oracle from any exact assertion whose
//! line holds a call of the owner. That is right when the call's value
//! reaches the compared value (`assert_eq!(over(10), true)`,
//! `assert_eq!(!over(10), false)`, `assert_eq!(if over(10) { 1 } else { 2 },
//! 1)`), and wrong when the test discards or masks it first:
//! `assert_eq!(Some(over(10)).is_some(), true)` passes for either version of
//! `over`, and so do a tuple projection of another element, a block statement,
//! an argument a helper may ignore, and a lazy arm or closure that may never
//! run.
//!
//! A one-argument helper is read as forwarding its argument, except a helper
//! the test's own file declares once whose body never reads its parameter
//! (#17066: `fn ignore(v: bool) -> bool { let _ = v; true }`). A helper the
//! file does not declare, or one that reads its parameter and still answers
//! a constant (`fn f(v: bool) -> bool { v || true }`), keeps the forwarding
//! reading: a static limit, not a claim that the helper forwards.
//!
//! This module answers one question about one assertion: does the owner
//! call's value reach a compared operand? It reads the compared operands only
//! (never the message arguments) and follows a `let` the operand names when
//! the test body binds that name exactly once.
//!
//! The reading is fail-closed in one direction only. An assertion that names
//! no owner call is [`OwnerValueFlow::Absent`] and keeps today's reading: the
//! gate has nothing to say about a test that reaches the owner some other
//! way. An assertion that names one is credited only on a shape listed here;
//! every other shape is [`OwnerValueFlow::Masked`]. Static evidence only: a
//! `Reaches` reading says the syntax carries the value, not that the test
//! would fail.

use super::super::rust_index::{OracleFact, RustIndex, TestSummary};
use super::reveal::contains_as_whole_word;
use crate::analysis::extract::{assertion_oracle_text, mask_comments_and_strings};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, ast, ast::HasArgList, ast::HasAttrs, ast::HasGenericArgs, ast::HasName,
};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
};

/// How the owner call's value relates to an assertion's compared operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum OwnerValueFlow {
    /// No compared operand names an owner call, directly or through a
    /// single-binding `let`.
    Absent,
    /// An operand names an owner call, and no listed shape carries its value
    /// to the compared value.
    Masked,
    /// The owner call's value reaches a compared operand.
    Reaches,
}

/// Let chains longer than this are not followed.
const LET_DEPTH: usize = 4;

/// The longest tuple the standard library compares.
const TUPLE_EQUALITY_LIMIT: usize = 12;

/// Methods that take a test-built container's payload out, so the result is
/// the owner's value again.
const UNWRAPPING_METHODS: &[&str] = &[
    "unwrap",
    "expect",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_unchecked",
    "into_inner",
];

/// Methods that keep a test-built container's payload in the result.
const PAYLOAD_KEEPING_METHODS: &[&str] = &[
    "clone",
    "cloned",
    "copied",
    "to_vec",
    "to_owned",
    "iter",
    "into_iter",
    "as_ref",
    "as_slice",
    "as_deref",
    "collect",
    "rev",
    "first",
    "last",
    "get",
    "pop",
    "next",
];

/// Methods whose result depends on their argument (`a.eq(&over(10))`).
const ARGUMENT_COMPARING_METHODS: &[&str] = &[
    "eq",
    "ne",
    "cmp",
    "partial_cmp",
    "contains",
    "starts_with",
    "ends_with",
];

/// Assertion macros (the `claims` family) that check a variant and return
/// its payload.
const PAYLOAD_EXTRACTING_MACROS: &[&str] = &[
    "assert_ok",
    "assert_err",
    "assert_some",
    "assert_ready",
    "assert_ready_ok",
    "assert_ready_err",
];

/// #14562: methods that hand back the record they are called on (or the
/// record an `Option`/`Result` holds), so a later read of the changed field
/// still reads the owner's value.
const RECORD_KEEPING_METHODS: &[&str] = &[
    "clone",
    "to_owned",
    "as_ref",
    "as_mut",
    "as_deref",
    "borrow",
    "deref",
    "unwrap",
    "expect",
    "unwrap_or",
    "unwrap_or_default",
    "into_inner",
];

/// Free functions that hand their one argument on.
const FORWARDING_CALLEES: &[&str] = &["from", "black_box", "identity"];

/// Types whose `new` wraps its argument.
const WRAPPING_NEW_TYPES: &[&str] = &["Box", "Rc", "Arc", "Cell", "RefCell"];

/// Where the owner call's value stands in one expression.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sink {
    Absent,
    Masked,
    /// The expression's value is the owner's value or computed from it.
    Value,
    /// #14562: the owner's whole returned record, while the change sets one
    /// field of it (`Reader::kept_field`). Compared whole it reaches; a read
    /// of that field is the owner's value; any other read masks it.
    Record,
    /// The expression is a container the test built around the owner's value
    /// (tuple, array, variant payload). A shape-only read of it (`.len()`,
    /// `.is_some()`) says nothing about the payload.
    Payload,
}

/// The column just past a confirmed read when more text follows the
/// assertion on its line (a later write, usually). The diff reading pairs
/// boundaries with it too, so a same-line write no longer hides the read there.
/// Boundary pairing already accepts a byte-column cutoff for helper calls.
/// Reuse the owner-value proof before narrowing its ordinary assertion scan.
pub(super) fn initial_boolean_read_column(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &str,
) -> Option<usize> {
    let line = test
        .body
        .lines()
        .nth(assertion.line.checked_sub(test.start_line)?)?;
    let (_, tail) = line.split_once(';')?;
    if tail.trim().is_empty() || !line.contains("assert_eq") {
        return None;
    }
    // Byte columns are meaningful only in the original, unwrapped source.
    let tree = parse_clean_source_file_memoized(&test.body)?.tree();
    let call = super::builder_override::assertion_macro_at_line(
        &tree,
        &crate::analysis::syntax::ra::LineIndex::new(&test.body),
        test,
        assertion,
    )?;
    let end = usize::from(call.syntax().text_range().end());
    let start = usize::from(call.path()?.syntax().text_range().start());
    if test.body.get(start..end)?.contains('\n') {
        return None;
    }
    let column = test.body.get(..end)?.rsplit('\n').next()?.len();
    // A later statement is separated from this macro by its semicolon.
    if line
        .get(column..)?
        .trim_start()
        .strip_prefix(';')?
        .trim()
        .is_empty()
    {
        return None;
    }
    let args = macro_arguments(&call)?;
    let [left, right] = args.as_slice() else {
        return None;
    };
    let name = if matches!(right.as_str(), "true" | "false") {
        left
    } else {
        right
    };
    let mut bindings = tree.syntax().descendants().filter_map(ast::LetStmt::cast).filter(|binding| {
        matches!(binding.pat(), Some(ast::Pat::IdentPat(p)) if p.mut_token().is_some() && p.ref_token().is_none() && p.pat().is_none() && p.name().is_some_and(|n| n.text() == name.as_str()))
    });
    let (Some(binding), None) = (bindings.next(), bindings.next()) else {
        return None;
    };
    initial_boolean_at_call(test, owner, &call, &binding, name)?.then_some(column)
}

/// Decide whether the compared mutable local still holds this owner's direct result.
fn initial_boolean_at_call(
    test: &TestSummary,
    owner: &str,
    call: &ast::MacroCall,
    binding: &ast::LetStmt,
    name: &str,
) -> Option<bool> {
    let ast::Expr::CallExpr(initializer) = binding.initializer()? else {
        return None;
    };
    if initializer.expr()?.syntax().text() != owner
        || !initializer
            .arg_list()?
            .args()
            .all(|arg| matches!(arg, ast::Expr::Literal(_)))
        || binding.attrs().next().is_some()
        || test.generated.is_some()
        || super::reveal::test_is_should_panic(test)
    {
        return None;
    }
    let spelling = call.path()?.syntax().text().to_string();
    if !matches!(
        spelling.as_str(),
        "assert_eq"
            | "std::assert_eq"
            | "core::assert_eq"
            | "::std::assert_eq"
            | "::core::assert_eq"
    ) {
        return None;
    }
    let args = macro_arguments(call)?;
    let [left, right] = args.as_slice() else {
        return None;
    };
    if !((left == name && matches!(right.as_str(), "true" | "false"))
        || (right == name && matches!(left.as_str(), "true" | "false")))
    {
        return None;
    }

    let function = binding.syntax().ancestors().find_map(ast::Fn::cast)?;
    // A nested function or a method of a local impl may never be called.
    if function
        .syntax()
        .ancestors()
        .skip(1)
        .any(|node| ast::Fn::can_cast(node.kind()))
    {
        return Some(false);
    }
    let block = function.body()?.stmt_list()?;
    if binding.syntax().parent().as_ref() != Some(block.syntax())
        || call.syntax().text_range().start() < binding.syntax().text_range().end()
    {
        return None;
    }
    // A block item, including a use after the assertion, can shadow
    // the apparent callee throughout the block.
    if block
        .syntax()
        .children()
        .filter_map(ast::Item::cast)
        .any(|item| item.syntax() != call.syntax())
    {
        return Some(false);
    }
    // A statement macro anywhere in the block may expand to such an item
    // (`make!(over);`), so one that spells the owner's name refuses.
    if block
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|other| other.syntax() != call.syntax())
        .any(|other| {
            other.token_tree().is_some_and(|tree| {
                tree.syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .any(|token| token.text().trim_start_matches("r#") == owner)
            })
        })
    {
        return Some(false);
    }
    // A nested expression, loop or closure can execute its read later.
    // Require a statement directly in this test function.
    let mut node = call.syntax().clone();
    loop {
        // Attributes can remove an entire assertion. The parser attaches
        // them to the invocation or to the surrounding expression.
        if node
            .children()
            .any(|child| ast::Attr::can_cast(child.kind()))
        {
            return Some(false);
        }
        if node.parent().as_ref() == Some(block.syntax()) {
            break;
        }
        node = node.parent()?;
        if !ast::MacroExpr::can_cast(node.kind()) && !ast::ExprStmt::can_cast(node.kind()) {
            return None;
        }
    }
    for statement in block.statements() {
        if statement.syntax().text_range().start() >= node.text_range().start() {
            break;
        }
        if statement.syntax() == binding.syntax() {
            continue;
        }
        // A call or macro, even before the binding, can leave the test.
        // Only other literal locals can precede this read in our proof.
        let ast::Stmt::LetStmt(other) = statement else {
            return Some(false);
        };
        let Some(ast::Pat::IdentPat(pattern)) = other.pat() else {
            return Some(false);
        };
        if other.attrs().next().is_some()
            || other.let_else().is_some()
            || pattern.name()?.text().trim_start_matches("r#") == name.trim_start_matches("r#")
            || !matches!(other.initializer(), Some(ast::Expr::Literal(_)))
        {
            return Some(false);
        }
    }
    Some(true)
}

fn boolean_literal(mut expr: ast::Expr) -> Option<bool> {
    while let ast::Expr::ParenExpr(paren) = &expr {
        expr = paren.expr()?;
    }
    match expr {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::Bool(value) => Some(value),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `expr` is a built-in integer literal whose parsed value is zero,
/// ignoring surrounding parentheses. Radix prefixes, underscore separators
/// and integer suffixes are accepted; float literals (`0.0`), casts, negated
/// zeros and computed zeros are not.
///
/// Multiplication by such a literal is read as masking the other operand
/// (#17872). This is a conservative syntactic gate: the owner call still
/// executes, and panic or side-effect differences, overloaded `Mul` /
/// `PartialEq`, and an unsuffixed `0` inferred as a float (NaN / infinity
/// times zero) are not distinguished. Fail-open spellings (`let z = 0`,
/// `const Z: u32 = 0`, `0u32 as u32`, `-0i32`, `1u32 - 1`, `0.0`) keep their
/// existing reading.
fn zero_integer_literal(mut expr: ast::Expr) -> bool {
    while let ast::Expr::ParenExpr(paren) = &expr {
        let Some(inner) = paren.expr() else {
            return false;
        };
        expr = inner;
    }
    match expr {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::IntNumber(number) => number.value().is_ok_and(|value| value == 0),
            _ => false,
        },
        _ => false,
    }
}

impl Sink {
    fn reaches(self) -> bool {
        matches!(self, Self::Value | Self::Record | Self::Payload)
    }
}

/// The owner-value reading of `assertion` in `test`, for a call of the
/// function named `owner`.
///
/// #14562: `kept_field` names the one field of the record the owner returns
/// that the change sets (`big: n >= 10,`). The owner's value reaches
/// the compared operand only whole (`assert_eq!(opts(10), want)`) or through
/// that field (`opts(10).big`). A read of another field (`opts(10).retries`)
/// or a method of the record (`opts(10).summary()`) is `Masked`: it does not
/// carry the changed field. Methods that hand the record back
/// (`RECORD_KEEPING_METHODS`) keep it whole. Once the kept field is selected,
/// the rest of the operand is read as with no kept field.
pub(in crate::analysis) fn owner_field_value_flow(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &str,
    kept_field: Option<&str>,
    test_index: Option<&RustIndex>,
    helper_ignores_argument: &dyn Fn(&str) -> bool,
) -> OwnerValueFlow {
    field_value_flow(
        test,
        assertion,
        owner,
        kept_field,
        test_index,
        helper_ignores_argument,
        false,
    )
}

/// [`owner_field_value_flow`] read as a credit, not only a masking
/// downgrade: a followed binding must be immutable and never written through
/// (`let mut o = opts(10); o.big = true;` no longer holds the owner's value),
/// and the owner call must be the unqualified free call.
pub(in crate::analysis) fn owner_field_value_credit_flow(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &str,
    kept_field: Option<&str>,
    helper_ignores_argument: &dyn Fn(&str) -> bool,
) -> OwnerValueFlow {
    field_value_flow(
        test,
        assertion,
        owner,
        kept_field,
        None,
        helper_ignores_argument,
        true,
    )
}

fn field_value_flow(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &str,
    kept_field: Option<&str>,
    test_index: Option<&RustIndex>,
    helper_ignores_argument: &dyn Fn(&str) -> bool,
    credit: bool,
) -> OwnerValueFlow {
    if owner.is_empty() {
        return OwnerValueFlow::Absent;
    }
    let Some(operands) = assertion_oracle_text(&assertion.text) else {
        return OwnerValueFlow::Absent;
    };
    // The operand text is the assertion macro with its message arguments
    // dropped: `assert_eq!(a, b)`.
    let Some(ast::Expr::MacroExpr(invocation)) = parse_expression(&operands) else {
        return OwnerValueFlow::Absent;
    };
    let Some(operands) = invocation
        .macro_call()
        .and_then(|call| macro_arguments(&call))
    else {
        return OwnerValueFlow::Absent;
    };
    let reader = Reader {
        test,
        owner,
        kept_field,
        kept_tuple_index: None,
        credit,
        strict: false,
        test_index,
        // The early-read proof (#17059) lifts a masking downgrade; it is not a
        // credit.
        assertion: (!credit).then_some(assertion),
        helper_ignores_argument,
        owner_aliases: OnceCell::new(),
        carried: None,
    };
    let mut flow = OwnerValueFlow::Absent;
    for operand in &operands {
        match reader.text_sink(operand, 0) {
            Sink::Value | Sink::Record | Sink::Payload => return OwnerValueFlow::Reaches,
            Sink::Masked => flow = OwnerValueFlow::Masked,
            Sink::Absent => {}
        }
    }
    flow
}

/// #16006: whether `assertion_text` reads the owner's returned tuple through
/// any component other than `kept_index`, as [`owner_record_read_masked_anywhere`]
/// does for record fields (#14726).
pub(in crate::analysis) fn owner_tuple_component_read_masked_anywhere(
    test: &TestSummary,
    assertion_text: &str,
    owner: &str,
    kept_index: usize,
    helper_masks_kept_tuple_component: &dyn Fn(&str) -> bool,
) -> bool {
    if owner.is_empty() {
        return false;
    }
    let Some(operands) = assertion_oracle_text(assertion_text) else {
        return true;
    };
    let Some(ast::Expr::MacroExpr(invocation)) = parse_expression(&operands) else {
        return true;
    };
    let Some(operands) = invocation
        .macro_call()
        .and_then(|call| macro_arguments(&call))
    else {
        return true;
    };
    let reader = Reader {
        test,
        owner,
        kept_field: None,
        kept_tuple_index: Some(kept_index),
        credit: false,
        strict: true,
        test_index: None,
        assertion: None,
        helper_ignores_argument: helper_masks_kept_tuple_component,
        owner_aliases: OnceCell::new(),
        carried: None,
    };
    operands
        .iter()
        .any(|operand| match parse_expression(operand) {
            Some(parsed) => parsed
                .syntax()
                .descendants()
                .filter_map(ast::Expr::cast)
                .any(|expr| reader.sink(&expr, 0) == Sink::Masked),
            None => reader.mentions(operand),
        })
}

/// #14726: whether any part of `assertion_text`'s compared operands reads
/// the owner's returned record other than through `kept_field`, read as
/// [`owner_field_value_flow`] reads it but with a masked part masking the
/// whole operand and an unfollowed `let` local counting as masked. Same-test
/// boundary pairing for a predicate on that field refuses such an
/// assertion. Fail-closed: text the reader cannot parse masks when it names
/// the owner.
pub(in crate::analysis) fn owner_record_read_masked_anywhere(
    test: &TestSummary,
    assertion_text: &str,
    owner: &str,
    kept_field: &str,
) -> bool {
    if owner.is_empty() {
        return false;
    }
    let Some(operands) = assertion_oracle_text(assertion_text) else {
        return true;
    };
    let Some(ast::Expr::MacroExpr(invocation)) = parse_expression(&operands) else {
        return true;
    };
    let Some(operands) = invocation
        .macro_call()
        .and_then(|call| macro_arguments(&call))
    else {
        return true;
    };
    let reader = Reader {
        test,
        owner,
        kept_field: Some(kept_field),
        kept_tuple_index: None,
        credit: false,
        strict: true,
        test_index: None,
        assertion: None,
        helper_ignores_argument: &|_| false,
        owner_aliases: OnceCell::new(),
        carried: None,
    };
    // A sub-expression the operand's own reading never visits (a closure
    // argument, an `if` branch, a method argument of the owner's value:
    // `over(9).big.then(|| b.retries)`) can still read another field, so
    // every expression inside the operand is read too.
    operands
        .iter()
        .any(|operand| match parse_expression(operand) {
            Some(parsed) => parsed
                .syntax()
                .descendants()
                .filter_map(ast::Expr::cast)
                .any(|expr| reader.sink(&expr, 0) == Sink::Masked),
            None => reader.mentions(operand),
        })
}

/// #14701: whether `assertion_text` is a plain `assert!(owner(..).field)` or
/// `assert!(!owner(..).field)`, where `owner(..)` is the owner's whole
/// returned record read as [`owner_field_value_flow`] reads it with `field`
/// kept (directly, through a once-bound `let`, or through a method that hands
/// the record back). `assert!` takes a `bool`, so the assertion is
/// `assert_eq!(owner(..).field, true)` (or `false`) spelled another way.
/// A plain equality or inequality against a boolean literal reads the same
/// field, including when the literal is on the left.
pub(in crate::analysis) fn bool_field_assertion(
    test: &TestSummary,
    assertion_text: &str,
    owner: &str,
    field: &str,
) -> bool {
    let plain_assert = super::owner_pin::is_plain_macro(assertion_text, "assert");
    let comparison = ["assert_eq", "assert_ne"]
        .iter()
        .any(|name| super::owner_pin::is_plain_macro(assertion_text, name));
    if owner.is_empty() || !(plain_assert || comparison) {
        return false;
    }
    let Some(operands) = assertion_oracle_text(assertion_text) else {
        return false;
    };
    let Some(ast::Expr::MacroExpr(invocation)) = parse_expression(&operands) else {
        return false;
    };
    let Some(operands) = invocation
        .macro_call()
        .and_then(|call| macro_arguments(&call))
    else {
        return false;
    };
    let operand = match operands.as_slice() {
        [operand] if plain_assert => operand,
        [left, right] if comparison && matches!(right.trim(), "true" | "false") => left,
        [left, right] if comparison && matches!(left.trim(), "true" | "false") => right,
        _ => return false,
    };
    let Some(mut expr) = parse_expression(operand) else {
        return false;
    };
    let mut negations = 0;
    let expr = loop {
        expr = match expr {
            ast::Expr::ParenExpr(inner) => match inner.expr() {
                Some(inner) => inner,
                None => return false,
            },
            ast::Expr::PrefixExpr(prefix)
                if negations == 0 && prefix.op_kind() == Some(ast::UnaryOp::Not) =>
            {
                negations += 1;
                match prefix.expr() {
                    Some(inner) => inner,
                    None => return false,
                }
            }
            other => break other,
        };
    };
    let ast::Expr::FieldExpr(read) = expr else {
        return false;
    };
    // A nested `fn owner` or a local named `owner` (`let opts = |n| ..;`)
    // makes `owner(..)` in the test another function.
    if super::reveal::test_body_shadows_owner(test, owner) {
        return false;
    }
    if read
        .name_ref()
        .map(|name| name.text().to_string())
        .as_deref()
        != Some(field)
    {
        return false;
    }
    let reader = Reader {
        test,
        owner,
        kept_field: Some(field),
        kept_tuple_index: None,
        credit: true,
        strict: false,
        test_index: None,
        assertion: None,
        helper_ignores_argument: &|_| false,
        owner_aliases: OnceCell::new(),
        carried: None,
    };
    reader.inner(read.expr(), 0) == Sink::Record
}

/// #14701: whether a `use` in `source` (the file `test_file`) may bind the
/// bare name `owner` to a function other than the owner in `owner_file`.
///
/// A `self`- or `super`-rooted import (`use super::*;`, `use super::opts;`)
/// is admitted only in the owner's own file, and only when it names the
/// file's module itself: its `super` count equals the inline `mod` depth of
/// the `use` (`mod tests { use super::*; }`). In any other file the module
/// it names depends on where that file sits in the module tree, which this
/// reader cannot see, so it refuses. An explicit import of the name is
/// otherwise admitted only as a two-segment path from a root-module owner
/// (`crate::opts`, `demo::opts` for an owner in `src/lib.rs` or
/// `src/main.rs`); a rename to the name, an import from a deeper module, and
/// a glob below the crate root (`use crate::rival::*`) may bind another
/// function. Source that does not parse refuses.
pub(in crate::analysis) fn use_may_rebind_owner(
    source: &str,
    owner: &str,
    owner_file: &std::path::Path,
    owner_line: usize,
    test_file: &std::path::Path,
) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return true;
    };
    let root_owner = owner_file.ends_with("src/lib.rs") || owner_file.ends_with("src/main.rs");
    let same_file = owner_file == test_file;
    let tree = parse.tree();
    // `super::*` from the file's test module reaches the file-level items,
    // so the owner (the `fn` of its name spanning `owner_line`) must be one:
    // an owner in an inline module leaves a file-level namesake to be read.
    let line_of = |offset: usize| {
        source
            .get(..offset)
            .map_or(0, |head| head.matches('\n').count())
            + 1
    };
    let owner_at_file_level = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.name().is_some_and(|name| name.text() == owner))
        .any(|function| {
            let range = function.syntax().text_range();
            line_of(usize::from(range.start())) <= owner_line
                && owner_line <= line_of(usize::from(range.end()))
                && function
                    .syntax()
                    .ancestors()
                    .filter_map(ast::Module::cast)
                    .all(|module| module.item_list().is_none())
        });
    // A first segment the file itself binds (`use super::rival;`,
    // `mod rival`) is a local module, not the owner's crate.
    let locally_bound = |first: &str| {
        tree.syntax().descendants().any(|node| {
            ast::Module::cast(node.clone())
                .and_then(|module| module.name())
                .is_some_and(|name| name.text() == first)
                || ast::UseTree::cast(node).is_some_and(|tree| {
                    tree.use_tree_list().is_none()
                        && tree.star_token().is_none()
                        && tree
                            .rename()
                            .and_then(|rename| rename.name())
                            .map(|name| name.text().to_string())
                            .or_else(|| {
                                tree.path()
                                    .and_then(|path| path.segment())
                                    .map(|segment| segment.syntax().text().to_string())
                            })
                            .is_some_and(|bound| bound == first)
                })
        })
    };
    let segments = |tree: &ast::UseTree| -> Vec<String> {
        let mut segments = Vec::new();
        let mut node = Some(tree.clone());
        while let Some(current) = node {
            if let Some(path) = current.path() {
                let mut parts = path
                    .segments()
                    .map(|segment| segment.syntax().text().to_string())
                    .collect::<Vec<_>>();
                parts.extend(segments);
                segments = parts;
            }
            node = current
                .syntax()
                .parent()
                .and_then(ast::UseTreeList::cast)
                .and_then(|list| list.syntax().parent())
                .and_then(ast::UseTree::cast);
        }
        segments
    };
    tree.syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none())
        .any(|tree| {
            let path = segments(&tree);
            let glob = tree.star_token().is_some();
            let renamed = tree
                .rename()
                .and_then(|rename| rename.name())
                .map(|name| name.text().to_string());
            let bound = renamed
                .clone()
                .or_else(|| path.last().cloned())
                .unwrap_or_default();
            if !glob && bound != owner {
                return false;
            }
            if renamed.is_some() {
                return true;
            }
            let relative = path
                .first()
                .is_some_and(|first| first == "self" || first == "super");
            if relative {
                let supers = path.iter().take_while(|part| *part == "super").count();
                let selfs = path.iter().take_while(|part| *part == "self").count();
                let depth = tree
                    .syntax()
                    .ancestors()
                    .filter_map(ast::Module::cast)
                    .filter(|module| module.item_list().is_some())
                    .count();
                let names_file_module = match (selfs, supers) {
                    (1, 0) => depth == 0,
                    (0, supers) => supers == depth,
                    _ => false,
                };
                let rest = path.len() - supers - selfs;
                return !same_file
                    || !owner_at_file_level
                    || !names_file_module
                    || rest != usize::from(!glob);
            }
            if path
                .first()
                .is_some_and(|first| first != "crate" && locally_bound(first))
            {
                return true;
            }
            // A crate-root glob (`use crate::*;`, `use demo::*;`) reaches the
            // owner only when the owner is at the crate root.
            if glob {
                return path.len() > 1 || !root_owner;
            }
            !root_owner || path.len() != 2
        })
}

/// Whether the body assigns through local `name`: the left side of an
/// assignment (`=`, `+=`, ...) reads `name` at its base, through fields,
/// indexing, derefs or parentheses (`o.big = true`, `*o = x`, `o.v[0] += 1`).
fn assigns_through(root: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    root.descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|binary| matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. })))
        .any(|binary| {
            let mut place = binary.lhs();
            loop {
                place = match place {
                    Some(ast::Expr::FieldExpr(field)) => field.expr(),
                    Some(ast::Expr::IndexExpr(index)) => index.base(),
                    Some(ast::Expr::ParenExpr(inner)) => inner.expr(),
                    Some(ast::Expr::PrefixExpr(prefix)) => prefix.expr(),
                    Some(ast::Expr::PathExpr(path)) => {
                        break path
                            .path()
                            .filter(|path| path.qualifier().is_none())
                            .and_then(|path| path.segment())
                            .and_then(|segment| segment.name_ref())
                            .is_some_and(|bound| bound.text() == name);
                    }
                    // A place this walk cannot read may still write the
                    // local; refuse it.
                    Some(other) => break has_identifier(&other.syntax().text().to_string(), name),
                    None => break false,
                };
            }
        })
}

/// Whether the body takes a mutable borrow whose operand reads local `name`
/// (`&mut *o`, `& mut o.big`): the alias it creates can write the record
/// before the read without assigning through the name itself.
fn borrows_mutably(root: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    root.descendants()
        .filter_map(ast::RefExpr::cast)
        .filter(|borrow| borrow.mut_token().is_some())
        .any(|borrow| {
            borrow
                .expr()
                .is_some_and(|operand| has_identifier(&operand.syntax().text().to_string(), name))
        })
}

/// A `ref mut` binding also creates a write-capable alias. The borrowed
/// place is the initializer or scrutinee, not a RefExpr inside the pattern.
fn binds_mutable_reference(root: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    let reads_local = |expr: Option<ast::Expr>| {
        expr.is_some_and(|expr| has_identifier(&expr.syntax().text().to_string(), name))
    };
    let binds = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| {
            pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|binding| binding.ref_token().is_some() && binding.mut_token().is_some())
        })
    };
    root.descendants().any(|node| {
        if let Some(statement) = ast::LetStmt::cast(node.clone()) {
            return binds(statement.pat()) && reads_local(statement.initializer());
        }
        if let Some(condition) = ast::LetExpr::cast(node.clone()) {
            return binds(condition.pat()) && reads_local(condition.expr());
        }
        ast::MatchExpr::cast(node).is_some_and(|matched| {
            reads_local(matched.expr())
                && matched
                    .match_arm_list()
                    .is_some_and(|arms| arms.arms().any(|arm| binds(arm.pat())))
        })
    })
}

fn has_identifier(text: &str, name: &str) -> bool {
    mask_comments_and_strings(text)
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|part| part == name)
}

/// The comma-separated arguments of a macro call. The split points are read
/// from text with string, char and comment contents erased, so a comma or
/// bracket inside a literal cannot split an argument; the arguments
/// themselves keep their source text.
pub(super) fn macro_arguments(call: &ast::MacroCall) -> Option<Vec<String>> {
    let tokens = call.token_tree()?.syntax().text().to_string();
    let masked = mask_comments_and_strings(&tokens);
    // Masking preserves length, and the token tree keeps its one-byte
    // delimiters.
    let end = masked.len().checked_sub(1)?;
    if masked.len() != tokens.len() || end == 0 {
        return None;
    }
    // Arguments that parse as one tuple keep a turbofish whole
    // (`over::<T, U>(10)`), which a bracket count cannot see.
    if let Some(ast::Expr::TupleExpr(tuple)) =
        parse_expression(&format!("({},)", tokens.get(1..end)?))
    {
        return Some(
            tuple
                .fields()
                .map(|field| field.syntax().text().to_string().trim().to_string())
                .filter(|argument| !argument.is_empty())
                .collect(),
        );
    }
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut start = 1usize;
    for (offset, byte) in masked.bytes().enumerate().take(end).skip(1) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                arguments.push(tokens.get(start..offset)?.trim().to_string());
                start = offset + 1;
            }
            _ => {}
        }
    }
    arguments.push(tokens.get(start..end)?.trim().to_string());
    arguments.retain(|argument| !argument.is_empty());
    Some(arguments)
}

// Relative paths can pick up a module via an imported glob. Only a plain
// super glob in an inline module can be checked from this complete file.
fn std_path_is_unshadowed(source: &str, absolute: bool) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let file = parse.tree();
    let file = file.syntax();
    let named_std = |name: ast::Name| name.text().trim_start_matches("r#") == "std";
    let rebinds_std = |node: &ra_ap_syntax::SyntaxNode| {
        crate::analysis::syntax::use_rebinds_crate_name(node, "std")
    };
    let uncertain_glob = |tree: ast::UseTree| {
        tree.star_token().is_some()
            && !(tree
                .path()
                .is_some_and(|path| path.syntax().text() == "super")
                && tree.syntax().parent().is_some_and(|item| {
                    ast::Use::can_cast(item.kind())
                        && item
                            .parent()
                            .and_then(|list| list.parent())
                            .is_some_and(|module| ast::Module::can_cast(module.kind()))
                }))
    };
    // Keep even edition-2015 crate-root shadows outside the absolute-path
    // rule. Module-local imports cannot change the absolute root.
    if absolute {
        return file.children().all(|item| {
            if let Some(module) = ast::Module::cast(item.clone()) {
                return !module.name().is_some_and(named_std);
            }
            if let Some(extern_crate) = ast::ExternCrate::cast(item.clone()) {
                return !extern_crate
                    .rename()
                    .and_then(|rename| rename.name())
                    .is_some_and(named_std);
            }
            if ast::Use::can_cast(item.kind()) {
                return !rebinds_std(&item)
                    && !item
                        .descendants()
                        .filter_map(ast::UseTree::cast)
                        .any(uncertain_glob);
            }
            !ast::MacroCall::can_cast(item.kind())
        });
    }
    !rebinds_std(file)
        && !file
            .descendants()
            .filter_map(ast::Name::cast)
            .any(named_std)
        && !file
            .descendants()
            .filter_map(ast::UseTree::cast)
            .any(uncertain_glob)
        && !relative_std_can_be_shadowed_by_macro(file)
}

// Statement expansions can add a binding even when the AST contains no
// declaration for it. Permit only the comparison macros used by the reader
// when this file has no evidence of rebinding those prelude names.
fn relative_std_can_be_shadowed_by_macro(file: &ra_ap_syntax::SyntaxNode) -> bool {
    const ASSERTIONS: &[&str] = &["assert", "assert_eq", "assert_ne"];
    let can_rebind_assertion = file.descendants().any(|node| {
        if let Some(name) = ast::Name::cast(node.clone()) {
            return ASSERTIONS.contains(&name.text().trim_start_matches("r#"));
        }
        ast::Attr::cast(node).is_some_and(|attr| {
            contains_as_whole_word(&attr.syntax().text().to_string(), "macro_use")
        })
    }) || ASSERTIONS
        .iter()
        .any(|name| crate::analysis::syntax::use_rebinds_crate_name(file, name));
    file.descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| {
            crate::analysis::syntax::macro_call_is_statement(&call)
                && (can_rebind_assertion
                    || !call.path().is_some_and(|path| {
                        ASSERTIONS.contains(&path.syntax().text().to_string().as_str())
                    }))
        })
}

fn is_replace_temporary(mut value: ast::Expr) -> bool {
    while let ast::Expr::ParenExpr(paren) = &value {
        let Some(inner) = paren.expr() else {
            return false;
        };
        value = inner;
    }
    matches!(value, ast::Expr::CallExpr(_) | ast::Expr::Literal(_))
}

struct Reader<'a> {
    test: &'a TestSummary,
    owner: &'a str,
    /// #14562: the one field of the owner's returned record the change sets.
    kept_field: Option<&'a str>,
    /// #16006: the tuple component the changed predicate occupies.
    kept_tuple_index: Option<usize>,
    /// #14701: the reading grants credit, not only a masking downgrade, so
    /// the owner call must be the unqualified free call `owner(..)` (not
    /// `rival::owner(..)` or `x.owner(..)`, which may name another
    /// function) and a followed binding must be immutable (a `mut` local
    /// may be overwritten, `o.big = true`, before the read).
    credit: bool,
    /// #14726: a masked reading anywhere masks the whole operand, so one
    /// reaching part cannot hide a sibling-field read beside it
    /// (`(boundary.retries, opts("-v").verbose)`), and a local this module
    /// cannot follow to one `let` is not read as unrelated.
    strict: bool,
    test_index: Option<&'a RustIndex>,
    assertion: Option<&'a OracleFact>,
    /// #17066: whether a bare one-argument call of this name runs a helper
    /// that never reads its argument ([`helper_ignores_its_argument`]).
    helper_ignores_argument: &'a dyn Fn(&str) -> bool,
    owner_aliases: OnceCell<BTreeSet<String>>,
    /// #17712: the reading is a sink identity, so each owner call is resolved
    /// on its own ([`CarriedValue`]).
    carried: Option<&'a CarriedValue<'a>>,
}

/// #17712: one assertion read for sink identity (#12010): do the operands it
/// compares hold the value of a call that is resolved to the changed owner?
///
/// The masking readings above may follow a name alone, because a relation
/// already stands behind them. An identity cannot: a test that calls the owner
/// beside an assertion on another function relates to the owner, and only the
/// asserted operand says which call it reads. So every call of the owner's
/// name goes through `resolves` in the scope it is written in, a name is
/// followed to the `let` visible at its use, and anything this reader does
/// not list carries nothing.
pub(super) struct CarriedValue<'a> {
    pub(super) test: &'a TestSummary,
    pub(super) owner: &'a str,
    /// The one field of the returned record the change sets, when known.
    pub(super) kept_field: Option<&'a str>,
    /// The assertion's macro call in the parsed test body, or the test's call
    /// of the helper that asserts.
    pub(super) anchor: &'a ra_ap_syntax::SyntaxNode,
    /// Whether the owner's call resolves at a node: `(call, scope)`, where
    /// `scope` anchors a call parsed out of macro tokens.
    pub(super) resolves:
        &'a dyn Fn(ra_ap_syntax::SyntaxNode, Option<&ra_ap_syntax::SyntaxNode>) -> bool,
    /// Whether the test's file or the workspace may give a constructor or type
    /// of this name another meaning (`fn Some(..)`, `use i16 as u8;`).
    pub(super) rebinds: &'a dyn Fn(&str) -> bool,
    /// Whether the test's file computes a constant of this name with a call
    /// ([`file_computes_constant`]).
    pub(super) computes_constant: &'a dyn Fn(&str) -> bool,
    /// Whether a bare one-argument call of this name runs a helper that hands
    /// its argument on ([`helper_forwards_its_argument`]).
    pub(super) helper_forwards: &'a dyn Fn(&str) -> bool,
    /// Whether the edit changes an error the owner returns.
    pub(super) changes_an_error: bool,
    /// The method, `parse` or `into`, whose one call in the body runs the
    /// owner without naming it.
    pub(super) implicit: Option<&'static str>,
    /// Where a name in the expression being read is looked up.
    pub(super) scope: std::cell::RefCell<ra_ap_syntax::SyntaxNode>,
    /// The expression being read, whose inner scopes are not followed.
    pub(super) limit: std::cell::RefCell<Option<ra_ap_syntax::SyntaxNode>>,
}

/// How a test body binds a name at one use.
enum VisibleBinding {
    Let(ast::LetStmt),
    /// `for name in [a, b]`.
    LoopOver(ast::ForExpr, Vec<ast::Expr>),
}

impl CarriedValue<'_> {
    /// Whether `operand`, one compared operand of the assertion, holds the
    /// owner's value.
    pub(super) fn reaches(&self, operand: &str) -> bool {
        Reader {
            test: self.test,
            owner: self.owner,
            kept_field: self.kept_field,
            kept_tuple_index: None,
            credit: true,
            strict: false,
            test_index: None,
            assertion: None,
            helper_ignores_argument: &|_| false,
            owner_aliases: OnceCell::new(),
            carried: Some(self),
        }
        .text_sink(operand, 0)
        .reaches()
    }

    fn call_is_the_owner(&self, call: &ra_ap_syntax::SyntaxNode) -> bool {
        if self.in_inner_scope(call) {
            false
        } else if self.in_body(call) {
            (self.resolves)(call.clone(), None)
        } else {
            (self.resolves)(call.clone(), Some(&*self.scope.borrow()))
        }
    }

    /// Whether `node` belongs to the parsed test body rather than to an
    /// operand parsed on its own out of macro tokens.
    fn in_body(&self, node: &ra_ap_syntax::SyntaxNode) -> bool {
        node.ancestors().last() == self.anchor.ancestors().last()
    }

    /// Whether the expression being read opens a scope around `node`. A name
    /// or a receiver there may be another value than at the assertion.
    fn in_inner_scope(&self, node: &ra_ap_syntax::SyntaxNode) -> bool {
        let (limit, scope) = (self.limit.borrow(), self.scope.borrow());
        // The walk ends at the expression itself, or at the `let` or loop a
        // followed name was bound by.
        if limit.as_ref() == Some(node) {
            return false;
        }
        for ancestor in node.ancestors().skip(1) {
            if ancestor == *scope {
                return false;
            }
            if opens_a_scope(&ancestor) {
                return true;
            }
            if limit.as_ref() == Some(&ancestor) {
                return false;
            }
        }
        false
    }

    /// The binding a bare name reads, when it is plain, immutable, and
    /// nothing in the body writes through it.
    fn visible(&self, name: &str, use_site: &ra_ap_syntax::SyntaxNode) -> Option<VisibleBinding> {
        if self.in_inner_scope(use_site) {
            return None;
        }
        let anchor = if self.in_body(use_site) {
            use_site.clone()
        } else {
            self.scope.borrow().clone()
        };
        let root = anchor.ancestors().last()?;
        if assigns_through(&root, name) || borrows_mutably(&root, name) {
            return None;
        }
        let binds = |node: &ra_ap_syntax::SyntaxNode| {
            node.descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|pattern| pattern.name().is_some_and(|bound| bound.text() == name))
        };
        let plain = |pattern: Option<ast::Pat>| {
            matches!(pattern, Some(ast::Pat::IdentPat(pattern))
                if pattern.mut_token().is_none()
                    && pattern.ref_token().is_none()
                    && pattern.pat().is_none())
        };
        for ancestor in anchor.ancestors().skip(1) {
            if ast::Fn::can_cast(ancestor.kind()) || ast::ClosureExpr::can_cast(ancestor.kind()) {
                return None;
            }
            if let Some(list) = ast::StmtList::cast(ancestor.clone()) {
                let binding = list
                    .statements()
                    .filter_map(|statement| match statement {
                        ast::Stmt::LetStmt(binding) => Some(binding),
                        _ => None,
                    })
                    .filter(|binding| {
                        binding.syntax().text_range().end() <= anchor.text_range().start()
                            && binding.pat().is_some_and(|pattern| binds(pattern.syntax()))
                    })
                    .last();
                if let Some(binding) = binding {
                    let writes = binding.initializer().is_some_and(|value| {
                        value
                            .syntax()
                            .descendants()
                            .filter_map(ast::RefExpr::cast)
                            .any(|borrow| borrow.mut_token().is_some())
                    });
                    return (plain(binding.pat()) && binding.let_else().is_none() && !writes)
                        .then_some(VisibleBinding::Let(binding));
                }
                continue;
            }
            if let Some(repeated) = ast::ForExpr::cast(ancestor.clone()) {
                if !repeated
                    .pat()
                    .is_some_and(|pattern| binds(pattern.syntax()))
                {
                    continue;
                }
                let mut sequence = repeated.iterable();
                while let Some(ast::Expr::RefExpr(borrowed)) = sequence {
                    sequence = borrowed.expr();
                }
                return match sequence {
                    Some(ast::Expr::ArrayExpr(items))
                        if plain(repeated.pat()) && items.semicolon_token().is_none() =>
                    {
                        Some(VisibleBinding::LoopOver(repeated, items.exprs().collect()))
                    }
                    _ => None,
                };
            }
            let rebinds = match ast::Expr::cast(ancestor.clone()) {
                Some(ast::Expr::IfExpr(branch)) => branch
                    .condition()
                    .is_some_and(|value| binds(value.syntax())),
                Some(ast::Expr::WhileExpr(repeated)) => repeated
                    .condition()
                    .is_some_and(|value| binds(value.syntax())),
                _ => ast::MatchArm::cast(ancestor)
                    .and_then(|arm| arm.pat())
                    .is_some_and(|pattern| binds(pattern.syntax())),
            };
            if rebinds {
                return None;
            }
        }
        None
    }

    /// Whether `expr` is the same on both versions by its own text: a literal,
    /// a constant, a plain local bound to such a value, arithmetic on them, or
    /// anything times a literal zero.
    /// A call or a written local may hold the owner's value too, and
    /// `owner(1) - total` is then zero on both.
    fn is_steady(&self, expr: &ast::Expr, depth: usize) -> bool {
        let steady = |inner: Option<ast::Expr>| {
            depth < 8 && inner.is_some_and(|inner| self.is_steady(&inner, depth + 1))
        };
        match expr {
            ast::Expr::Literal(_) => true,
            ast::Expr::ParenExpr(inner) => steady(inner.expr()),
            ast::Expr::PrefixExpr(inner) => steady(inner.expr()),
            ast::Expr::RefExpr(inner) => steady(inner.expr()),
            ast::Expr::CastExpr(inner) => steady(inner.expr()),
            ast::Expr::BinExpr(binary) => {
                let zero = |side: Option<ast::Expr>| side.is_some_and(zero_integer_literal);
                (steady(binary.lhs()) && steady(binary.rhs()))
                    || binary.op_kind() == Some(ast::BinaryOp::ArithOp(ast::ArithOp::Mul))
                        && (zero(binary.lhs()) || zero(binary.rhs()))
            }
            ast::Expr::PathExpr(path) => {
                let name = path.syntax().text().to_string();
                let last = name.rsplit("::").next().unwrap_or_default().trim();
                if last.starts_with(|first: char| first.is_ascii_uppercase()) {
                    return !(self.computes_constant)(last);
                }
                match self.visible(&name, path.syntax()) {
                    Some(VisibleBinding::Let(binding)) => {
                        let outer = self.scope.replace(binding.syntax().clone());
                        let limit = self.limit.replace(None);
                        let held = steady(binding.initializer());
                        self.scope.replace(outer);
                        self.limit.replace(limit);
                        held
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Whether `operand`, what the assertion expects, is the same on both
    /// versions: a steady value ([`Self::is_steady`]), or a tuple, an array,
    /// an option or a string of them. An unread one, such as a helper's result
    /// or a loop-filled local, may move with the change.
    pub(super) fn expects_a_steady_value(&self, operand: &str) -> bool {
        ast::Expr::parse(operand.trim(), ra_ap_syntax::Edition::CURRENT)
            .ok()
            .is_ok_and(|expr| self.is_steady_expectation(&expr, 0))
    }

    fn is_steady_expectation(&self, expr: &ast::Expr, depth: usize) -> bool {
        let steady = |inner: ast::Expr| depth < 8 && self.is_steady_expectation(&inner, depth + 1);
        match expr {
            ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(steady),
            ast::Expr::RefExpr(inner) => inner.expr().is_some_and(steady),
            ast::Expr::TupleExpr(tuple) => tuple.fields().all(steady),
            ast::Expr::ArrayExpr(array) => match array.kind() {
                ast::ArrayExprKind::ElementList(mut elements) => elements.all(steady),
                ast::ArrayExprKind::Repeat { .. } => false,
            },
            ast::Expr::CallExpr(call) => {
                let callee = call.expr().map(|callee| callee.syntax().text().to_string());
                matches!(callee.as_deref(), Some("Some" | "String::from"))
                    && call.arg_list().is_some_and(|list| list.args().all(steady))
            }
            ast::Expr::MethodCallExpr(call) => {
                call.name_ref()
                    .is_some_and(|name| matches!(name.text(), "to_string" | "to_owned"))
                    && call.receiver().is_some_and(steady)
            }
            _ => self.is_steady(expr, depth),
        }
    }

    /// Whether `expr` may read the same for two different owner values: a
    /// branch on the value, a comparison (`owner(1) == 7` is false for both),
    /// a denied pattern, a narrowing or renamed cast.
    fn may_hide_the_value(&self, expr: &ast::Expr) -> bool {
        match expr {
            ast::Expr::IfExpr(_) | ast::Expr::MatchExpr(_) => true,
            ast::Expr::BinExpr(binary) => matches!(binary.op_kind(), Some(ast::BinaryOp::CmpOp(_))),
            ast::Expr::PrefixExpr(denied) => denied
                .syntax()
                .descendants()
                .any(|node| ast::MacroExpr::can_cast(node.kind())),
            ast::Expr::CastExpr(cast) => {
                !cast_keeps_values_apart(cast)
                    || cast
                        .ty()
                        .is_none_or(|ty| (self.rebinds)(ty.syntax().text().to_string().trim()))
            }
            _ => false,
        }
    }

    /// Whether a call of another function hands its argument on: a tuple
    /// constructor, a standard conversion, or the forwarding helper this
    /// reader checks by itself. `Dummy::from(owner(1))` may ignore it.
    fn call_keeps_its_argument(&self, callee: &ast::Path, name: &str) -> bool {
        let qualifier = callee
            .qualifier()
            .map(|qualifier| qualifier.syntax().text().to_string());
        let last = qualifier
            .as_deref()
            .and_then(|path| path.rsplit("::").next())
            .map(str::trim);
        if name.starts_with(|first: char| first.is_ascii_uppercase()) {
            return !(self.rebinds)(name);
        }
        match (name, last) {
            ("from", Some(target)) => {
                VALUE_KEEPING_CONVERSIONS.contains(&target) && !(self.rebinds)(target)
            }
            ("new", Some(wrapper)) => {
                WRAPPING_NEW_TYPES.contains(&wrapper) && !(self.rebinds)(wrapper)
            }
            ("black_box", Some("hint")) | ("identity", Some("convert")) => true,
            (_, None) => (self.helper_forwards)(name),
            _ => false,
        }
    }

    /// Whether `call` is the implicit site, a method spelled `name`.
    fn is_implicit_method(&self, name: &str, call: &ra_ap_syntax::SyntaxNode) -> bool {
        self.implicit == Some(name) && !self.in_inner_scope(call)
    }
}

/// Types whose `from` keeps two values of its argument apart.
const VALUE_KEEPING_CONVERSIONS: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64", "String", "Some", "Box", "Rc", "Arc", "Vec", "PathBuf",
];

/// Methods whose result keeps two different owner values apart.
const VALUE_KEEPING_METHODS: &[&str] = &[
    "clone",
    "cloned",
    "copied",
    "to_owned",
    "to_string",
    "to_vec",
    "as_ref",
    "as_str",
    "as_slice",
    "as_deref",
    "as_bytes",
    "into",
    "borrow",
    "deref",
    "unwrap",
    "expect",
    "unwrap_err",
    "expect_err",
    "iter",
    "into_iter",
    "collect",
];

/// Whether a placeholder of the format string `text` has a precision or takes
/// a number from another argument. Text that is no plain literal may.
fn format_may_drop_an_argument(text: &str) -> bool {
    let text = text.trim();
    !(text.starts_with('"') && text.ends_with('"'))
        || text
            .split('{')
            .skip(1)
            .filter_map(|rest| rest.split('}').next())
            .any(|placeholder| placeholder.contains(['.', '$', '*']))
}

/// Whether a `matches!` pattern takes one value: `true`, `false` and
/// capitalized paths only, with no wildcard, binding, range, alternative or
/// guard. A number is left to the reader that compares it with the owner's
/// result at that call.
fn names_one_value(pattern: &str) -> bool {
    let masked = mask_comments_and_strings(pattern);
    !masked.contains("..")
        && !masked.contains(['|', '{'])
        && masked
            .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .filter(|word| !word.is_empty())
            .all(|word| matches!(word, "true" | "false") || word.starts_with(char::is_uppercase))
}

/// Whether `node` is an expression in which a name may be bound again.
fn opens_a_scope(node: &ra_ap_syntax::SyntaxNode) -> bool {
    let binds = |pattern: Option<ast::Pat>| {
        pattern.is_some_and(|pattern| {
            pattern
                .syntax()
                .descendants()
                .any(|node| ast::IdentPat::can_cast(node.kind()))
        })
    };
    let tests_a_let = |condition: Option<ast::Expr>| {
        condition.is_some_and(|condition| {
            condition
                .syntax()
                .descendants()
                .any(|node| ast::LetExpr::can_cast(node.kind()))
        })
    };
    if let Some(arm) = ast::MatchArm::cast(node.clone()) {
        return binds(arm.pat());
    }
    match ast::Expr::cast(node.clone()) {
        Some(ast::Expr::ClosureExpr(_) | ast::Expr::ForExpr(_)) => true,
        Some(ast::Expr::IfExpr(branch)) => tests_a_let(branch.condition()),
        Some(ast::Expr::WhileExpr(repeated)) => tests_a_let(repeated.condition()),
        Some(ast::Expr::BlockExpr(block)) => block
            .stmt_list()
            .is_some_and(|list| list.statements().next().is_some()),
        _ => false,
    }
}

impl Reader<'_> {
    /// Edition 2015 can resolve an absolute path through the crate root.
    /// Relative paths also need their indexed module ancestry checked.
    fn repo_sources_clear(&self, absolute: bool, check: impl Fn(&str) -> bool) -> bool {
        let Some(index) = self.test_index else {
            return false;
        };
        let Some(context) = index.execution_context(&self.test.file) else {
            return false;
        };
        let files = index.files();
        let clear = |path: &std::path::Path| {
            files
                .get(path)
                .is_some_and(|facts| check(facts.data().source.as_ref()))
        };
        !context.roots.is_empty()
            && context.roots.iter().all(|path| clear(path))
            && (absolute
                || (clear(&self.test.file) && context.edges.iter().all(|edge| clear(&edge.parent))))
    }

    /// #17276: whether the test body may bind `name` to a local where the
    /// helper call is read, or does not parse. #17711: a binding scoped to a
    /// closure, `match` arm, `if let` / `while let` or `for` binds `name` only
    /// inside that scope, so it counts only when the scope calls `name`
    /// (the assertion may sit there). A `let`, deferred or not, and any other
    /// binding count everywhere. Inside a macro's tokens, where no pattern is
    /// parsed, any spelling of `name` that is not a call counts.
    fn body_may_bind(&self, name: &str) -> bool {
        body_may_bind(&self.test.body, name)
    }

    fn replace_path_is_unshadowed(&self, absolute: bool) -> bool {
        self.repo_sources_clear(absolute, |source| std_path_is_unshadowed(source, absolute))
    }

    // The prelude variants carry a payload without introducing a mutable
    // place. Reuse the conservative import/macro checks and also refuse a
    // visible binding of the variant name in any approved enclosing source.
    fn passive_prelude_variant(&self, name: &str) -> bool {
        matches!(name, "Some" | "Ok" | "Err")
            && self.repo_sources_clear(false, |source| {
                if !std_path_is_unshadowed(source, false) {
                    return false;
                }
                let Some(parse) = parse_clean_source_file_memoized(source) else {
                    return false;
                };
                let tree = parse.tree();
                let root = tree.syntax();
                !crate::analysis::syntax::use_rebinds_crate_name(root, name)
                    && !root
                        .descendants()
                        .filter_map(ast::Name::cast)
                        .any(|bound| bound.text().trim_start_matches("r#") == name)
            })
    }

    /// Whether `text` holds a call of the owner outside strings and
    /// comments: the name as a whole word, then `(` or a turbofish. A bare
    /// mention (a variable or field of the same name, the function passed
    /// by name) is not a call whose value could be dropped here.
    fn mentions(&self, text: &str) -> bool {
        if !contains_as_whole_word(text, self.owner) {
            return false;
        }
        let masked = mask_comments_and_strings(text);
        let bytes = masked.as_bytes();
        let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        masked.match_indices(self.owner).any(|(start, name)| {
            let end = start + name.len();
            let before = start.checked_sub(1).and_then(|at| bytes.get(at));
            if before.is_some_and(|byte| is_ident(*byte))
                || bytes.get(end).is_some_and(|byte| is_ident(*byte))
            {
                return false;
            }
            let rest = masked.get(end..).unwrap_or_default().trim_start();
            rest.starts_with('(') || rest.starts_with("::<")
        })
    }

    /// The reading of an owner call itself.
    fn owner_value(&self) -> Sink {
        if self.kept_field.is_some() {
            Sink::Record
        } else {
            Sink::Value
        }
    }

    /// Refusal for a shape we cannot follow, including a discarded local
    /// that may hold the owner's value. A successful operand read still
    /// decides whether the value reaches the comparison.
    fn unfollowed(&self, node: &ra_ap_syntax::SyntaxNode) -> Sink {
        let names_owner = self.mentions(&node.text().to_string());
        let names_alias = self.test_index.is_some()
            && node.descendants().any(|child| {
                if let Some(path) = ast::PathExpr::cast(child.clone()) {
                    return path
                        .path()
                        .filter(|path| path.qualifier().is_none())
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| {
                            self.owner_connected_locals()
                                .contains(name.text().trim_start_matches("r#"))
                        });
                }
                // Opaque macro inputs have tokens rather than parsed paths.
                ast::TokenTree::cast(child).is_some_and(|tree| {
                    let text = mask_comments_and_strings(&tree.syntax().text().to_string());
                    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                        .any(|word| self.owner_connected_locals().contains(word))
                })
            });
        if names_owner || names_alias {
            Sink::Masked
        } else {
            Sink::Absent
        }
    }

    /// The strongest reading among `parts` when any one of them decides the
    /// result (operands of a comparison or arithmetic operator).
    fn any_value(&self, parts: impl IntoIterator<Item = Sink>) -> Sink {
        let parts = parts.into_iter().collect::<Vec<_>>();
        if self.strict && parts.contains(&Sink::Masked) {
            return Sink::Masked;
        }
        let mut result = Sink::Absent;
        for part in parts {
            if part.reaches() {
                return Sink::Value;
            }
            if part == Sink::Masked {
                result = Sink::Masked;
            }
        }
        result
    }

    /// A container built from `parts`.
    fn container(&self, parts: impl IntoIterator<Item = Sink>) -> Sink {
        let parts = parts.into_iter().collect::<Vec<_>>();
        if self.carried.is_some()
            && (parts.len() > TUPLE_EQUALITY_LIMIT || parts.contains(&Sink::Masked))
        {
            return Sink::Masked;
        }
        match self.any_value(parts) {
            Sink::Value => Sink::Payload,
            other => other,
        }
    }

    // Only the repo reader follows indexed binding initializers. An
    // initializer may expose a write capability even for an immutable name.
    fn follows_repo_initializer(&self, depth: usize) -> bool {
        depth > 0 && self.test_index.is_some()
    }

    fn sink(&self, expr: &ast::Expr, depth: usize) -> Sink {
        if let Some(carried) = self.carried
            && carried.may_hide_the_value(expr)
        {
            return Sink::Masked;
        }
        match expr {
            ast::Expr::ParenExpr(inner) => self.inner(inner.expr(), depth),
            ast::Expr::PrefixExpr(inner) => self.inner(inner.expr(), depth),
            ast::Expr::RefExpr(borrow) => {
                let value = self.inner(borrow.expr(), depth);
                if self.follows_repo_initializer(depth)
                    && borrow.mut_token().is_some()
                    && value.reaches()
                {
                    Sink::Masked
                } else {
                    value
                }
            }
            ast::Expr::CastExpr(inner) => self.inner(inner.expr(), depth),
            ast::Expr::TryExpr(inner) => self.inner(inner.expr(), depth),
            ast::Expr::AwaitExpr(inner) => self.inner(inner.expr(), depth),
            ast::Expr::TupleExpr(tuple) => {
                self.container(tuple.fields().map(|field| self.sink(&field, depth)))
            }
            ast::Expr::ArrayExpr(array) => {
                self.container(array.exprs().map(|element| self.sink(&element, depth)))
            }
            ast::Expr::RecordExpr(record) => {
                let Some(fields) = record.record_expr_field_list() else {
                    return self.unfollowed(expr.syntax());
                };
                let parts = fields
                    .fields()
                    .map(|field| self.inner(field.expr(), depth))
                    .collect::<Vec<_>>();
                match (self.container(parts), fields.spread()) {
                    (Sink::Absent, Some(_)) => self.unfollowed(expr.syntax()),
                    (sink, _) => sink,
                }
            }
            ast::Expr::BinExpr(binary) => self.binary(binary, expr, depth),
            ast::Expr::CallExpr(call) => self.call(call, expr, depth),
            ast::Expr::MethodCallExpr(call) => self.method_call(call, expr, depth),
            ast::Expr::FieldExpr(field) => self.field(field, expr, depth),
            ast::Expr::IndexExpr(index) => {
                if let Some(sink) = self.literal_array_element(index, depth) {
                    return sink;
                }
                let base = self.inner(index.base(), depth);
                let position = self.inner(index.index(), depth);
                if self.strict && (base == Sink::Masked || position == Sink::Masked) {
                    Sink::Masked
                } else if base == Sink::Value || self.carried.is_none() && position.reaches() {
                    Sink::Value
                } else {
                    // An element of a test-built array is not followed.
                    self.unfollowed(expr.syntax())
                }
            }
            // The branch taken depends on the owner's value; a branch body
            // may never run, so an owner call there is not followed.
            ast::Expr::IfExpr(branch) => {
                if self.inner(branch.condition(), depth).reaches() {
                    Sink::Value
                } else {
                    self.unfollowed(expr.syntax())
                }
            }
            ast::Expr::MatchExpr(matched) => {
                let scrutinee = self.inner(matched.expr(), depth);
                // #14562: arms may destructure any field of the record.
                if scrutinee == Sink::Record {
                    Sink::Masked
                } else if scrutinee.reaches() {
                    if let Some(kept) = self.kept_tuple_index {
                        if match_expr_observes_tuple_component(matched, kept) {
                            Sink::Value
                        } else {
                            Sink::Masked
                        }
                    } else {
                        Sink::Value
                    }
                } else {
                    self.unfollowed(expr.syntax())
                }
            }
            // A block's value is its tail; a statement's value is discarded.
            ast::Expr::BlockExpr(block) => {
                let tail = block
                    .stmt_list()
                    .and_then(|statements| statements.tail_expr());
                match self.inner(tail, depth) {
                    sink if sink.reaches() => sink,
                    _ => self.unfollowed(expr.syntax()),
                }
            }
            ast::Expr::MacroExpr(invocation) => {
                let sink = self.macro_call(invocation, expr, depth);
                if self.follows_repo_initializer(depth) && sink != Sink::Absent {
                    Sink::Masked
                } else {
                    sink
                }
            }
            ast::Expr::PathExpr(path) => self.binding(path, depth),
            _ => self.unfollowed(expr.syntax()),
        }
    }

    /// The reading of `text` as one expression; text that does not parse is
    /// not followed.
    fn text_sink(&self, text: &str, depth: usize) -> Sink {
        match parse_expression(text) {
            Some(parsed) => {
                let Some(carried) = self.carried else {
                    return self.sink(&parsed, depth);
                };
                let outer = carried.limit.replace(Some(parsed.syntax().clone()));
                let sink = self.sink(&parsed, depth);
                carried.limit.replace(outer);
                sink
            }
            None if self.mentions(text) => Sink::Masked,
            None => Sink::Absent,
        }
    }

    fn inner(&self, expr: Option<ast::Expr>, depth: usize) -> Sink {
        expr.map_or(Sink::Absent, |expr| self.sink(&expr, depth))
    }

    fn binary(&self, binary: &ast::BinExpr, expr: &ast::Expr, depth: usize) -> Sink {
        use ast::{BinaryOp, LogicOp};
        let lhs = binary.lhs();
        let rhs = binary.rhs();
        let op = binary.op_kind();
        if let Some(BinaryOp::LogicOp(logic)) = op {
            let lhs_literal = lhs.clone().and_then(boolean_literal);
            let rhs_literal = rhs.clone().and_then(boolean_literal);
            let identity = logic == LogicOp::And;
            let forcing = Some(!identity);
            if lhs_literal == forcing || rhs_literal == forcing {
                return match (self.inner(lhs, depth), self.inner(rhs, depth)) {
                    (Sink::Absent, Sink::Absent) => self.unfollowed(expr.syntax()),
                    _ => Sink::Masked,
                };
            }
            if lhs_literal == Some(identity) {
                return self.inner(rhs, depth);
            }
            if rhs_literal == Some(identity) {
                return self.inner(lhs, depth);
            }
            // Without a literal identity, either side of OR may decide it.
            if logic == LogicOp::Or {
                return self.unfollowed(expr.syntax());
            }
        }
        if self.carried.is_some() {
            let reach = |side: &Option<ast::Expr>| self.inner(side.clone(), depth).reaches();
            match op {
                Some(BinaryOp::ArithOp(arith))
                    if !(match arith {
                        ast::ArithOp::Add | ast::ArithOp::Sub | ast::ArithOp::BitXor => {
                            let steady = |side: &Option<ast::Expr>| {
                                side.as_ref()
                                    .zip(self.carried)
                                    .is_some_and(|(side, carried)| carried.is_steady(side, 0))
                            };
                            (reach(&lhs) && steady(&rhs)) || (reach(&rhs) && steady(&lhs))
                        }
                        ast::ArithOp::Mul => {
                            rhs.as_ref().is_some_and(nonzero_integer_literal)
                                || lhs.as_ref().is_some_and(nonzero_integer_literal)
                        }
                        _ => false,
                    }) =>
                {
                    return self.unfollowed(expr.syntax());
                }
                _ => {}
            }
        }
        match op {
            Some(BinaryOp::Assignment { .. }) | None => self.unfollowed(expr.syntax()),
            Some(BinaryOp::ArithOp(ast::ArithOp::Sub)) => {
                let lhs_sink = self.inner(lhs.clone(), depth);
                let rhs_sink = self.inner(rhs.clone(), depth);
                // #19988: a value subtracted from itself (`a - a`, or two
                // names bound to the same owner call) is zero on both
                // versions, so the owner's value never reaches the result.
                let agreed = lhs_sink.reaches()
                    && rhs_sink.reaches()
                    && match (lhs.as_ref(), rhs.as_ref()) {
                        (Some(lhs), Some(rhs)) => self
                            .same_value_key(lhs, depth)
                            .zip(self.same_value_key(rhs, depth))
                            .is_some_and(|(lhs, rhs)| lhs == rhs),
                        _ => false,
                    };
                if agreed {
                    Sink::Masked
                } else {
                    self.any_value([lhs_sink, rhs_sink])
                }
            }
            Some(BinaryOp::ArithOp(ast::ArithOp::Mul)) => {
                let lhs_sink = self.inner(lhs.clone(), depth);
                let rhs_sink = self.inner(rhs.clone(), depth);
                let collapsed = (lhs
                    .as_ref()
                    .is_some_and(|expr| zero_integer_literal(expr.clone()))
                    && rhs_sink.reaches())
                    || (rhs
                        .as_ref()
                        .is_some_and(|expr| zero_integer_literal(expr.clone()))
                        && lhs_sink.reaches());
                if collapsed {
                    Sink::Masked
                } else {
                    self.any_value([lhs_sink, rhs_sink])
                }
            }
            Some(_) => self.any_value([self.inner(lhs, depth), self.inner(rhs, depth)]),
        }
    }

    fn call(&self, call: &ast::CallExpr, expr: &ast::Expr, depth: usize) -> Sink {
        let callee = match call.expr() {
            Some(ast::Expr::PathExpr(path)) => path.path(),
            _ => None,
        };
        let Some(callee) = callee else {
            return self.unfollowed(expr.syntax());
        };
        let Some(name) = callee
            .segment()
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string())
        else {
            return self.unfollowed(expr.syntax());
        };
        if let Some(carried) = self.carried
            && name.trim_start_matches("r#") == self.owner.trim_start_matches("r#")
        {
            return if carried.call_is_the_owner(expr.syntax()) {
                self.owner_value()
            } else {
                Sink::Absent
            };
        }
        if name == self.owner {
            let qualified_or_generic = callee.qualifier().is_some()
                || callee
                    .segment()
                    .is_some_and(|segment| segment.generic_arg_list().is_some());
            if self.credit && qualified_or_generic {
                return Sink::Absent;
            }
            return self.owner_value();
        }
        let arguments = call
            .arg_list()
            .map(|list| list.args().collect::<Vec<_>>())
            .unwrap_or_default();
        // Only the old value of a directly borrowed temporary is tracked.
        // The replacement may carry the owner call, but it is stored rather
        // than returned. An arbitrary helper named replace proves nothing.
        if name == "replace"
            && let Some(absolute) = match callee.syntax().text().to_string().as_str() {
                "std::mem::replace" => Some(false),
                "::std::mem::replace" => Some(true),
                _ => None,
            }
            && let [ast::Expr::RefExpr(destination), replacement] = arguments.as_slice()
            && destination.mut_token().is_some()
            && destination.expr().is_some_and(is_replace_temporary)
            && self.replace_path_is_unshadowed(absolute)
        {
            // The borrow is consumed by replace, so the returned old value
            // does not inherit the destination's write capability.
            let old = self.inner(destination.expr(), depth);
            return match (old, self.sink(replacement, depth)) {
                (Sink::Absent, Sink::Absent) => Sink::Absent,
                (Sink::Absent, _) => Sink::Masked,
                (old, _) => old,
            };
        }
        let parts = arguments
            .iter()
            .map(|argument| self.sink(argument, depth))
            .collect::<Vec<_>>();
        if self.follows_repo_initializer(depth) {
            if !parts.iter().any(|part| *part != Sink::Absent) {
                return self.unfollowed(expr.syntax());
            }
            if callee.qualifier().is_none()
                && arguments.len() == 1
                && self.passive_prelude_variant(&name)
            {
                return self.container(parts);
            }
            // Without a return-type/effect proof, a helper or constructor
            // may return a mutable handle or ignore the owner argument.
            return Sink::Masked;
        }
        if let Some(carried) = self.carried
            && !carried.call_keeps_its_argument(&callee, &name)
        {
            return Sink::Masked;
        }
        // `Some(x)`, `Ok(x)`, `Wrapper(x)`: a variant or tuple-struct payload.
        if name.starts_with(|first: char| first.is_ascii_uppercase()) {
            return self.container(parts);
        }
        let qualifier = callee
            .qualifier()
            .and_then(|qualifier| qualifier.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string());
        if name == "new"
            && qualifier
                .as_deref()
                .is_some_and(|qualifier| WRAPPING_NEW_TYPES.contains(&qualifier))
        {
            return self.container(parts);
        }
        // #17066: a helper with only the owner's value to answer from can
        // still ignore it (`fn ignore(v: bool) -> bool { let _ = v; true }`).
        // Only a bare call the test cannot have rebound to a local reads
        // the file's helper; the owner value it receives is masked. #17276:
        // `r#ignore` names `ignore`, and any binding in the body (a deferred
        // `let ignore;`, a closure or `match` parameter) is such a local.
        let bare = name.trim_start_matches("r#");
        if let [part] = parts.as_slice()
            && *part != Sink::Absent
            && callee.qualifier().is_none()
            && !self
                .test
                .let_bindings
                .iter()
                .any(|binding| binding.name.trim_start_matches("r#") == bare)
            && !self.body_may_bind(bare)
            && (self.helper_ignores_argument)(bare)
        {
            return Sink::Masked;
        }
        if let Some(carried) = self.carried
            && arguments.len() == 1
            && callee.qualifier().is_none()
            && !self.body_may_bind(bare)
            && (carried.helper_forwards)(bare)
        {
            return self.any_value(parts);
        }
        // #16006: a helper or closure that receives the whole owner tuple may
        // answer from any field (`snd`, `|p| p.1`), so the kept component is
        // not observed at the comparison.
        if self.kept_tuple_index.is_some()
            && name != self.owner
            && arguments.len() == 1
            && parts
                .first()
                .is_some_and(|part| part.reaches() || *part == Sink::Record)
        {
            return Sink::Masked;
        }
        // A function may ignore an argument when it has another input to
        // answer from (`first(true, over(10))`). A one-argument call is read
        // as forwarding; so are the conversion spellings. A credit reading
        // keeps only the conversions: an unread helper body
        // (`with_tax(quote(3))`) may transform the record before the read.
        if (arguments.len() == 1 && !self.credit) || FORWARDING_CALLEES.contains(&name.as_str()) {
            return self.any_value(parts);
        }
        self.unfollowed(expr.syntax())
    }

    fn method_call(&self, call: &ast::MethodCallExpr, expr: &ast::Expr, depth: usize) -> Sink {
        let Some(name) = call.name_ref().map(|name| name.text().to_string()) else {
            return self.unfollowed(expr.syntax());
        };
        if let Some(carried) = self.carried
            && name.trim_start_matches("r#") == self.owner.trim_start_matches("r#")
        {
            return if carried.call_is_the_owner(expr.syntax()) {
                self.owner_value()
            } else {
                Sink::Absent
            };
        }
        if self
            .carried
            .is_some_and(|carried| carried.is_implicit_method(&name, expr.syntax()))
        {
            return self.owner_value();
        }
        if name == self.owner {
            if self.credit {
                return Sink::Absent;
            }
            return self.owner_value();
        }
        let receiver = self.inner(call.receiver(), depth);
        if self.carried.is_some()
            && !VALUE_KEEPING_METHODS.contains(&name.as_str())
            && !(name == "unwrap_or" && receiver == Sink::Payload)
        {
            return Sink::Masked;
        }
        // `run(false).expect_err("..")` fails on both versions of
        // `if cancelled { return Err(..) }`: the reader of changed errors
        // asks whether the call enters the guard, and this one does not.
        if self.carried.is_some_and(|carried| carried.changes_an_error)
            && matches!(name.as_str(), "unwrap_err" | "expect_err")
        {
            return Sink::Masked;
        }
        if self.follows_repo_initializer(depth) {
            let argument_names_owner = call.arg_list().is_some_and(|list| {
                list.args()
                    .any(|arg| self.sink(&arg, depth) != Sink::Absent)
            });
            return if receiver != Sink::Absent || argument_names_owner {
                Sink::Masked
            } else {
                self.unfollowed(expr.syntax())
            };
        }
        // #19988: `a.wrapping_sub(a)` / `a.saturating_sub(a)` are zero on
        // both versions, like `a - a`.
        let single_argument = call.arg_list().and_then(|list| {
            let mut args = list.args();
            match (args.next(), args.next()) {
                (Some(argument), None) => Some(argument),
                _ => None,
            }
        });
        if matches!(name.as_str(), "wrapping_sub" | "saturating_sub")
            && receiver.reaches()
            && let Some(receiver_expr) = call.receiver()
            && let Some(argument) = single_argument
            && self.sink(&argument, depth).reaches()
            && self
                .same_value_key(&receiver_expr, depth)
                .zip(self.same_value_key(&argument, depth))
                .is_some_and(|(lhs, rhs)| lhs == rhs)
        {
            return Sink::Masked;
        }
        // `masked.eq(&over(10))`: a comparing method's result depends on its
        // argument whatever the receiver is.
        if ARGUMENT_COMPARING_METHODS.contains(&name.as_str())
            && receiver != Sink::Absent
            && !(self.strict && receiver == Sink::Masked)
            && call.arg_list().is_some_and(|list| {
                list.args()
                    .any(|argument| self.sink(&argument, depth).reaches())
            })
        {
            return Sink::Value;
        }
        match receiver {
            // #14562: a method of the whole record may never read the
            // changed field; only the methods that hand the record back keep
            // it.
            Sink::Record if RECORD_KEEPING_METHODS.contains(&name.as_str()) => Sink::Record,
            // `over(10).eq(&want)` compares the whole record.
            Sink::Record if matches!(name.as_str(), "eq" | "ne" | "cmp" | "partial_cmp") => {
                Sink::Value
            }
            Sink::Record => Sink::Masked,
            // Any method of the owner's own value reads that value.
            Sink::Value => {
                if self.kept_tuple_index.is_some()
                    && !(RECORD_KEEPING_METHODS.contains(&name.as_str())
                        || matches!(name.as_str(), "eq" | "ne" | "cmp" | "partial_cmp"))
                {
                    Sink::Masked
                } else {
                    Sink::Value
                }
            }
            Sink::Payload if UNWRAPPING_METHODS.contains(&name.as_str()) => Sink::Value,
            // `Some(over(10)).eq(&Some(true))`, `vec![over(10)].contains(&true)`:
            // the comparison reads the payload.
            Sink::Payload if ARGUMENT_COMPARING_METHODS.contains(&name.as_str()) => Sink::Value,
            Sink::Payload if PAYLOAD_KEEPING_METHODS.contains(&name.as_str()) => Sink::Payload,
            Sink::Payload | Sink::Masked => Sink::Masked,
            Sink::Absent => {
                let parts = call
                    .arg_list()
                    .map(|list| {
                        list.args()
                            .map(|argument| self.sink(&argument, depth))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if ARGUMENT_COMPARING_METHODS.contains(&name.as_str()) {
                    self.any_value(parts)
                } else {
                    // `Some(true).unwrap_or(over(10))`, a lazy closure
                    // argument: the receiver decides whether it is used.
                    self.unfollowed(expr.syntax())
                }
            }
        }
    }

    /// #20189: `[over(10), 7][1]`, or `p[1]` for an immutable `let p = [..]`
    /// bound once, selects one element by its literal position, like
    /// `(over(10), 7).1` does. An element the owner call did not fill masks
    /// the call; the selected element itself is read as usual. Any other
    /// shape (`[x; 3]`, a computed index, a `mut` or rebound array, a
    /// position past the end) is `None` and keeps the general index reading.
    fn literal_array_element(&self, index: &ast::IndexExpr, depth: usize) -> Option<Sink> {
        let position = match index.index()? {
            ast::Expr::Literal(literal) => match literal.kind() {
                ast::LiteralKind::IntNumber(number) => {
                    usize::try_from(number.value().ok()?).ok()?
                }
                _ => return None,
            },
            _ => return None,
        };
        let mut base = index.base()?;
        while let ast::Expr::ParenExpr(inner) = &base {
            base = inner.expr()?;
        }
        let (array, depth) = match base {
            ast::Expr::ArrayExpr(array) => (array, depth),
            ast::Expr::PathExpr(path) if self.carried.is_some() => {
                return self.carried_array_element(&path, position, depth);
            }
            ast::Expr::PathExpr(path) => {
                if depth + 1 >= LET_DEPTH {
                    return None;
                }
                let name = path
                    .path()
                    .filter(|path| path.qualifier().is_none())
                    .and_then(|path| path.segment())
                    .filter(|segment| segment.generic_arg_list().is_none())
                    .and_then(|segment| segment.name_ref())?
                    .text()
                    .to_string();
                if self.immutably_bound(&name) != Some(true) {
                    return None;
                }
                match self.single_let_initializer(&name)? {
                    ast::Expr::ArrayExpr(array) => (array, depth + 1),
                    _ => return None,
                }
            }
            _ => return None,
        };
        if array.semicolon_token().is_some() {
            return None;
        }
        let elements = array.exprs().collect::<Vec<_>>();
        let selected = elements.get(position)?;
        let sink = self.sink(selected, depth);
        if sink.reaches() || sink == Sink::Masked {
            return Some(sink);
        }
        let others = elements
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != position)
            .map(|(_, element)| self.sink(element, depth));
        match self.any_value(others) {
            Sink::Absent => Some(Sink::Absent),
            _ => Some(Sink::Masked),
        }
    }

    /// [`Self::literal_array_element`] for the array a carried reading sees
    /// under a local's name, read where that `let` stands.
    fn carried_array_element(
        &self,
        path: &ast::PathExpr,
        position: usize,
        depth: usize,
    ) -> Option<Sink> {
        let carried = self.carried?;
        if depth + 1 >= LET_DEPTH {
            return None;
        }
        let name = path.path()?.as_single_name_ref()?.text().to_string();
        let Some(VisibleBinding::Let(binding)) = carried.visible(&name, path.syntax()) else {
            return None;
        };
        let Some(ast::Expr::ArrayExpr(array)) = binding.initializer() else {
            return None;
        };
        if array.semicolon_token().is_some() {
            return None;
        }
        let element = array.exprs().nth(position)?;
        let outer = carried.scope.replace(binding.syntax().clone());
        let limit = carried.limit.replace(None);
        let sink = self.sink(&element, depth + 1);
        carried.scope.replace(outer);
        carried.limit.replace(limit);
        Some(sink)
    }

    /// Whether the test body's one plain `let` of `name` binds it without
    /// `mut` and the name is never assigned or borrowed mutably.
    fn immutably_bound(&self, name: &str) -> Option<bool> {
        let parse = parse_body(&self.test.body)?;
        let root = parse.tree().syntax().clone();
        let mut patterns = root
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .filter_map(|statement| match statement.pat() {
                Some(ast::Pat::IdentPat(pattern))
                    if pattern.name().is_some_and(|bound| bound.text() == name) =>
                {
                    Some(pattern)
                }
                _ => None,
            });
        let pattern = match (patterns.next(), patterns.next()) {
            (Some(pattern), None) => pattern,
            _ => return Some(false),
        };
        Some(
            pattern.mut_token().is_none()
                && pattern.ref_token().is_none()
                && !assigns_through(&root, name)
                && !borrows_mutably(&root, name),
        )
    }

    fn field(&self, field: &ast::FieldExpr, expr: &ast::Expr, depth: usize) -> Sink {
        let mut base = field.expr();
        while let Some(ast::Expr::ParenExpr(inner)) = &base {
            base = inner.expr();
        }
        // `(over(10), 1).0` selects the element; `.1` drops the call.
        if let Some(ast::Expr::TupleExpr(tuple)) = &base {
            let selected = field
                .name_ref()
                .and_then(|name| name.text().to_string().parse::<usize>().ok())
                .and_then(|position| tuple.fields().nth(position));
            return match selected.map(|element| self.sink(&element, depth)) {
                Some(sink) if sink.reaches() => sink,
                _ => self.unfollowed(expr.syntax()),
            };
        }
        let base = self.inner(base, depth);
        // #14562: of the whole record, only the changed field carries it.
        if base == Sink::Record {
            let name = field.name_ref().map(|name| name.text().to_string());
            return if name.as_deref() == self.kept_field {
                Sink::Value
            } else {
                Sink::Masked
            };
        }
        if base == Sink::Value
            && let Some(kept) = self.kept_tuple_index
        {
            let index = field
                .name_ref()
                .and_then(|name| name.text().to_string().parse::<usize>().ok());
            return if index == Some(kept) {
                Sink::Value
            } else {
                Sink::Masked
            };
        }
        match base {
            Sink::Value => Sink::Value,
            Sink::Absent => Sink::Absent,
            Sink::Record | Sink::Payload | Sink::Masked => Sink::Masked,
        }
    }

    fn macro_call(&self, invocation: &ast::MacroExpr, expr: &ast::Expr, depth: usize) -> Sink {
        let unfollowed = self.unfollowed(expr.syntax());
        let Some(call) = invocation.macro_call() else {
            return unfollowed;
        };
        let name = call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string());
        // `matches!(local, pat)` often names only a binding, not the owner;
        // still read the pattern when a kept tuple component is under test.
        // A carried value may stand in any macro under a local's name.
        if unfollowed == Sink::Absent
            && self.carried.is_none()
            && name.as_deref() != Some("matches")
        {
            return Sink::Absent;
        }
        let Some(items) = macro_arguments(&call) else {
            return unfollowed;
        };
        // The arguments are read on their own, so a scope around the macro
        // would be lost.
        if self
            .carried
            .is_some_and(|carried| carried.in_inner_scope(expr.syntax()))
        {
            return Sink::Masked;
        }
        let read = |item: &String| self.text_sink(item, depth);
        let sink =
            match name.as_deref() {
                // A pattern that takes many values may take both versions'.
                Some("matches")
                    if self.carried.is_some()
                        && (depth > 0
                            || !items.get(1..).is_some_and(
                                |pattern| matches!(pattern, [one] if names_one_value(one)),
                            )) =>
                {
                    Sink::Masked
                }
                // `matches!(scrutinee, pattern)`.
                Some("matches") => match items.first().map(read) {
                    // #14562: a pattern over the record observes the changed
                    // field only when it names it.
                    Some(Sink::Record) => {
                        let names_kept = self.kept_field.is_some_and(|kept| {
                            items
                                .iter()
                                .skip(1)
                                .any(|pattern| contains_as_whole_word(pattern, kept))
                        });
                        if names_kept {
                            Sink::Value
                        } else {
                            Sink::Masked
                        }
                    }
                    Some(sink) if sink.reaches() => {
                        if let Some(kept) = self.kept_tuple_index {
                            if items.iter().skip(1).all(|pattern| {
                                tuple_match_pattern_observes_component(pattern, kept)
                            }) {
                                Sink::Value
                            } else {
                                Sink::Masked
                            }
                        } else {
                            Sink::Value
                        }
                    }
                    _ => Sink::Masked,
                },
                Some("vec") => self.container(items.iter().map(read)),
                // `claims`-style extraction (`let v = assert_ok!(parse(5));`)
                // asserts the variant and returns its payload, so the result is
                // the owner's value again.
                Some(name) if PAYLOAD_EXTRACTING_MACROS.contains(&name) => {
                    match items.first().map(read) {
                        // #14562: the extracted payload is still the record.
                        Some(Sink::Record) => Sink::Record,
                        Some(sink) if sink.reaches() => Sink::Value,
                        _ => Sink::Masked,
                    }
                }
                // A precision or width taken from an argument may drop it
                // (`{:.*}`), and a fixed precision may drop digits.
                Some("format")
                    if self.carried.is_some()
                        && items
                            .first()
                            .is_none_or(|text| format_may_drop_an_argument(text)) =>
                {
                    Sink::Masked
                }
                // Every argument is formatted into the result.
                Some("format") => self.any_value(items.iter().map(read)),
                Some("dbg") => match items.as_slice() {
                    [item] => read(item),
                    _ => Sink::Masked,
                },
                _ => Sink::Masked,
            };
        if sink == Sink::Absent {
            unfollowed
        } else {
            sink
        }
    }

    fn owner_connected_locals(&self) -> &BTreeSet<String> {
        self.owner_aliases.get_or_init(|| {
            parse_body(&self.test.body)
                .map(|parse| self.collect_owner_connected_locals(parse.tree().syntax()))
                .unwrap_or_default()
        })
    }

    /// Refusal-only dependencies from possible initializer and assignment
    /// sources. No scope or write order is inferred. The reverse walk visits
    /// each owner-connected local once and is reused by every fallback.
    fn collect_owner_connected_locals(&self, root: &ra_ap_syntax::SyntaxNode) -> BTreeSet<String> {
        let mut initializers: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for statement in root.descendants().filter_map(ast::LetStmt::cast) {
            let Some(pattern) = statement.pat() else {
                continue;
            };
            for pattern in pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
            {
                if let Some(bound) = pattern.name() {
                    let sources = initializers
                        .entry(bound.text().trim_start_matches("r#").to_string())
                        .or_default();
                    if let Some(initializer) = statement.initializer() {
                        sources.push(initializer.syntax().text().to_string());
                    }
                }
            }
        }
        // A late initialization or overwrite is a possible connection,
        // never a proof that a later assertion still reads the assigned value.
        for assignment in root.descendants().filter_map(ast::BinExpr::cast) {
            if !matches!(assignment.op_kind(), Some(ast::BinaryOp::Assignment { .. })) {
                continue;
            }
            let (Some(place), Some(value)) = (assignment.lhs(), assignment.rhs()) else {
                continue;
            };
            let place = place.syntax().text().to_string();
            let value = value.syntax().text().to_string();
            for (local, sources) in &mut initializers {
                if has_identifier(&place, local) {
                    sources.push(value.clone());
                }
            }
        }
        let mut reverse: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut pending = Vec::new();
        for (local, sources) in &initializers {
            for source in sources {
                if self.mentions(source) {
                    pending.push(local.as_str());
                }
                let masked = mask_comments_and_strings(source);
                for word in masked.split(|ch: char| !(ch.is_alphanumeric() || ch == '_')) {
                    if let Some((key, _)) = initializers.get_key_value(word) {
                        reverse.entry(key.as_str()).or_default().push(local);
                    }
                }
            }
        }
        let mut connected = BTreeSet::new();
        while let Some(local) = pending.pop() {
            if connected.insert(local.to_string()) {
                pending.extend(reverse.get(local).into_iter().flatten().copied());
            }
        }
        connected
    }

    /// #19988: a key for the value `expr` holds, when it is a bare name the
    /// test binds exactly once or a plain expression: two operands with the
    /// same key hold the same value, so subtracting one from the other
    /// always agrees. A float spelling (`as f64`, a float literal) has no
    /// key, because `NaN - NaN` and `inf - inf` are not zero.
    fn same_value_key(&self, expr: &ast::Expr, depth: usize) -> Option<String> {
        let mut expr = expr.clone();
        while let ast::Expr::ParenExpr(paren) = &expr {
            expr = paren.expr()?;
        }
        if let ast::Expr::PathExpr(path) = &expr
            && let Some(name) = path
                .path()
                .filter(|path| path.qualifier().is_none())
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|name| name.text().to_string())
        {
            if depth < LET_DEPTH
                && let Some(initializer) = self.single_let_initializer(&name)
            {
                // A name the initializer reads may have changed since the
                // binding (`let a = over(q); q = 9;`): then the bound value
                // is not the value a fresh reading of the initializer text
                // would give, so only the name itself is a stable key.
                let unstable = self.unstable_names();
                let reads_unstable = initializer
                    .syntax()
                    .text()
                    .to_string()
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .any(|word| unstable.contains(word));
                if !reads_unstable {
                    return self.same_value_key(&initializer, depth + 1);
                }
            }
            return Some(format!("name:{name}"));
        }
        // Key from syntax tokens, skipping only whitespace and comments:
        // literal tokens are kept verbatim (so `over("a  b")` never keys
        // like `over("a b")`) and token boundaries survive, so
        // `a as u32` never keys like `aasu32`.
        let text = expr
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| {
                !matches!(
                    token.kind(),
                    ra_ap_syntax::SyntaxKind::WHITESPACE | ra_ap_syntax::SyntaxKind::COMMENT
                )
            })
            .map(|token| token.text().to_string())
            .collect::<Vec<_>>()
            .join("\u{1}");
        (!text.contains("f32")
            && !text.contains("f64")
            && !text.contains("f16")
            && !text.contains("f128"))
        .then_some(text)
    }

    /// Names whose value at the assertion may differ from the value at an
    /// earlier binding in the same body: bound with `mut`, bound more than
    /// once, or assigned anywhere in the body.
    fn unstable_names(&self) -> BTreeSet<String> {
        let mut unstable = BTreeSet::new();
        let Some(parse) = parse_body(&self.test.body) else {
            return unstable;
        };
        let root = parse.tree().syntax().clone();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for pattern in root.descendants().filter_map(ast::IdentPat::cast) {
            let Some(name) = pattern.name() else { continue };
            let name = name.text().trim_start_matches("r#").to_string();
            *counts.entry(name.clone()).or_default() += 1;
            if pattern.mut_token().is_some() {
                unstable.insert(name);
            }
        }
        for (name, count) in counts {
            if count > 1 {
                unstable.insert(name);
            }
        }
        for binary in root.descendants().filter_map(ast::BinExpr::cast) {
            if !matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. })) {
                continue;
            }
            if let Some(lhs) = binary.lhs()
                && let Some(name) = lhs
                    .syntax()
                    .text()
                    .to_string()
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .find(|word| !word.is_empty())
            {
                unstable.insert(name.to_string());
            }
        }
        unstable
    }

    /// The initializer of the one plain `let name = ..;` in the test body.
    fn single_let_initializer(&self, name: &str) -> Option<ast::Expr> {
        if self
            .test
            .let_bindings
            .iter()
            .filter(|binding| binding.name == name)
            .count()
            != 1
        {
            return None;
        }
        let parse = parse_body(&self.test.body)?;
        let mut initializers = parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .filter(|statement| {
                matches!(
                    statement.pat(),
                    Some(ast::Pat::IdentPat(pattern))
                        if pattern.pat().is_none()
                            && pattern.name().is_some_and(|bound| bound.text() == name)
                )
            })
            .filter_map(|statement| statement.initializer());
        match (initializers.next(), initializers.next()) {
            (Some(initializer), None) => Some(initializer),
            _ => None,
        }
    }

    /// A bare name the test body binds exactly once with a plain `let`.
    fn binding(&self, path: &ast::PathExpr, depth: usize) -> Sink {
        let Some(name) = path
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment())
            .filter(|segment| segment.generic_arg_list().is_none())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string())
        else {
            return Sink::Absent;
        };
        if let Some(carried) = self.carried {
            if depth >= LET_DEPTH {
                return Sink::Absent;
            }
            let (scope, values) = match carried.visible(&name, path.syntax()) {
                Some(VisibleBinding::Let(binding)) => (
                    binding.syntax().clone(),
                    binding.initializer().into_iter().collect(),
                ),
                // Every element is asserted, so one that holds the value is
                // enough.
                Some(VisibleBinding::LoopOver(repeated, items)) => {
                    (repeated.syntax().clone(), items)
                }
                None => return Sink::Absent,
            };
            let outer = carried.scope.replace(scope);
            let limit = carried.limit.replace(None);
            let sink = values
                .iter()
                .map(|value| self.sink(value, depth + 1))
                .find(|sink| sink.reaches())
                .unwrap_or(Sink::Absent);
            carried.scope.replace(outer);
            carried.limit.replace(limit);
            return sink;
        }
        let lets = self
            .test
            .let_bindings
            .iter()
            .filter(|binding| binding.name == name)
            .count();
        // #14726: under `strict`, a local bound by a `let` this module
        // cannot follow may hold the owner's record, so it masks.
        let default_unfollowed = if self.strict && lets > 0 {
            Sink::Masked
        } else {
            Sink::Absent
        };
        if self.test_index.is_none() && (depth >= LET_DEPTH || lets != 1) {
            return default_unfollowed;
        }
        let Some(parse) = parse_body(&self.test.body) else {
            return default_unfollowed;
        };
        let unfollowed_local = || {
            if default_unfollowed == Sink::Masked
                || (self.test_index.is_some()
                    && self
                        .owner_connected_locals()
                        .contains(name.trim_start_matches("r#")))
            {
                Sink::Masked
            } else {
                Sink::Absent
            }
        };
        if depth >= LET_DEPTH || lets != 1 {
            return unfollowed_local();
        }
        let mut initializers = parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .filter(|statement| {
                matches!(
                    statement.pat(),
                    Some(ast::Pat::IdentPat(pattern))
                        if pattern.pat().is_none()
                            && pattern.name().is_some_and(|bound| bound.text() == name.as_str())
                )
            });
        let (Some(statement), None) = (initializers.next(), initializers.next()) else {
            return unfollowed_local();
        };
        let mutable_binding = matches!(
            statement.pat(),
            Some(ast::Pat::IdentPat(pattern)) if pattern.mut_token().is_some()
        );
        let by_reference = matches!(
            statement.pat(),
            Some(ast::Pat::IdentPat(pattern)) if pattern.ref_token().is_some()
        );
        if self.credit && (mutable_binding || by_reference) {
            return Sink::Absent;
        }
        // A name some other pattern binds too (`if let Some(o) = ..`,
        // `for o in ..`, a closure parameter) may be a different value at
        // the read, which the one `let` cannot show.
        if (self.credit || self.test_index.is_some())
            && parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .filter(|pattern| {
                    pattern
                        .name()
                        .is_some_and(|bound| bound.text() == name.as_str())
                })
                .count()
                != 1
        {
            return unfollowed_local();
        }
        // A write-capable initializer (`&mut opts(10)`, `.as_mut()`) lets an
        // immutable binding change the record before the read, and any
        // assignment through the name (`o.big = true`, `*o = ..`) replaces
        // the value the owner returned.
        let write_possible = || {
            let root = parse.tree();
            assigns_through(root.syntax(), &name)
                || borrows_mutably(root.syntax(), &name)
                || (self.test_index.is_some() && binds_mutable_reference(root.syntax(), &name))
        };
        if self.credit
            && (statement.initializer().is_some_and(|initializer| {
                let text: String =
                    mask_comments_and_strings(&initializer.syntax().text().to_string())
                        .chars()
                        .filter(|ch| !ch.is_whitespace())
                        .collect();
                text.contains("&mut")
                    || text.contains("_mut(")
                    || text.contains("as_mut")
                    || initializer
                        .syntax()
                        .descendants()
                        .filter_map(ast::RefExpr::cast)
                        .any(|borrow| borrow.mut_token().is_some())
            }) || write_possible())
        {
            return Sink::Absent;
        }
        if statement.let_else().is_some() {
            return self.unfollowed(statement.syntax());
        }
        let initial = self.inner(statement.initializer(), depth + 1);
        // Repo grading already relates this test to the owner. Losing the
        // initial value must therefore withhold credit, rather than return
        // Absent and leave the original oracle grade in place.
        // Only the repo reading masks a mutable local below, so only it
        // needs this proof here; this block leaves the diff reading alone. Line
        // numbers hold for the body's own parse, not the wrapped fallback.
        if initial.reaches()
            && mutable_binding
            && depth == 0
            && self.test_index.is_some()
            && parse_clean_source_file_memoized(&self.test.body).is_some()
            && let Some(assertion) = self.assertion
            && let Some(call) = super::builder_override::assertion_macro_at_line(
                &parse.tree(),
                &crate::analysis::syntax::ra::LineIndex::new(&self.test.body),
                self.test,
                assertion,
            )
            && let Some(stable) =
                initial_boolean_at_call(self.test, self.owner, &call, &statement, &name)
        {
            return if stable { initial } else { Sink::Masked };
        }
        // Other mutable locals may be changed by a receiver method such as
        // clone_from without an assignment or an explicit borrow node.
        if self.test_index.is_some() {
            if initial.reaches() && (mutable_binding || write_possible()) {
                return Sink::Masked;
            }
            if initial == Sink::Absent && write_possible() {
                return unfollowed_local();
            }
        }
        initial
    }
}

/// Whether the file holds a constant or a static of this name whose value is
/// computed by a call: `const WANT: u32 = price(100);` moves with a changed
/// `const fn price`.
pub(super) fn file_computes_constant(root: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    let computed = |value: Option<ast::Expr>| {
        value.is_none_or(|value| {
            value.syntax().descendants().any(|node| {
                ast::CallExpr::can_cast(node.kind())
                    || ast::MethodCallExpr::can_cast(node.kind())
                    || ast::MacroCall::can_cast(node.kind())
            })
        })
    };
    root.descendants().any(|node| {
        if let Some(item) = ast::Const::cast(node.clone()) {
            return item.name().is_some_and(|known| known.text() == name) && computed(item.body());
        }
        ast::Static::cast(node).is_some_and(|item| {
            item.name().is_some_and(|known| known.text() == name) && computed(item.body())
        })
    })
}

/// Whether a function, an alias, a rename or a binding in the file takes `name`,
/// or a type takes a lowercase or standard one.
pub(super) fn file_rebinds(root: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    let standard = VALUE_KEEPING_CONVERSIONS.contains(&name) || matches!(name, "Ok" | "Err");
    root.descendants()
        .filter_map(ast::Name::cast)
        .filter(|bound| bound.text().trim_start_matches("r#") == name)
        .any(|bound| {
            standard
                || bound.syntax().parent().is_some_and(|parent| {
                    ast::Fn::can_cast(parent.kind())
                        || ast::Rename::can_cast(parent.kind())
                        || ast::TypeAlias::can_cast(parent.kind())
                        || ast::IdentPat::can_cast(parent.kind())
                })
        })
}

/// Whether a cast keeps the values of a small integer or `bool` apart: to an
/// integer or float type, never to a pointer or an alias.
fn cast_keeps_values_apart(cast: &ast::CastExpr) -> bool {
    cast.ty().is_some_and(|ty| {
        matches!(
            ty.syntax().text().to_string().as_str(),
            "u32" | "u64" | "u128" | "usize" | "i32" | "i64" | "i128" | "isize" | "f64"
        )
    })
}

fn nonzero_integer_literal(expr: &ast::Expr) -> bool {
    matches!(expr, ast::Expr::Literal(literal)
        if matches!(literal.kind(), ast::LiteralKind::IntNumber(number)
            if number.value().is_ok_and(|value| value != 0)))
}

/// #17712: whether `source`, the test's file, declares exactly one `fn name`,
/// beside `test` and with one plainly named parameter, whose whole body is that
/// parameter, possibly behind `!`, `-`, a borrow, `.clone()` or parentheses.
/// Such a helper returns a different value for a different argument, so an
/// owner call passed to it still reaches the comparison.
pub(super) fn helper_forwards_its_argument(source: &str, name: &str, test: &str) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let tree = parse.tree();
    let mut declared = tree
        .syntax()
        .descendants()
        .filter_map(ast::Name::cast)
        .filter(|bound| bound.text().trim_start_matches("r#") == name)
        .map(|bound| bound.syntax().parent().and_then(ast::Fn::cast));
    let (Some(Some(function)), None) = (declared.next(), declared.next()) else {
        return false;
    };
    // A module item beside the test: from any other module the bare name may
    // be bound to something else.
    let beside_the_test = function.syntax().parent().is_some_and(|items| {
        (ast::ItemList::can_cast(items.kind()) || items.parent().is_none())
            && items.children().filter_map(ast::Fn::cast).any(|other| {
                other
                    .name()
                    .is_some_and(|name| name.text().trim_start_matches("r#") == test)
            })
    });
    let compiled = function
        .syntax()
        .ancestors()
        .filter_map(ast::AnyHasAttrs::cast)
        .flat_map(|item| item.attrs())
        .all(|attr| {
            crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
                &attr.syntax().text().to_string(),
            )
        });
    if !beside_the_test
        || !compiled
        || crate::analysis::syntax::use_rebinds_crate_name(tree.syntax(), name)
    {
        return false;
    }
    let Some(parameters) = function.param_list() else {
        return false;
    };
    let mut parameters = parameters.params();
    let (Some(parameter), None) = (parameters.next(), parameters.next()) else {
        return false;
    };
    let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
        return false;
    };
    let Some(parameter) = pattern.name().map(|name| name.text().to_string()) else {
        return false;
    };
    let Some(body) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    if body.statements().next().is_some() {
        return false;
    }
    let mut value = body.tail_expr();
    loop {
        value = match value {
            Some(ast::Expr::ParenExpr(inner)) => inner.expr(),
            Some(ast::Expr::PrefixExpr(inner)) => inner.expr(),
            Some(ast::Expr::RefExpr(inner)) if inner.mut_token().is_none() => inner.expr(),
            Some(ast::Expr::MethodCallExpr(call))
                if call.name_ref().is_some_and(|name| name.text() == "clone") =>
            {
                call.receiver()
            }
            Some(ast::Expr::PathExpr(path)) => {
                break path.syntax().text().to_string() == parameter;
            }
            _ => break false,
        };
    }
}

/// #17066: whether `source`, the test's file, declares exactly one free
/// `fn name` with exactly one parameter, and that function's body never reads
/// the parameter. The parameter is `_`, or every use of its name is a
fn parse_embedded_match_pattern(pattern: &str) -> Option<ast::Pat> {
    let source = format!("fn __ripr_probe() {{ match 0u8 {{ {pattern} => {{}} _ => {{}} }} }}");
    let parse = parse_clean_source_file_memoized(&source)?;
    parse.tree().syntax().descendants().find_map(|node| {
        ast::MatchExpr::cast(node)
            .and_then(|matched| matched.match_arm_list()?.arms().next()?.pat())
    })
}

fn tuple_match_pattern_observes_component(pattern: &str, kept_index: usize) -> bool {
    parse_embedded_match_pattern(pattern)
        .is_some_and(|parsed| tuple_pat_component_observes_value(&parsed, kept_index))
}

/// #16006: every arm must observe the kept tuple component and agree on its
/// discriminating literal when each arm names one.
fn match_expr_observes_tuple_component(matched: &ast::MatchExpr, kept_index: usize) -> bool {
    let arms: Vec<ast::Pat> = matched
        .match_arm_list()
        .into_iter()
        .flat_map(|list| list.arms())
        .filter_map(|arm| arm.pat())
        .collect();
    if arms.is_empty() {
        return false;
    }
    arms.iter()
        .all(|arm| tuple_pat_component_observes_value(arm, kept_index))
        && tuple_or_pat_component_literals_agree(&arms, kept_index)
}

fn tuple_or_pat_component_literals_agree(arms: &[ast::Pat], kept_index: usize) -> bool {
    let literals: Vec<String> = arms
        .iter()
        .filter_map(|arm| tuple_pat_component_literal(arm, kept_index))
        .collect();
    let Some(first) = literals.first() else {
        return false;
    };
    literals.iter().all(|text| text == first)
}

/// When every arm names one literal at `kept_index`, those spellings must agree.
fn tuple_pat_component_literal(pattern: &ast::Pat, kept_index: usize) -> Option<String> {
    match pattern {
        ast::Pat::LiteralPat(literal) => Some(literal.syntax().text().to_string()),
        ast::Pat::PathPat(path) => Some(path.syntax().text().to_string()),
        ast::Pat::ParenPat(parenthesized) => parenthesized
            .pat()
            .and_then(|inner| tuple_pat_component_literal(&inner, kept_index)),
        ast::Pat::TuplePat(tuple) => tuple
            .fields()
            .nth(kept_index)
            .and_then(|field| tuple_pat_component_literal(&field, kept_index)),
        ast::Pat::OrPat(alternative) => {
            let arms: Vec<_> = alternative.pats().collect();
            tuple_or_pat_component_literals_agree(&arms, kept_index)
                .then(|| tuple_pat_component_literal(arms.first()?, kept_index))
                .flatten()
        }
        _ => None,
    }
}

fn tuple_pat_component_observes_value(pattern: &ast::Pat, kept_index: usize) -> bool {
    match pattern {
        ast::Pat::WildcardPat(_) | ast::Pat::RestPat(_) => false,
        ast::Pat::IdentPat(ident) if ident.pat().is_none() && ident.ref_token().is_none() => false,
        ast::Pat::LiteralPat(_) | ast::Pat::PathPat(_) => true,
        ast::Pat::ParenPat(parenthesized) => parenthesized
            .pat()
            .is_some_and(|inner| tuple_pat_component_observes_value(&inner, kept_index)),
        ast::Pat::TuplePat(tuple) => tuple
            .fields()
            .nth(kept_index)
            .is_some_and(|field| tuple_pat_component_observes_value(&field, kept_index)),
        ast::Pat::OrPat(alternative) => {
            let arms: Vec<ast::Pat> = alternative.pats().collect();
            arms.iter()
                .all(|arm| tuple_pat_component_observes_value(arm, kept_index))
                && tuple_or_pat_component_literals_agree(&arms, kept_index)
        }
        ast::Pat::RefPat(reference) => reference
            .pat()
            .is_some_and(|inner| tuple_pat_component_observes_value(&inner, kept_index)),
        _ => false,
    }
}

/// #16006: a test helper that only returns a non-`kept_index` tuple field
/// (`fn snd(p: (bool, u32)) -> u32 { p.1 }`) masks the kept component.
pub(in crate::analysis) fn helper_tuple_projection_masks_kept_component(
    source: &str,
    name: &str,
    kept_index: usize,
) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let tree = parse.tree();
    let mut helpers = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|item| {
            item.name()
                .is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
        });
    let (Some(helper), None) = (helpers.next(), helpers.next()) else {
        return false;
    };
    let Some(body) = helper.body() else {
        return false;
    };
    let Some(tail) = body.tail_expr() else {
        return false;
    };
    match tail {
        ast::Expr::FieldExpr(field) => field
            .name_ref()
            .and_then(|name| name.text().to_string().parse::<usize>().ok())
            .is_some_and(|index| index != kept_index),
        _ => false,
    }
}

/// discarding statement (`let _ = v;`, `_ = v;`, `v;`). Such a helper returns
/// the same value for any argument, so an owner call passed to it cannot
/// reach the comparison.
///
/// Fail-closed toward today's forwarding reading: a file that does not
/// parse cleanly, a second item of that name anywhere in the file (another
/// module's helper, a nested `fn`), a `use` that binds the name, a glob
/// `use` other than `use super::*;` in an inline module, a method, a
/// destructuring or `ref`
/// parameter, or any other mention of the name (a macro token, a field or
/// path segment spelled the same) answers `false`. A helper that reads its
/// parameter and still answers a constant is not recognised here.
pub(in crate::analysis) fn helper_ignores_its_argument(source: &str, name: &str) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let tree = parse.tree();
    let mut helpers = tree
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|item| {
            item.name()
                .is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
        });
    let (Some(helper), None) = (helpers.next(), helpers.next()) else {
        return false;
    };
    // #17066 review: a `use` that binds the name (`use crate::fwd::ignore;`,
    // `use x::y as ignore;`) may be what the test calls, with the declared
    // helper sitting unused in another module.
    if tree
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|leaf| {
            leaf.use_tree_list().is_none()
                && match leaf.rename() {
                    Some(rename) => rename
                        .name()
                        .is_some_and(|bound| bound.text().trim_start_matches("r#") == name),
                    None => leaf
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|bound| bound.text().trim_start_matches("r#") == name),
                }
        })
    {
        return false;
    }
    // #17276: a glob import may bring a forwarding `name` from another file
    // while the declared helper sits unused in some other module. Only
    // `use super::*` inside an inline module is admitted: it reads an
    // enclosing module of this same file, whose own imports are checked
    // here too.
    if tree
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|leaf| leaf.star_token().is_some() && !same_file_super_glob(&leaf))
    {
        return false;
    }
    if helper
        .syntax()
        .parent()
        .is_some_and(|parent| ast::AssocItemList::can_cast(parent.kind()))
    {
        return false;
    }
    let Some(params) = helper.param_list() else {
        return false;
    };
    if params.self_param().is_some() {
        return false;
    }
    let mut each = params.params();
    let (Some(param), None) = (each.next(), each.next()) else {
        return false;
    };
    let Some(body) = helper.body() else {
        return false;
    };
    match param.pat() {
        Some(ast::Pat::WildcardPat(_)) => true,
        Some(ast::Pat::IdentPat(pattern))
            if pattern.pat().is_none() && pattern.ref_token().is_none() =>
        {
            pattern
                .name()
                .is_some_and(|bound| !body_reads_name(&body, bound.text().trim_start_matches("r#")))
        }
        _ => false,
    }
}

/// [`Reader::body_may_bind`] over the test body text.
fn body_may_bind(body: &str, name: &str) -> bool {
    let Some(parse) = parse_body(body) else {
        return true;
    };
    let root = parse.tree();
    let pattern_binds = root
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| {
            pattern
                .name()
                .is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
        })
        .any(|pattern| {
            binding_scope(&pattern).is_none_or(|scope| calls_name(&scope.text().to_string(), name))
        });
    pattern_binds || macro_tokens_may_bind(root.syntax(), name)
}

/// #17711: the node a scoped binding `pattern` is visible in: a closure or
/// nested `fn` body for a parameter, the arm for a `match` pattern, the whole
/// `if` / `while` for a `let` condition, the whole `for` for its pattern.
/// `None` for a `let` statement or any other binding, read as visible
/// everywhere in the body.
fn binding_scope(pattern: &ast::IdentPat) -> Option<ra_ap_syntax::SyntaxNode> {
    for ancestor in pattern.syntax().ancestors().skip(1) {
        if ast::LetStmt::can_cast(ancestor.kind()) {
            return None;
        }
        if let Some(param) = ast::Param::cast(ancestor.clone()) {
            let owner = param.syntax().parent()?.parent()?;
            if let Some(closure) = ast::ClosureExpr::cast(owner.clone()) {
                return closure.body().map(|body| body.syntax().clone());
            }
            return ast::Fn::cast(owner)
                .and_then(|item| item.body())
                .map(|body| body.syntax().clone());
        }
        if ast::MatchArm::can_cast(ancestor.kind()) {
            return Some(ancestor);
        }
        if ast::LetExpr::can_cast(ancestor.kind()) {
            return ancestor.ancestors().find(|node| {
                ast::IfExpr::can_cast(node.kind()) || ast::WhileExpr::can_cast(node.kind())
            });
        }
        if let Some(each) = ast::ForExpr::cast(ancestor.clone())
            && each.pat().is_some_and(|bound| {
                bound
                    .syntax()
                    .text_range()
                    .contains_range(pattern.syntax().text_range())
            })
        {
            return Some(ancestor);
        }
        if ast::Stmt::can_cast(ancestor.kind()) || ast::Fn::can_cast(ancestor.kind()) {
            return None;
        }
    }
    None
}

/// Whether `text` calls `name`: the whole word `name` (or `r#name`) followed
/// by `(` or a `::` turbofish. A mention in a string counts too, which only
/// keeps the binding (fail closed).
fn calls_name(text: &str, name: &str) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    text.match_indices(name).any(|(start, _)| {
        let before = text[..start].strip_suffix("r#").unwrap_or(&text[..start]);
        let after = text[start + name.len()..].trim_start();
        !before.ends_with(is_ident)
            && !text[start + name.len()..].starts_with(is_ident)
            && (after.starts_with('(') || after.starts_with("::"))
    })
}

/// #17711: whether a macro's tokens inside `root` spell `name` other than as
/// a call or a field or path segment (`|ignore| ..`, `Some(ignore) =>`): the
/// tokens are not parsed, so such a spelling may bind it.
fn macro_tokens_may_bind(root: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    use ra_ap_syntax::{SyntaxKind, SyntaxToken};
    // The next (or previous) two non-trivia token kinds.
    let neighbours = |token: &SyntaxToken, forward: bool| {
        let step = |token: &SyntaxToken| {
            let mut next = if forward {
                token.next_token()
            } else {
                token.prev_token()
            };
            while let Some(found) = next.as_ref().filter(|found| found.kind().is_trivia()) {
                next = if forward {
                    found.next_token()
                } else {
                    found.prev_token()
                };
            }
            next
        };
        let first = step(token);
        let second = first.as_ref().and_then(step);
        (
            first.map(|token| token.kind()),
            second.map(|token| token.kind()),
        )
    };
    let path_separator = |pair: (Option<SyntaxKind>, Option<SyntaxKind>)| {
        matches!(
            pair,
            (Some(SyntaxKind::COLON2), _) | (Some(SyntaxKind::COLON), Some(SyntaxKind::COLON))
        )
    };
    root.descendants()
        .filter_map(ast::TokenTree::cast)
        .flat_map(|tree| {
            tree.syntax()
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .collect::<Vec<_>>()
        })
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT && token.text().trim_start_matches("r#") == name
        })
        .any(|token| {
            let after = neighbours(&token, true);
            let before = neighbours(&token, false);
            let called = after.0 == Some(SyntaxKind::L_PAREN) || path_separator(after);
            let segment = before.0 == Some(SyntaxKind::DOT) || path_separator(before);
            !called && !segment
        })
}

/// Whether `glob` is exactly `use super::*;` written inside an inline
/// `mod name { .. }` of the parsed file, so `super` is a module of that file.
pub(in crate::analysis) fn same_file_super_glob(glob: &ast::UseTree) -> bool {
    let plain_super = glob.path().is_some_and(|path| {
        path.qualifier().is_none()
            && path
                .segment()
                .is_some_and(|segment| segment.super_token().is_some())
    });
    let whole_use = glob
        .syntax()
        .parent()
        .is_some_and(|parent| ast::Use::can_cast(parent.kind()));
    plain_super
        && whole_use
        && glob
            .syntax()
            .ancestors()
            .filter_map(ast::Module::cast)
            .next()
            .is_some_and(|module| module.item_list().is_some())
}

/// Whether `body` mentions `name` anywhere but a discarding statement. A
/// macro's tokens (format strings included) count as a read.
fn body_reads_name(body: &ast::BlockExpr, name: &str) -> bool {
    let in_macro = body
        .syntax()
        .descendants()
        .filter_map(ast::TokenTree::cast)
        .any(|tree| contains_as_whole_word(&tree.syntax().text().to_string(), name));
    in_macro
        || body
            .syntax()
            .descendants()
            .filter_map(ast::NameRef::cast)
            .filter(|reference| reference.text().trim_start_matches("r#") == name)
            .any(|reference| !is_discarded_read(&reference))
}

/// Whether `reference` is the whole of a bare path expression whose value a
/// statement drops: `let _ = v;`, `_ = v;` or `v;`.
fn is_discarded_read(reference: &ast::NameRef) -> bool {
    let Some(segment) = reference.syntax().parent().and_then(ast::PathSegment::cast) else {
        return false;
    };
    let path = segment.parent_path();
    if path.qualifier().is_some() {
        return false;
    }
    let Some(expr) = path.syntax().parent().and_then(ast::PathExpr::cast) else {
        return false;
    };
    let Some(parent) = expr.syntax().parent() else {
        return false;
    };
    if let Some(statement) = ast::LetStmt::cast(parent.clone()) {
        return matches!(statement.pat(), Some(ast::Pat::WildcardPat(_)))
            && statement.let_else().is_none()
            && statement
                .initializer()
                .is_some_and(|initializer| initializer.syntax() == expr.syntax());
    }
    if let Some(statement) = ast::ExprStmt::cast(parent.clone()) {
        return statement
            .expr()
            .is_some_and(|value| value.syntax() == expr.syntax());
    }
    if let Some(assignment) = ast::BinExpr::cast(parent) {
        return matches!(
            assignment.op_kind(),
            Some(ast::BinaryOp::Assignment { op: None })
        ) && matches!(assignment.lhs(), Some(ast::Expr::UnderscoreExpr(_)))
            && assignment
                .rhs()
                .is_some_and(|value| value.syntax() == expr.syntax())
            && assignment
                .syntax()
                .parent()
                .is_some_and(|statement| ast::ExprStmt::can_cast(statement.kind()));
    }
    false
}

/// `text` parsed as one expression.
pub(super) fn parse_expression(text: &str) -> Option<ast::Expr> {
    let wrapped = format!("fn ripr_operand() {{ let _ = {text}\n; }}");
    let parse = parse_clean_source_file_memoized(&wrapped)?;
    parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()
}

/// The test body as a source file: the whole `fn` item, or its statements
/// wrapped in one.
fn parse_body(body: &str) -> Option<ra_ap_syntax::Parse<ra_ap_syntax::SourceFile>> {
    parse_clean_source_file_memoized(body)
        .or_else(|| parse_clean_source_file_memoized(&format!("fn ripr_body() {{\n{body}\n}}")))
}

#[cfg(test)]
mod tests;
