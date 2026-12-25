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
//! - the variant belongs to an enum of this workspace, and the guard is the
//!   only place outside test code that constructs it.
//!
//! Whether the asserted call uses the boundary input stays with the same-test
//! pairing in `boundary_oracle_paired`.

use super::{
    FunctionSummary, OracleFact, OracleKind, RepoSeam, RustIndex, SeamKind, TestSummary,
    error_variant_payload_matches, oracle_names_error_variant, oracle_string_payload_literal_sets,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::is_test_file;
use crate::analysis::syntax::{
    module_attributes_require_test, parse_clean_source_file, parse_clean_source_file_memoized,
};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasName},
};

/// The error one exit of the owner returns, as written there.
#[derive(Clone, Debug, Eq, PartialEq)]
enum ReturnedError {
    /// `Err(QuoteError::TooHeavy)`, bare or with a payload.
    Variant { path: String, name: String },
    /// `Err("parcel is too heavy".to_string())` and its plain spellings.
    Message(String),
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
    if !test.body_calls().any(|call| call.name == owner.name)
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
struct Guard {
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

    /// Nothing outside test code but this guard constructs the variant, so an
    /// `Err` that comes back without the guard cannot be the pinned one.
    fn is_only_source_of(&self, name: &str, owner: &FunctionSummary, index: &RustIndex) -> bool {
        // A second pass through the owner takes the guard at another input.
        if reenters_owner(&self.item, owner, index) {
            return false;
        }
        let sites = index
            .call_identity_memos
            .error_variant_sites
            .get_or_build(&name.to_string(), || variant_sites(name, index));
        *sites
            == VariantSites {
                constructions: 1,
                declarations: 1,
                opaque: false,
            }
    }
}

fn differs(other: &ReturnedError, guard: &ReturnedError) -> bool {
    match (other, guard) {
        // Compared by final name: `Self::V` and `E::V` are one variant.
        (ReturnedError::Variant { name: other, .. }, ReturnedError::Variant { name, .. }) => {
            other != name
        }
        (ReturnedError::Message(other), ReturnedError::Message(message)) => other != message,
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
                    matches!(name.text().as_ref(), "to_string" | "to_owned" | "into")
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

/// Whether the owner calls itself, or calls a function that names it.
fn reenters_owner(item: &ast::Fn, owner: &FunctionSummary, index: &RustIndex) -> bool {
    let called = item
        .syntax()
        .descendants()
        .filter_map(|node| {
            if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                return call.name_ref().map(|name| name.text().to_string());
            }
            let ast::Expr::PathExpr(path) = ast::CallExpr::cast(node)?.expr()? else {
                return None;
            };
            Some(path.path()?.segment()?.name_ref()?.text().to_string())
        })
        .collect::<std::collections::BTreeSet<_>>();
    called.contains(&owner.name)
        || index.functions().iter().any(|function| {
            function.id != owner.id
                && called.contains(&function.name)
                && function.calls.iter().any(|call| call.name == owner.name)
        })
}

fn variant_sites(name: &str, index: &RustIndex) -> VariantSites {
    let mut sites = VariantSites::default();
    for (path, facts) in index.files().iter() {
        let test_module = facts
            .role_provenance
            .edges
            .iter()
            .any(|edge| edge.requires_test);
        if test_module || is_test_file(path) || !facts.source.contains(name) {
            continue;
        }
        match parse_clean_source_file(&facts.source) {
            Some(parse) => count_sites(name, parse.tree().syntax(), &mut sites),
            None => sites.opaque = true,
        }
        if sites.opaque || sites.constructions > 1 || sites.declarations > 1 {
            break;
        }
    }
    sites
}

fn count_sites(name: &str, root: &SyntaxNode, sites: &mut VariantSites) {
    let named = |path: Option<ast::Path>| {
        path.and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|last| last.text().trim_start_matches("r#") == name)
    };
    let mut walk = root.preorder();
    while let Some(event) = walk.next() {
        let ra_ap_syntax::WalkEvent::Enter(node) = event else {
            continue;
        };
        if is_test_only(&node) {
            walk.skip_subtree();
            continue;
        }
        match node.kind() {
            SyntaxKind::PATH_EXPR
                if named(ast::PathExpr::cast(node.clone()).and_then(|path| path.path())) =>
            {
                sites.constructions += 1;
            }
            SyntaxKind::RECORD_EXPR
                if named(ast::RecordExpr::cast(node.clone()).and_then(|record| record.path())) =>
            {
                sites.constructions += 1;
            }
            SyntaxKind::USE_TREE => {
                sites.opaque |= ast::UseTree::cast(node)
                    .is_some_and(|tree| tree.rename().is_some() && named(tree.path()));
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
