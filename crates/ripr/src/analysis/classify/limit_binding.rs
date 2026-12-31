//! #21263: an added call whose value only decides a condition or a capacity.
//!
//! ```text
//! let max = v
//!     .len()
//!     .saturating_mul(64);
//! if v.len() > max { return None; }
//! ```
//!
//! A `call_deletion` probe on `.saturating_mul(64)` is confirmed by any
//! whole-object equality, since such an equality may capture the state a call
//! leaves behind. This call leaves none: it gives a number, and the number is
//! only compared. A test notices the call gone where the comparison turns the
//! other way, which an equality on the returned object does not show. The same
//! `let` on one line reads `infection_unknown` for this reason (#3294).
//!
//! Only calls that are known to give a value and write nothing count, and only
//! a local that is bound once in the function and used in nothing but
//! comparisons that a condition makes, or as the capacity of a new collection.
//!
//! `list.reserve(9);` on a standard collection the function made is the same:
//! it changes a capacity, which no comparison of the contents shows. So is
//! `Vec::with_capacity(n)` changed to `Vec::with_capacity(n + 1)` (#21272).

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize, ast,
    ast::{ArithOp, BinaryOp, HasArgList, HasName},
};

/// Methods of numbers, collections and options that give a value and change
/// nothing.
const VALUE_METHODS: &[&str] = &[
    "abs",
    "abs_diff",
    "capacity",
    "checked_add",
    "checked_div",
    "checked_mul",
    "checked_next_power_of_two",
    "checked_rem",
    "checked_sub",
    "clamp",
    "count_ones",
    "div_ceil",
    "div_euclid",
    "ilog2",
    "isqrt",
    "leading_zeros",
    "len",
    "max",
    "min",
    "next_multiple_of",
    "next_power_of_two",
    "pow",
    "rem_euclid",
    "saturating_add",
    "saturating_mul",
    "saturating_pow",
    "saturating_sub",
    "trailing_zeros",
    "unwrap_or",
    "unwrap_or_default",
    "wrapping_add",
    "wrapping_mul",
    "wrapping_sub",
];

/// A call that only sets a limit or a capacity.
pub(in crate::analysis) struct LimitCall {
    /// The owner's text without the call.
    pub(in crate::analysis) without: String,
    /// Whether the call sets nothing but a capacity, so that no test without a
    /// `.capacity()` notices it gone.
    pub(in crate::analysis) room_only: bool,
}

