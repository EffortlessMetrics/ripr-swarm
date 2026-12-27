//! #17744: a `fmt` stub for an arm of `match f.align()`.
//!
//! A `Display::fmt` stub formats the value as `format!("{subject}")`. With
//! no alignment in the spec `Formatter::align` returns `None`, so a changed
//! `Some(fmt::Alignment::Center) => ..` arm never runs and no text the user
//! fills in can tell the old arm from the new one.
//!
//! This module reads the changed arm and names the alignment flag the format
//! spec needs (`<`, `^` or `>`) when the arm alone decides it:
//!
//! - the scrutinee is `<formatter>.align()` on the owner's one parameter,
//!   which is not declared `mut` and not rebound before the match;
//! - the arm has no guard and no attribute, and its whole pattern is
//!   `Some(<path>::Alignment::<Left|Center|Right>)`, the path being
//!   `Alignment` under an optional `fmt`, `std::fmt` or `core::fmt` prefix;
//! - every earlier arm is `None` or `Some(..)` of another alignment written
//!   the same way, with no attribute, so none can take the value first.
//!
//! Anything else keeps the plain spec. The flag makes the arm run; the width
//! and the expected text stay fill-ins.

use super::super::seams::RepoSeam;
use super::super::syntax::fn_signature::OwnerSignature;
use super::super::syntax::parse_clean_source_file;
use super::match_inputs::unstable_before_offset;
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, TextSize};

/// The alignment a pattern names: `Some(None)` for the `None` pattern,
/// `Some(Some(flag))` for `Some(..Alignment::X)`, `None` for anything else.
fn pattern_alignment(pat: &ast::Pat) -> Option<Option<char>> {
    let text: String = pat
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    if text == "None" {
        return Some(None);
    }
    let path = text.strip_prefix("Some(")?.strip_suffix(')')?;
    let variant = ["std::fmt::", "core::fmt::", "fmt::", ""]
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix)?.strip_prefix("Alignment::"))?;
    match variant {
        "Left" => Some(Some('<')),
        "Center" => Some(Some('^')),
        "Right" => Some(Some('>')),
        _ => None,
    }
}

/// The alignment flag that makes the changed arm at `seam` run, when the arm
/// is one of a `match <formatter>.align()` in the owner `signature` names.
pub(super) fn alignment_flag(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
) -> Option<char> {
    let [formatter] = signature.params.as_slice() else {
        return None;
    };
    let formatter = formatter.name.as_deref()?;
    let parse = parse_clean_source_file(source)?;
    let file = parse.tree();
    let offset = TextSize::try_from(seam.byte_offset()).ok()?;
    let arm = file
        .syntax()
        .descendants()
        .filter_map(ast::MatchArm::cast)
        .filter(|arm| arm.syntax().text_range().contains(offset))
        .max_by_key(|arm| arm.syntax().text_range().start())?;
    // A match-arm seam sits at the arm's `=>`; an offset inside the arm's
    // body is not this arm.
    if arm.guard().is_some() || offset > arm.fat_arrow_token()?.text_range().end() {
        return None;
    }
    let arm_list = arm.syntax().parent().and_then(ast::MatchArmList::cast)?;
    let match_expr = arm_list.syntax().parent().and_then(ast::MatchExpr::cast)?;
    let owner = match_expr.syntax().ancestors().find_map(ast::Fn::cast)?;
    if owner.name()?.text() != signature.name.as_str()
        || match_expr
            .syntax()
            .ancestors()
            .take_while(|node| node != owner.syntax())
            .any(|node| ast::ClosureExpr::can_cast(node.kind()))
    {
        return None;
    }
    let ast::Expr::MethodCallExpr(call) = match_expr.expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(receiver) = call.receiver()? else {
        return None;
    };
    if receiver.syntax().text() != formatter
        || call.name_ref()?.text() != "align"
        || call.arg_list()?.args().next().is_some()
        || call.generic_arg_list().is_some()
        || unstable_before_offset(&owner, formatter, match_expr.syntax().text_range().start())
    {
        return None;
    }
    let flag = pattern_alignment(&arm.pat()?)??;
    let start = arm.syntax().text_range().start();
    let mut earlier = arm_list
        .arms()
        .take_while(|other| other.syntax().text_range().start() < start);
    let clear = arm.attrs().next().is_none()
        && earlier.all(|other| {
            other.attrs().next().is_none()
                && other
                    .pat()
                    .and_then(|pat| pattern_alignment(&pat))
                    .is_some_and(|taken| taken != Some(flag))
        });
    clear.then_some(flag)
}
