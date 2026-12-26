//! #21781: a pattern that names the value in an `Ok(..)`, `Some(..)` or
//! `Err(..)` where the test fails on any other value, as `unwrap()` does:
//! `let Ok(v) = f() else { panic!() };`, the one completing arm of a `match`,
//! and an `if let` whose `else` only panics.

use super::super::parse_clean_source_file_memoized;
use super::{diverges_by_macro, sole_completing_arm};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs, HasName},
};

/// The variant and the name of `Ok(name)`, `Some(name)` or `Err(name)`.
fn payload(pattern: &ast::Pat) -> Option<(&'static str, String)> {
    let ast::Pat::TupleStructPat(pattern) = pattern else {
        return None;
    };
    let path = pattern.path()?;
    let variant = path.segment()?.name_ref()?;
    let variant = ["Ok", "Some", "Err"]
        .into_iter()
        .find(|known| variant.text() == *known)?;
    let mut fields = pattern.fields();
    let (Some(ast::Pat::IdentPat(name)), None) = (fields.next(), fields.next()) else {
        return None;
    };
    let plain = path.qualifier().is_none()
        && name.ref_token().is_none()
        && name.mut_token().is_none()
        && name.at_token().is_none();
    let name = name.name()?.text().to_string();
    // An upper-case name may be a constant or a unit variant.
    (plain && name.starts_with(|c: char| c.is_ascii_lowercase())).then_some((variant, name))
}

/// Whether `function` binds `name` in one pattern only, so that the name means
/// the same wherever it stands.
fn bound_once(name: &str, function: &ast::Fn) -> bool {
    let bindings = function.syntax().descendants();
    let bindings = bindings.filter_map(ast::IdentPat::cast);
    let named = bindings.filter(|found| found.name().is_some_and(|found| found.text() == name));
    named.count() == 1
}

/// Whether `pattern` names one payload and hides no other binding.
pub(super) fn names_a_payload_alone(pattern: &ast::Pat, function: &ast::Fn) -> bool {
    payload(pattern).is_some_and(|(_, name)| bound_once(&name, function))
}

/// The whole `if` when `body` is the branch of an `if let Ok(v) = ..` whose
/// `else` only panics: a test that passes took this branch.
pub(super) fn sole_completing_branch(
    branch: &ast::IfExpr,
    body: &SyntaxNode,
    function: &ast::Fn,
) -> Option<SyntaxNode> {
    let taken = branch.then_branch()?;
    let (pattern, _) = refuted_by_a_panic(branch)?;
    (taken.syntax() == body && names_a_payload_alone(&pattern, function))
        .then(|| branch.syntax().clone())
}

/// The pattern and the value of an `if let` whose `else` only panics.
fn refuted_by_a_panic(branch: &ast::IfExpr) -> Option<(ast::Pat, ast::Expr)> {
    let ast::Expr::LetExpr(condition) = branch.condition()? else {
        return None;
    };
    let ast::ElseBranch::Block(other) = branch.else_branch()? else {
        return None;
    };
    diverges_by_macro(&ast::Expr::BlockExpr(other)).then_some(())?;
    Some((condition.pat()?, condition.expr()?))
}

/// The variant that holds the value `name` stands for in the test `function`,
/// and the text of the expression that gives it.
pub(crate) fn payload_initializer(
    function: &ast::Fn,
    name: &str,
) -> Option<(&'static str, String)> {
    if !bound_once(name, function) {
        return None;
    }
    let bindings = function.syntax().descendants();
    let pattern = bindings
        .filter_map(ast::TupleStructPat::cast)
        .map(ast::Pat::TupleStructPat)
        .find(|pattern| payload(pattern).is_some_and(|(_, found)| found == name))?;
    let (variant, _) = payload(&pattern)?;
    let around = pattern.syntax().parent()?;
    let value = if let Some(binding) = ast::LetStmt::cast(around.clone()) {
        let other = ast::Expr::BlockExpr(binding.let_else()?.block_expr()?);
        let own = binding.syntax().parent()?.parent()?.parent()? == *function.syntax();
        (own && binding.attrs().next().is_none() && diverges_by_macro(&other)).then_some(())?;
        binding.initializer()?
    } else if let Some(arm) = ast::MatchArm::cast(around.clone()) {
        let whole = sole_completing_arm(&arm, arm.expr()?.syntax(), function)?;
        ast::MatchExpr::cast(whole)?.expr()?
    } else {
        let condition = ast::LetExpr::cast(around)?;
        let branch = ast::IfExpr::cast(condition.syntax().parent()?)?;
        refuted_by_a_panic(&branch)?.1
    };
    Some((variant, value.syntax().text().to_string()))
}

/// Whether the `assertion` of the function `test` runs only where the owner
/// returned `Ok(..)` or `Some(..)`, while `changed` returns the other variant,
/// which it then never sees.
pub(crate) fn asserts_the_other_variant(test: &str, assertion: &str, changed: &str) -> bool {
    let changed = changed.trim();
    let changed = changed.strip_prefix("return ").unwrap_or(changed);
    let seen = match changed.trim_end_matches(';').trim() {
        "None" => "Some",
        value if value.starts_with("Err(") => "Ok",
        _ => return false,
    };
    let Some(parse) = parse_clean_source_file_memoized(test) else {
        return false;
    };
    let squeezed = |text: &str| text.split_whitespace().collect::<String>();
    let assertion = squeezed(assertion.trim().trim_end_matches(';'));
    let calls = parse.tree().syntax().descendants();
    let mut calls = calls
        .filter_map(ast::MacroCall::cast)
        .filter(|call| squeezed(&call.syntax().text().to_string()).starts_with(&assertion));
    calls.any(|call| {
        call.syntax().ancestors().any(|node| {
            let pattern = ast::MatchArm::cast(node.clone())
                .and_then(|arm| arm.pat())
                .or_else(|| {
                    let ast::Expr::LetExpr(condition) = ast::IfExpr::cast(node)?.condition()?
                    else {
                        return None;
                    };
                    condition.pat()
                });
            pattern.is_some_and(|pattern| {
                payload(&pattern).is_some_and(|(variant, _)| variant == seen)
            })
        })
    })
}