/// The call of `probe`, when it only sets a limit or a capacity.
pub(in crate::analysis) fn limit_call(probe: &Probe, owner: &FunctionSummary) -> Option<LimitCall> {
    if probe.family != ProbeFamily::CallDeletion {
        return None;
    }
    let body = owner.body.as_str();
    let at = first_on_the_line(probe, owner)?;
    let is_link = body.get(usize::from(at)..)?.starts_with('.');
    let parse = parse_clean_source_file_memoized(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let block = function.body()?;
    let (taken, room_only) = if is_link {
        limit_link(&function, &block, at)?
    } else {
        (reserving_statement(&block, at)?, true)
    };
    let mut without = body.to_string();
    without.replace_range(usize::from(taken.start())..usize::from(taken.end()), "");
    Some(LimitCall { without, room_only })
}

/// The owner's text without the call that `probe` asks about, when that call is
/// a link of a chain on its own line (`.min(1000)`) and one of the methods that
/// give a value and leave nothing behind.
pub(in crate::analysis) fn without_value_link(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<String> {
    if probe.family != ProbeFamily::CallDeletion {
        return None;
    }
    let body = owner.body.as_str();
    let at = first_on_the_line(probe, owner)?;
    let parse = parse_clean_source_file_memoized(body)?;
    let taken = link_text(&value_link(parse.tree().syntax(), at)?)?;
    let mut without = body.to_string();
    without.replace_range(usize::from(taken.start())..usize::from(taken.end()), "");
    Some(without)
}

/// Where the first letter of the probe's line stands in the owner's text.
fn first_on_the_line(probe: &Probe, owner: &FunctionSummary) -> Option<TextSize> {
    let body = owner.body.as_str();
    let line = probe.location.line.checked_sub(owner.start_line)?;
    let start: usize = body.split_inclusive('\n').take(line).map(str::len).sum();
    let text = body.get(start..)?.lines().next()?;
    TextSize::try_from(start + text.len() - text.trim_start().len()).ok()
}

/// The call of a method that only gives a value whose dot stands at `at`.
fn value_link(inside: &SyntaxNode, at: TextSize) -> Option<ast::MethodCallExpr> {
    inside
        .descendants()
        .filter_map(ast::MethodCallExpr::cast)
        .find(|call| {
            call.dot_token()
                .is_some_and(|token| token.text_range().start() == at)
        })
        .filter(|call| {
            call.name_ref()
                .is_some_and(|name| VALUE_METHODS.contains(&&*name.text()))
        })
}

/// From the end of the receiver to the end of the call.
fn link_text(call: &ast::MethodCallExpr) -> Option<TextRange> {
    let receiver = call.receiver()?.syntax().text_range();
    Some(TextRange::new(
        receiver.end(),
        call.syntax().text_range().end(),
    ))
}

/// Whether some call in `expression` is spelled less often in `current` than in
/// `old` (#21474).
pub(in crate::analysis) fn loses_a_call(expression: &str, old: &str, current: &str) -> bool {
    let (old, current) = (
        mask_comments_and_strings(old),
        mask_comments_and_strings(current),
    );
    let count = |text: &str, name: &str| {
        text.split(|character: char| !character.is_alphanumeric() && character != '_')
            .filter(|word| *word == name)
            .count()
    };
    super::reveal::called_names(expression)
        .iter()
        .any(|name| count(&old, name) > count(&current, name))
}

/// Whether `current` spells some call of `expression` more often than `old`
/// (#21675). One inside the arguments of another does not count: the diff that
/// makes `buf.push(c)` into `buf.push(c.to_ascii_uppercase())` leaves the
/// `push` that the probe asks about on both versions. `Some(..)` runs nothing,
/// so what it holds counts.
pub(in crate::analysis) fn adds_a_call(expression: &str, old: &str, current: &str) -> bool {
    loses_a_call(&without_arguments(expression), current, old)
}

/// `expression` without what the calls of its functions and methods are given.
fn without_arguments(expression: &str) -> String {
    let mut kept = String::new();
    // For each open parenthesis, whether what it holds is left out.
    let mut open: Vec<bool> = Vec::new();
    for letter in mask_comments_and_strings(expression).chars() {
        if letter == ')' {
            open.pop();
        }
        if !open.contains(&true) {
            kept.push(letter);
        }
        if letter == '(' {
            let callee = kept.trim_end_matches('(').trim_end();
            let name = callee
                .rsplit(|letter: char| !letter.is_alphanumeric() && letter != '_')
                .next()
                .unwrap_or_default();
            open.push(
                callee.ends_with('>')
                    || name
                        .chars()
                        .next()
                        .is_some_and(|first| first.is_lowercase() || first == '_'),
            );
        }
    }
    kept
}

/// Where the link of a method chain that starts at `at` stands, when the chain
/// is the initializer of a local that only sets a limit, and whether that limit
/// is always a capacity.
fn limit_link(
    function: &ast::Fn,
    block: &ast::BlockExpr,
    at: TextSize,
) -> Option<(TextRange, bool)> {
    let call = value_link(block.syntax(), at)?;
    let binding = bound_by(&call)?;
    let ast::Pat::IdentPat(pattern) = binding.pat()? else {
        return None;
    };
    if pattern.pat().is_some()
        || pattern.mut_token().is_some()
        || pattern.ref_token().is_some()
        || binding.let_else().is_some()
    {
        return None;
    }
    let room_only = only_sets_a_limit(function, &pattern)?;
    Some((link_text(&call)?, room_only))
}

/// Where the statement `list.reserve(9);` at `at` stands, when `list` is a
/// standard collection the block made: the call changes its capacity, which no
/// comparison of its contents shows.
fn reserving_statement(block: &ast::BlockExpr, at: TextSize) -> Option<TextRange> {
    let statement = block
        .syntax()
        .descendants()
        .filter_map(ast::ExprStmt::cast)
        .find(|statement| statement.syntax().text_range().start() == at)?;
    let ast::Expr::MethodCallExpr(call) = statement.expr()? else {
        return None;
    };
    if !matches!(
        call.name_ref()?.text(),
        "reserve" | "reserve_exact" | "shrink_to_fit" | "shrink_to"
    ) {
        return None;
    }
    let ast::Expr::PathExpr(list) = call.receiver()? else {
        return None;
    };
    let name = list.syntax().text().to_string();
    let mut bindings = block
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pattern| pattern.name().is_some_and(|bound| bound.text() == name));
    let (Some(binding), None) = (bindings.next(), bindings.next()) else {
        return None;
    };
    let made = ast::LetStmt::cast(binding.syntax().parent()?)?.initializer()?;
    is_a_new_collection(&made).then(|| statement.syntax().text_range())
}

/// `Vec::new()`, `String::with_capacity(4)`, `vec![1]` or `items.to_vec()`.
fn is_a_new_collection(made: &ast::Expr) -> bool {
    match made {
        ast::Expr::CallExpr(call) => call.expr().is_some_and(|callee| {
            let callee = callee.syntax().text().to_string();
            callee.split_once("::").is_some_and(|(of, make)| {
                matches!(of, "Vec" | "String" | "VecDeque" | "HashMap" | "HashSet")
                    && matches!(make, "new" | "with_capacity" | "from")
            })
        }),
        ast::Expr::MacroExpr(made) => made
            .macro_call()
            .and_then(|call| call.path())
            .is_some_and(|path| path.syntax().text() == "vec"),
        ast::Expr::MethodCallExpr(call) => call
            .name_ref()
            .is_some_and(|name| matches!(name.text(), "to_vec" | "to_string")),
        _ => false,
    }
}

/// The standard collections and the crates' that follow them, by the name of
/// the type.
const COLLECTIONS: &[&str] = &[
    "BinaryHeap",
    "BytesMut",
    "HashMap",
    "HashSet",
    "IndexMap",
    "IndexSet",
    "OsString",
    "PathBuf",
    "SmallVec",
    "String",
    "Vec",
    "VecDeque",
];

/// Where these types come from.
fn is_a_collection_crate(name: &str) -> bool {
    matches!(
        name,
        "std" | "alloc" | "hashbrown" | "bytes" | "indexmap" | "smallvec"
    )
}

/// Whether `source` imports one of these names from anywhere else
/// (`use ring::Vec;`), where it may be another type.
fn imports_a_collection(source: &str) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|leaf| {
            leaf.path()
                .and_then(|path| path.segment()?.name_ref())
                .is_some_and(|name| COLLECTIONS.contains(&name.text()))
        })
        .any(|leaf| !comes_from_a_collection_crate(&leaf))
}

