//! An exact error pin on a changed guard that only returns that error.
//!
//! `if grams > 30_000 { return Err(QuoteError::TooHeavy); }` changes behavior
//! at `30_000` by returning, or not returning, one error value. A test that
//! asserts `quote(30_000)` gives exactly that error notices the change, but an
//! error-variant assertion is not a value assertion, so the shared kind rule
//! refuses it for every predicate seam and the repair loop could never close
//! such a guard (#20645). This module admits that one shape.
//!
//! The pin tells the two sides of the comparison apart only when the owner
//! cannot produce the same error once the guard is not taken. That is read in
//! one of two ways, and refused otherwise:
//!
//! - every other exit of the owner is written out as `Ok(..)` or as an `Err`
//!   of another variant (or another message), with no `?` and no macro; or
//! - the variant belongs to an enum of this workspace, the guard is the only
//!   place that constructs it for the owner, and no name the owner's code
//!   uses leads back to the owner. That search follows names, so it does not
//!   see an import rename (`use self::check as again`), a function held in a
//!   `const` or `static` table, or an operator or `Iterator` impl that calls
//!   the owner.
//!
//! The asserted call must also be the owner's: a method of the same name on
//! another type is another function.
//!
//! Whether the asserted call uses the boundary input stays with the same-test
//! pairing in `boundary_oracle_paired`.

use super::{
    FunctionSummary, OracleFact, OracleKind, RepoSeam, RustIndex, SeamKind, TestSummary,
    error_variant_payload_matches, oracle_names_error_variant, oracle_string_payload_literal_sets,
};
use crate::analysis::classify::{path_qualified_call_types, receivers_are_entry_type};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionImplContext;
use crate::analysis::rust_index::is_test_file;
use crate::analysis::syntax::{
    module_attributes_require_test, parse_clean_source_file, parse_clean_source_file_memoized,
};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasName},
};
use std::collections::{BTreeMap, BTreeSet};

/// The error one exit of the owner returns, as written there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ReturnedError {
    /// `Err(QuoteError::TooHeavy)`, bare or with a payload.
    Variant { path: String, name: String },
    /// `Err("parcel is too heavy".to_string())` and its plain spellings.
    Message(String),
    /// `Err(404)`, `Err(9u16)`, and other typed numeric error payloads (#21847).
    Numeric(String),
}

/// How often production code constructs one enum variant, by its name.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::analysis) struct VariantSites {
    /// Expressions that name the variant.
    constructions: usize,
    /// Enum declarations of a variant with that name.
    declarations: usize,
    /// A site this reading cannot follow: a macro, a rename, an attribute.
    opaque: bool,
}

/// Whether `oracle` is an exact pin of the only error the guard of `seam`
/// returns, so taking or not taking that guard changes what it reads.
pub(super) fn admits(
    seam: &RepoSeam,
    oracle: &OracleFact,
    test: &TestSummary,
    owner: Option<&FunctionSummary>,
    index: &RustIndex,
) -> bool {
    if seam.kind() != SeamKind::PredicateBoundary
        || !matches!(oracle.kind, OracleKind::ExactErrorVariant)
    {
        return false;
    }
    let Some(owner) = owner
        .filter(|owner| owner.file == seam.file() && owner.id.0.replace('\\', "/") == seam.owner())
    else {
        return false;
    };
    if !test_calls_are_the_owners(test, owner, index)
        // `Ok(_) | Err(E::V)` also passes when the guard is not taken.
        || mask_comments_and_strings(&oracle.text).contains('|')
    {
        return false;
    }
    Guard::read(seam.expression(), owner)
        .iter()
        .any(|guard| guard.is_pinned_by(oracle, owner, index))
}

/// One error arm of the changed comparison.
pub(super) struct Guard {
    item: ast::Fn,
    /// The returned expression, `Err(..)`, and its text.
    exit: SyntaxNode,
    arm: String,
    error: ReturnedError,
}

impl Guard {
    /// The arms that only return an error, of the one `if` in `owner` whose
    /// whole condition is the comparison `expression`.
    fn read(expression: &str, owner: &FunctionSummary) -> Vec<Self> {
        Self::arms(expression, owner).unwrap_or_default()
    }

    fn arms(expression: &str, owner: &FunctionSummary) -> Option<Vec<Self>> {
        let tree = parse_clean_source_file_memoized(&owner.body)?.tree();
        let mut items = tree.syntax().descendants().filter_map(ast::Fn::cast);
        let (Some(item), None) = (items.next(), items.next()) else {
            return None;
        };
        let wanted = without_whitespace(expression);
        let mut matching = item
            .syntax()
            .descendants()
            .filter_map(ast::IfExpr::cast)
            .filter(|branch| {
                branch.condition().is_some_and(|condition| {
                    is_comparison(&condition)
                        && without_whitespace(&condition.syntax().text().to_string()) == wanted
                })
            });
        let (Some(branch), None) = (matching.next(), matching.next()) else {
            return None;
        };
        let body = item.body()?;
        if !runs_once_per_call(branch.syntax(), body.syntax()) {
            return None;
        }
        let tails = tail_exits(&item)?;
        let otherwise = match branch.else_branch() {
            Some(ast::ElseBranch::Block(block)) => Some(block),
            _ => None,
        };
        let arms = [branch.then_branch(), otherwise]
            .into_iter()
            .flatten()
            .filter_map(|block| only_expression(&block))
            .filter_map(|expression| match expression {
                ast::Expr::ReturnExpr(returned) => returned.expr(),
                tail => tails
                    .iter()
                    .any(|exit| exit.syntax() == tail.syntax())
                    .then_some(tail),
            })
            .filter_map(|exit| {
                Some(Self {
                    error: returned_error(&exit)?,
                    arm: exit.syntax().text().to_string(),
                    exit: exit.syntax().clone(),
                    item: item.clone(),
                })
            })
            .collect();
        Some(arms)
    }