/// `use super::*;` in an inline module takes the names of the same file.
fn names_its_own_file(leaf: &ast::UseTree) -> bool {
    leaf.path()
        .is_some_and(|path| path.syntax().text() == "super")
        && leaf
            .syntax()
            .ancestors()
            .any(|around| ast::Module::can_cast(around.kind()))
}

fn comes_from_a_collection_crate(leaf: &ast::UseTree) -> bool {
    leaf.syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .last()
        .and_then(|root| root.path()?.first_segment()?.name_ref())
        .is_some_and(|root| is_a_collection_crate(root.text()))
}

/// Whether `source` declares a type of its own under one of these names, or
/// imports one that may be.
pub(in crate::analysis) fn declares_a_collection(source: &str) -> bool {
    if COLLECTIONS.iter().any(|name| source.contains(name)) && imports_a_collection(source) {
        return true;
    }
    spells_a_collection_type(source)
}

/// Whether `source` takes every public name of some module but the standard
/// ones (`use ring::*;`), and so may take a collection's name from it.
pub(in crate::analysis) fn imports_every_name(source: &str) -> bool {
    source.contains("::*")
        && parse_clean_source_file_memoized(source).is_none_or(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::UseTree::cast)
                .filter(|leaf| leaf.star_token().is_some() && !names_its_own_file(leaf))
                .any(|leaf| !comes_from_a_collection_crate(&leaf))
        })
}

/// Whether `source` declares a type or an alias under one of these names.
pub(in crate::analysis) fn spells_a_collection_type(source: &str) -> bool {
    let mut words = source
        .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .filter(|word| !word.is_empty());
    let mut declares = false;
    words.any(|word| {
        let named = declares && COLLECTIONS.contains(&word);
        declares = matches!(word, "struct" | "enum" | "type" | "as");
        named
    })
}

/// #21272: whether `before` and `after` differ, and only in how much room a
/// new collection reserves: `Vec::with_capacity(n)` for
/// `Vec::with_capacity(n + 1)`.
pub(in crate::analysis) fn only_a_capacity_changes(before: &str, after: &str) -> bool {
    before != after
        && without_capacities(before)
            .zip(without_capacities(after))
            .is_some_and(|(before, after)| before == after)
}

/// The text with each capacity taken out, when it has one.
fn without_capacities(text: &str) -> Option<String> {
    let parse = parse_clean_source_file_memoized(text)?;
    let mut taken: Vec<TextRange> = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter_map(|call| {
            let ast::Expr::PathExpr(callee) = call.expr()? else {
                return None;
            };
            let path = callee.path()?;
            let of = path.qualifier()?.segment()?.name_ref()?;
            // `ring::Vec::with_capacity(n)` may be another type's.
            if let Some(from) = path.qualifier()?.qualifier()
                && !is_a_collection_crate(from.first_segment()?.name_ref()?.text())
            {
                return None;
            }
            let room = call.arg_list()?.args().next()?;
            (matches!(
                path.segment()?.name_ref()?.text(),
                "with_capacity" | "with_capacity_and_hasher"
            ) && COLLECTIONS.contains(&of.text())
                && cannot_fail(&room))
            .then(|| room.syntax().text_range())
        })
        .collect();
    // No capacity holds another: `cannot_fail` refuses a call in one.
    taken.sort_by_key(|range| range.start());
    let mut rest = text.to_string();
    for range in taken.iter().rev() {
        rest.replace_range(usize::from(range.start())..usize::from(range.end()), "");
    }
    (!taken.is_empty()).then_some(rest)
}

/// Whether the capacity is a sum or product of names, numbers and values that
/// methods such as `len` give. `n - 1` panics for zero and a function call may do anything, which a
/// test can notice.
fn cannot_fail(room: &ast::Expr) -> bool {
    match room {
        ast::Expr::Literal(_) | ast::Expr::PathExpr(_) => true,
        ast::Expr::FieldExpr(field) => field.expr().is_some_and(|of| cannot_fail(&of)),
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| cannot_fail(&inner)),
        ast::Expr::CastExpr(cast) => cast.expr().is_some_and(|inner| cannot_fail(&inner)),
        ast::Expr::BinExpr(both) => {
            matches!(
                both.op_kind(),
                Some(BinaryOp::ArithOp(ArithOp::Add | ArithOp::Mul))
            ) && both.lhs().is_some_and(|side| cannot_fail(&side))
                && both.rhs().is_some_and(|side| cannot_fail(&side))
        }
        ast::Expr::MethodCallExpr(call) => {
            call.name_ref().is_some_and(|name| {
                matches!(
                    name.text(),
                    "abs_diff" | "len" | "max" | "min" | "unwrap_or" | "unwrap_or_default"
                ) || name.text().starts_with("saturating_")
                    || name.text().starts_with("wrapping_")
            }) && call.receiver().is_some_and(|of| cannot_fail(&of))
                && call
                    .arg_list()
                    .is_some_and(|args| args.args().all(|arg| cannot_fail(&arg)))
        }
        _ => false,
    }
}