    fn is_pinned_by(
        &self,
        oracle: &OracleFact,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> bool {
        match &self.error {
            ReturnedError::Variant { path, name } => {
                oracle_names_error_variant(&oracle.text, path)
                    && error_variant_payload_matches(&self.arm, &oracle.text)
                    && (self.other_exits_differ() || self.is_only_source_of(name, owner, index))
            }
            ReturnedError::Message(message) => {
                oracle_string_payload_literal_sets(&oracle.text)
                    .iter()
                    .any(|literals| literals.as_slice() == std::slice::from_ref(message))
                    && self.other_exits_differ()
            }
            ReturnedError::Numeric(literal) => {
                use crate::analysis::classify::numeric_err_literals_equal;
                oracle_err_numeric_literal(&oracle.text)
                    .is_some_and(|oracle| numeric_err_literals_equal(literal, &oracle))
                    && self.other_exits_differ()
            }
        }
    }

    /// Every exit besides the guard's own is written out in the owner and
    /// returns something else.
    fn other_exits_differ(&self) -> bool {
        let Some(tails) = tail_exits(&self.item) else {
            return false;
        };
        if self.item.syntax().descendants().any(|node| {
            ast::TryExpr::can_cast(node.kind())
                || ast::MacroCall::can_cast(node.kind())
                || ast::MacroExpr::can_cast(node.kind())
        }) {
            return false;
        }
        let returns = self
            .item
            .syntax()
            .descendants()
            .filter_map(ast::ReturnExpr::cast)
            .map(|returned| returned.expr());
        returns
            .chain(tails.into_iter().map(Some))
            .all(|exit| match exit {
                None => false,
                Some(exit) if exit.syntax() == &self.exit => true,
                Some(ast::Expr::ReturnExpr(_)) => true,
                Some(exit) => {
                    is_ok_call(&exit)
                        || returned_error(&exit).is_some_and(|error| differs(&error, &self.error))
                }
            })
    }

    /// Only this guard constructs the variant for the owner, so an `Err` that
    /// comes back without the guard cannot be the pinned one.
    fn is_only_source_of(&self, name: &str, owner: &FunctionSummary, index: &RustIndex) -> bool {
        let memos = &index.call_identity_memos;
        let sites = memos
            .error_variant_sites
            .get_or_build(&name.to_string(), || variant_sites(name, index));
        *sites
            == VariantSites {
                constructions: 1,
                declarations: 1,
                opaque: false,
            }
            // A second pass through the owner takes the guard at another input.
            && !*memos
                .owner_reentry
                .get_or_build(&owner.id.0, || reenters_owner(owner, index))
    }
}

fn differs(other: &ReturnedError, guard: &ReturnedError) -> bool {
    match (other, guard) {
        // Compared by final name: `Self::V` and `E::V` are one variant.
        (ReturnedError::Variant { name: other, .. }, ReturnedError::Variant { name, .. }) => {
            other != name
        }
        (ReturnedError::Message(other), ReturnedError::Message(message)) => other != message,
        (ReturnedError::Numeric(other), ReturnedError::Numeric(literal)) => {
            use crate::analysis::classify::numeric_err_literals_differ;
            numeric_err_literals_differ(other, literal)
        }
        // Beside a number, a path such as `Err(NOT_FOUND)` is a constant that
        // may hold the same number.
        _ => false,
    }
}

fn without_whitespace(text: &str) -> String {
    text.split_whitespace().collect()
}

fn is_comparison(condition: &ast::Expr) -> bool {
    matches!(condition, ast::Expr::BinExpr(binary)
        if matches!(binary.op_kind(), Some(ast::BinaryOp::CmpOp(_))))
}

/// Whether `node` sits in the owner's own control flow, outside any loop,
/// closure or async block, where a later pass could reach the same guard.
fn runs_once_per_call(node: &SyntaxNode, body: &SyntaxNode) -> bool {
    node.ancestors()
        .skip(1)
        .take_while(|ancestor| ancestor != body)
        .all(|ancestor| match ancestor.kind() {
            SyntaxKind::STMT_LIST
            | SyntaxKind::EXPR_STMT
            | SyntaxKind::IF_EXPR
            | SyntaxKind::MATCH_EXPR
            | SyntaxKind::MATCH_ARM
            | SyntaxKind::MATCH_ARM_LIST => true,
            SyntaxKind::BLOCK_EXPR => ast::BlockExpr::cast(ancestor).is_some_and(is_plain_block),
            _ => false,
        })
}

fn is_plain_block(block: ast::BlockExpr) -> bool {
    block.modifier().is_none()
}

/// The single expression of `{ return Err(..); }` or `{ Err(..) }`.
fn only_expression(block: &ast::BlockExpr) -> Option<ast::Expr> {
    if !is_plain_block(block.clone()) {
        return None;
    }
    let list = block.stmt_list()?;
    let mut statements = list.statements();
    match (statements.next(), statements.next(), list.tail_expr()) {
        (None, None, Some(tail)) => Some(tail),
        (Some(ast::Stmt::ExprStmt(statement)), None, None) => {
            // Only a `return` leaves through a statement.
            statement
                .expr()
                .filter(|expression| matches!(expression, ast::Expr::ReturnExpr(_)))
        }
        _ => None,
    }
}

/// The expressions the owner's body evaluates to, through `if`, `match` and
/// plain blocks. `None` when the body ends in a shape not read here.
fn tail_exits(item: &ast::Fn) -> Option<Vec<ast::Expr>> {
    let mut exits = Vec::new();
    collect_block_tail(&item.body()?, &mut exits)?;
    Some(exits)
}

fn collect_block_tail(block: &ast::BlockExpr, exits: &mut Vec<ast::Expr>) -> Option<()> {
    if !is_plain_block(block.clone()) {
        return None;
    }
    // A block without a tail in a `Result` function leaves by `return`.
    block
        .stmt_list()?
        .tail_expr()
        .map_or(Some(()), |tail| collect_tail(tail, exits))
}

fn collect_tail(tail: ast::Expr, exits: &mut Vec<ast::Expr>) -> Option<()> {
    match tail {
        ast::Expr::BlockExpr(block) => collect_block_tail(&block, exits),
        ast::Expr::IfExpr(branch) => {
            collect_block_tail(&branch.then_branch()?, exits)?;
            match branch.else_branch()? {
                ast::ElseBranch::Block(block) => collect_block_tail(&block, exits),
                ast::ElseBranch::IfExpr(next) => collect_tail(ast::Expr::IfExpr(next), exits),
            }
        }
        ast::Expr::MatchExpr(matched) => {
            for arm in matched.match_arm_list()?.arms() {
                collect_tail(arm.expr()?, exits)?;
            }
            Some(())
        }
        leaf => {
            exits.push(leaf);
            Some(())
        }
    }
}

/// The one argument of a bare `Ok(..)` or `Err(..)` call.
fn result_payload(expression: &ast::Expr, constructor: &str) -> Option<ast::Expr> {
    let ast::Expr::CallExpr(call) = expression else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    if callee.syntax().text() != constructor {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    match (arguments.next(), arguments.next()) {
        (Some(payload), None) => Some(payload),
        _ => None,
    }
}

fn is_ok_call(expression: &ast::Expr) -> bool {
    result_payload(expression, "Ok").is_some()
}

/// The error `expression` returns, when it is a written-out `Err(..)`.
fn returned_error(expression: &ast::Expr) -> Option<ReturnedError> {
    let payload = result_payload(expression, "Err")?;
    if let Some(message) = plain_message(&payload) {
        return Some(ReturnedError::Message(message));
    }
    if let Some(literal) = numeric_literal_text(&payload) {
        return Some(ReturnedError::Numeric(literal));
    }
    let path = match payload {
        ast::Expr::PathExpr(path) => path.path()?,
        ast::Expr::RecordExpr(record) => record.path()?,
        ast::Expr::CallExpr(call) => match call.expr()? {
            ast::Expr::PathExpr(path) => path.path()?,
            _ => return None,
        },
        _ => return None,
    };
    // `E::Variant`: a constant (`E::DEFAULT`) or a constructor function
    // (`E::new(..)`) may stand for any variant.
    path.qualifier()?;
    let name = path.segment()?.name_ref()?.text().to_string();
    let name = name.trim_start_matches("r#").to_string();
    if !name.starts_with(|first: char| first.is_ascii_uppercase())
        || (name.len() > 1 && !name.contains(|ch: char| ch.is_ascii_lowercase()))
    {
        return None;
    }
    Some(ReturnedError::Variant {
        path: without_whitespace(&path.syntax().text().to_string()),
        name,
    })
}

/// A decimal or suffixed integer literal as written (`404`, `9u16`, `-1i32`).
fn numeric_literal_text(expression: &ast::Expr) -> Option<String> {
    use crate::analysis::classify::numeric_err_literal_parseable;
    let text = match expression {
        ast::Expr::Literal(_) => without_whitespace(&expression.syntax().text().to_string()),
        ast::Expr::PrefixExpr(prefix) if matches!(prefix.op_kind(), Some(ast::UnaryOp::Neg)) => {
            let inner = numeric_literal_text(&prefix.expr()?)?;
            format!("-{inner}")
        }
        _ => return None,
    };
    numeric_err_literal_parseable(&text).then_some(text)
}

/// The numeric payload an assertion such as `assert_eq!(next(7), Err(404))` pins.
pub(super) fn oracle_err_numeric_literal(oracle_text: &str) -> Option<String> {
    use crate::analysis::classify::error_result_payload_numeric_literals;
    match error_result_payload_numeric_literals(oracle_text).as_slice() {
        [only] => Some(only.clone()),
        // Two numbers in one assertion: ripr can't say which one this call pins.
        _ => None,
    }
}

/// `"text"`, `"text".to_string()`, `.to_owned()`, `.into()` and
/// `String::from("text")`.
fn plain_message(payload: &ast::Expr) -> Option<String> {
    let literal = match payload {
        ast::Expr::Literal(_) => payload.clone(),
        ast::Expr::MethodCallExpr(call)
            if call
                .arg_list()
                .is_some_and(|list| list.args().next().is_none())
                && call.name_ref().is_some_and(|name| {
                    matches!(name.text(), "to_string" | "to_owned" | "into")
                }) =>
        {
            call.receiver()?
        }
        ast::Expr::CallExpr(call)
            if call
                .expr()
                .is_some_and(|callee| callee.syntax().text() == "String::from") =>
        {
            call.arg_list()?.args().next()?
        }
        _ => return None,
    };
    let ast::Expr::Literal(literal) = literal else {
        return None;
    };
    if !matches!(literal.kind(), ast::LiteralKind::String(_)) {
        return None;
    }
    let mut written =
        crate::analysis::classify::rust_string_literals(&literal.syntax().text().to_string());
    match (written.pop(), written.is_empty()) {
        (Some(message), true) => Some(message),
        _ => None,
    }
}

/// Whether every call of the owner's name in the test runs the owner, as far
/// as a method name goes: `t.check(30)` on another type is another function.
fn test_calls_are_the_owners(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let mut calls = test
        .body_calls()
        .filter(|call| call.name == owner.name)
        .peekable();
    if calls.peek().is_none() {
        return false;
    }
    let mut rivals = index
        .functions()
        .iter()
        .filter(|other| {
            other.name == owner.name
                && other.id != owner.id
                && other.impl_context != FunctionImplContext::Free
                // A trait's bodiless declaration runs nothing.
                && other.body.contains('{')
        })
        .peekable();
    if rivals.peek().is_none() {
        return true;
    }
    match &owner.impl_context {
        FunctionImplContext::Free => !calls_an_associated_function(&test.body, &owner.name),
        FunctionImplContext::Unknown => false,
        FunctionImplContext::Impl { self_type } => {
            rivals.all(|rival| !rival.impl_context.may_be_target_of_type_path(self_type))
                && (path_qualified_call_types(&test.body, &owner.name)
                    .is_some_and(|types| types.iter().all(|spelled| spelled == self_type))
                    || calls.all(|call| receivers_are_entry_type(index, test, owner, &call.text)))
        }
    }
}

/// Whether `body` calls `name` on a value or a type: `x.name(` or `T::name(`.
fn calls_an_associated_function(body: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    words(&masked).any(|(at, word)| {
        if word != name {
            return false;
        }
        let before = masked[..at].trim_end();
        before.ends_with('.')
            || before.strip_suffix("::").is_some_and(|path| {
                let start = path
                    .rfind(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                    .map_or(0, |at| at + 1);
                !path[start..].starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '_')
            })
    })
}

/// The identifiers of `text`, with their offsets.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    text.split(move |ch: char| !is_word(ch))
        .filter(|word| !word.is_empty())
        .map(|word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
        .filter(|(_, word)| !word.starts_with(|ch: char| ch.is_ascii_digit()))
}

/// How many functions a re-entry search reads before it gives up and refuses.
const REENTRY_SEARCH_LIMIT: usize = 4_096;

/// Whether anything the owner may call leads back to it. Names are followed
/// through every workspace function and macro that carries them, so a trait
/// method, a function handed on as a value (`map(next)`) and any number of
/// calls in between count. A shared name can only refuse the pin.
fn reenters_owner(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let mut by_name = BTreeMap::<&str, Vec<&FunctionSummary>>::new();
    for function in index.functions() {
        if function.id != owner.id {
            by_name.entry(&function.name).or_default().push(function);
        }
    }
    let mut seen = BTreeSet::new();
    let mut pending = names_used(owner);
    let mut read = 0;
    while let Some(name) = pending.pop_first() {
        if name == owner.name {
            return true;
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(macro_name) = name.strip_suffix('!') {
            pending.extend(names_in_macro(macro_name, index));
            continue;
        }
        for function in by_name.get(name.as_str()).into_iter().flatten() {
            read += 1;
            if read > REENTRY_SEARCH_LIMIT {
                return true;
            }
            pending.extend(names_used(function));
        }
    }
    false
}

/// The names a function's body calls or uses as a value; a macro's name ends
/// in `!`. Fields, field labels and the function's own bindings are not
/// functions unless they are called.
fn names_used(function: &FunctionSummary) -> BTreeSet<String> {
    let masked = mask_comments_and_strings(&function.body);
    let Some((signature, body)) = masked.find('{').map(|open| masked.split_at(open)) else {
        return BTreeSet::new();
    };
    // The parameters; the function's own name is no local binding.
    let parameters = signature.find('(').map_or("", |open| &signature[open..]);
    let bound = words(parameters)
        .map(|(_, word)| word)
        .chain(function.let_bindings.iter().map(|binding| &*binding.name))
        .collect::<BTreeSet<_>>();
    words(body)
        .filter_map(|(at, word)| {
            let before = body[..at].trim_end();
            let after = body[at + word.len()..].trim_start();
            if after.starts_with('!') && !after.starts_with("!=") {
                return Some(format!("{word}!"));
            }
            let is_field = before.ends_with('.') && !before.ends_with("..")
                || after.starts_with(':') && !after.starts_with("::");
            let is_called = after.starts_with('(') || after.starts_with("::<");
            (is_called || !is_field && !bound.contains(word)).then(|| word.to_string())
        })
        .collect()
}

/// Every name in the workspace's `macro_rules! name`.
fn names_in_macro(name: &str, index: &RustIndex) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (_, facts) in index.files().iter() {
        if !facts.source.contains("macro_rules!") || !facts.source.contains(name) {
            continue;
        }
        let Some(parse) = parse_clean_source_file(&facts.source) else {
            continue;
        };
        for rules in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::MacroRules::cast)
            .filter(|rules| rules.name().is_some_and(|own| own.text() == name))
        {
            let text = rules.syntax().text().to_string();
            names.extend(words(&text).map(|(_, word)| word.to_string()));
        }
    }
    names
}

fn variant_sites(name: &str, index: &RustIndex) -> VariantSites {
    let mut sites = VariantSites::default();
    for (path, facts) in index.files().iter() {
        let test_module = facts
            .role_provenance
            .edges
            .iter()
            .any(|edge| edge.requires_test);
        if !facts.source.contains(name) {
            continue;
        }
        match parse_clean_source_file(&facts.source) {
            Some(parse) if test_module || is_test_file(path) => {
                sites.opaque |= test_double_builds(name, parse.tree().syntax());
            }
            Some(parse) => count_sites(name, parse.tree().syntax(), &mut sites),
            None => sites.opaque = true,
        }
        if sites.opaque || sites.constructions > 1 || sites.declarations > 1 {
            break;
        }
    }
    sites
}

fn path_ends_in(path: Option<ast::Path>, name: &str) -> bool {
    path.and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .is_some_and(|last| last.text().trim_start_matches("r#") == name)
}

/// Whether `node` is an expression that builds the variant `name`.
fn constructs(name: &str, node: &SyntaxNode) -> bool {
    match node.kind() {
        SyntaxKind::PATH_EXPR => path_ends_in(
            ast::PathExpr::cast(node.clone()).and_then(|path| path.path()),
            name,
        ),
        SyntaxKind::RECORD_EXPR => path_ends_in(
            ast::RecordExpr::cast(node.clone()).and_then(|record| record.path()),
            name,
        ),
        _ => false,
    }
}

/// Whether test code builds the variant where the owner may call it: in a
/// closure, or in a function that is not itself a test (a fake's method). The
/// expected value a test writes in its own body is no such place.
fn test_double_builds(name: &str, root: &SyntaxNode) -> bool {
    root.descendants()
        .filter(|node| constructs(name, node))
        .any(|node| {
            node.ancestors()
                .find(|outer| {
                    ast::Fn::can_cast(outer.kind()) || ast::ClosureExpr::can_cast(outer.kind())
                })
                .is_some_and(|outer| {
                    ast::Fn::cast(outer).is_none_or(|function| {
                        !function
                            .attrs()
                            .any(|attribute| attribute.syntax().text().to_string().contains("test"))
                    })
                })
        })
}

/// Derives that never build a variant from outside data. `Default` builds
/// only the variant marked `#[default]`, which is refused on the variant.
const PLAIN_DERIVES: &[&str] = &[
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Diagnostic",
    "Display",
    "Eq",
    "Error",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Serialize",
];

/// Whether the enum of `variant` derives code that may build it, such as
/// `Deserialize` or `EnumString`.
fn derive_may_build(variant: &ast::Variant) -> bool {
    let Some(declaration) = variant.syntax().ancestors().find_map(ast::Enum::cast) else {
        return true;
    };
    declaration
        .attrs()
        .filter(|attribute| {
            let text = attribute.syntax().text().to_string();
            words(&text).any(|(_, word)| word == "derive")
        })
        .any(|attribute| {
            let text = attribute.syntax().text().to_string();
            let Some((_, listed)) = text.split_once("derive") else {
                return true;
            };
            listed
                .split([',', '(', ')', ']'])
                .map(|item| item.rsplit("::").next().unwrap_or(item).trim())
                .any(|item| !item.is_empty() && !PLAIN_DERIVES.contains(&item))
        })
}

fn count_sites(name: &str, root: &SyntaxNode, sites: &mut VariantSites) {
    let mut walk = root.preorder();
    while let Some(event) = walk.next() {
        let ra_ap_syntax::WalkEvent::Enter(node) = event else {
            continue;
        };
        if is_test_only(&node) {
            sites.opaque |= test_double_builds(name, &node);
            walk.skip_subtree();
            continue;
        }
        match node.kind() {
            SyntaxKind::PATH_EXPR | SyntaxKind::RECORD_EXPR => {
                sites.constructions += usize::from(constructs(name, &node));
            }
            SyntaxKind::USE_TREE => {
                sites.opaque |= ast::UseTree::cast(node)
                    .is_some_and(|tree| tree.rename().is_some() && path_ends_in(tree.path(), name));
            }
            SyntaxKind::VARIANT => {
                let Some(variant) = ast::Variant::cast(node.clone()).filter(|variant| {
                    variant
                        .name()
                        .is_some_and(|own| own.text().trim_start_matches("r#") == name)
                }) else {
                    continue;
                };
                sites.declarations += 1;
                sites.opaque |= derive_may_build(&variant);
                // `#[from]` and `#[default]` generate code that builds it.
                sites.opaque |= variant
                    .syntax()
                    .descendants()
                    .filter_map(ast::Attr::cast)
                    .any(|attribute| {
                        attribute
                            .simple_name()
                            .is_none_or(|kind| !matches!(kind.as_str(), "error" | "doc"))
                    });
            }
            // A macro's arguments are tokens: a name there may be a pattern
            // or a construction.
            SyntaxKind::TOKEN_TREE => {
                sites.opaque |= node
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .any(|token| {
                        token.kind() == SyntaxKind::IDENT
                            && token.text().trim_start_matches("r#") == name
                    });
                walk.skip_subtree();
            }
            _ => {}
        }
    }
}

/// A module or function that only a test build compiles.
fn is_test_only(node: &SyntaxNode) -> bool {
    if let Some(module) = ast::Module::cast(node.clone()) {
        return module_attributes_require_test(&module);
    }
    ast::Fn::cast(node.clone()).is_some_and(|function| {
        function
            .attrs()
            .any(|attribute| attribute.simple_name().is_some_and(|name| name == "test"))
    })
}

#[cfg(test)]
mod tests;