/// The `let` whose initializer is the method chain `call` is a link of.
fn bound_by(call: &ast::MethodCallExpr) -> Option<ast::LetStmt> {
    let mut link = call.clone();
    loop {
        let parent = link.syntax().parent()?;
        if let Some(binding) = ast::LetStmt::cast(parent.clone()) {
            return Some(binding);
        }
        let next = ast::MethodCallExpr::cast(parent)?;
        if next.receiver()?.syntax() != link.syntax()
            || !VALUE_METHODS.contains(&next.name_ref()?.text())
        {
            return None;
        }
        link = next;
    }
}

/// Whether every later mention of the local is a capacity, when each is one a
/// returned value does not show and there is one.
fn only_sets_a_limit(function: &ast::Fn, pattern: &ast::IdentPat) -> Option<bool> {
    let name = pattern.name()?;
    let declared = name.syntax().text_range();
    let uses = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT
                && token.text() == name.text()
                && token.text_range() != declared
                && !names_a_member(token)
        })
        .map(|token| limits(&token))
        .collect::<Option<Vec<_>>>()?;
    // A text that captures the local (`"{max}"`) shows it.
    let captured = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| {
            token.kind() == SyntaxKind::STRING
                && token.text().contains(&format!("{{{}", name.text()))
        });
    (!uses.is_empty() && !captured).then(|| uses.iter().all(|of| *of == Limit::Room))
}

/// Whether the name is a method's or a field's, as in `n.max(1)` beside a local
/// `max`.
fn names_a_member(token: &SyntaxToken) -> bool {
    token
        .parent()
        .filter(|name| ast::NameRef::can_cast(name.kind()))
        .and_then(|name| name.parent())
        .is_some_and(|around| {
            ast::MethodCallExpr::can_cast(around.kind()) || ast::FieldExpr::can_cast(around.kind())
        })
}

/// What a mention of a limit does.
#[derive(PartialEq)]
enum Limit {
    /// It is a side of a comparison in an `if` or `while` condition.
    Condition,
    /// It is the capacity of a new collection.
    Room,
}

fn limits(token: &SyntaxToken) -> Option<Limit> {
    let path = token.parent_ancestors().find_map(ast::PathExpr::cast)?;
    if path.syntax().text() != token.text() {
        return None;
    }
    let mut node = path.syntax().clone();
    while let Some(parent) = node.parent().filter(|parent| {
        ast::ParenExpr::can_cast(parent.kind()) || ast::CastExpr::can_cast(parent.kind())
    }) {
        node = parent;
    }
    let around = node.parent()?;
    if let Some(list) = ast::ArgList::cast(around.clone()) {
        return list
            .syntax()
            .parent()
            .and_then(ast::CallExpr::cast)
            .and_then(|call| call.expr())
            .is_some_and(|callee| {
                matches!(
                    callee.syntax().text().to_string().as_str(),
                    "Vec::with_capacity"
                        | "String::with_capacity"
                        | "HashMap::with_capacity"
                        | "HashSet::with_capacity"
                        | "VecDeque::with_capacity"
                )
            })
            .then_some(Limit::Room);
    }
    ast::BinExpr::cast(around)
        .filter(|compare| matches!(compare.op_kind(), Some(BinaryOp::CmpOp(_))))
        .filter(|compare| decides(compare.syntax()))
        .map(|_| Limit::Condition)
}

/// Whether the comparison is the condition of an `if` or a `while`, or an
/// operand of `&&`, `||` or `!` in one.
fn decides(compare: &SyntaxNode) -> bool {
    let mut node = compare.clone();
    while let Some(parent) = node.parent() {
        let condition = ast::IfExpr::cast(parent.clone())
            .and_then(|branch| branch.condition())
            .or_else(|| ast::WhileExpr::cast(parent.clone()).and_then(|repeat| repeat.condition()));
        if let Some(condition) = condition {
            return condition.syntax() == &node;
        }
        let logical = ast::BinExpr::cast(parent.clone())
            .is_some_and(|join| matches!(join.op_kind(), Some(BinaryOp::LogicOp(_))));
        if !logical
            && !ast::ParenExpr::can_cast(parent.kind())
            && !ast::PrefixExpr::can_cast(parent.kind())
        {
            return false;
        }
        node = parent;
    }
    false
}
