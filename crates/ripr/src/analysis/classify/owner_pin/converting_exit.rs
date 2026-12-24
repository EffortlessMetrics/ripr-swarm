//! #15274: an owner exit whose last call converts every error into one named
//! variant, such as `s.parse().map_err(|_| E::Other)`.
//!
//! The early error-variant gate needs to know which variants the other exits
//! can build. `Result::map_err`, `Option::ok_or` and `Option::ok_or_else`
//! return either `Ok(..)` or an `Err` holding exactly the converter's value,
//! whatever the receiver is, so an exit that ends in one of them builds only
//! the variant its argument spells. The receiver needs no reading: a panic or
//! an endless loop in it returns nothing, and the gate already refuses a `?`,
//! a closure `return` and an unbounded macro anywhere in the owner.
//!
//! The reading is a parse of the whole exit, not a suffix match, so an
//! operator, a cast or a further method around the conversion refuses.
//!
//! The exit is read in the new owner only, so [`exits_established`] also asks
//! that the diff left its lines alone: a conversion the diff appends
//! (`.map_err(|_| E::Other)` under `.map_err(|_| E::Invalid(0))`) removes no
//! line, yet the old exit built another error.

use ra_ap_syntax::ast::{self, HasArgList, HasGenericArgs};
use ra_ap_syntax::{AstNode, SyntaxKind};

use std::ops::RangeInclusive;

use super::{error_variant_key, local_variant_path, mask_comments_and_strings, whole_word_offsets};
use crate::analysis::classify::owner_value_sink::parse_expression;
use crate::analysis::rust_index::{FunctionSummary, RustIndex};

/// One exit read as the variant it converts to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ConvertedExit {
    /// The converting method, one of [`CONVERTERS`].
    pub(super) method: &'static str,
    /// The owner's body lines the exit spans, counted from the body's first.
    pub(super) lines: RangeInclusive<usize>,
}

/// The converting methods, each an inherent method of `Result` or `Option`.
const CONVERTERS: [&str; 3] = ["map_err", "ok_or", "ok_or_else"];

/// The method and the `(enum, variant)` it converts to, when `exit` is one
/// `receiver.map_err(|..| Type::Variant ..)`, `receiver.map_err(Type::Variant)`,
/// `receiver.ok_or(Type::Variant ..)` or `receiver.ok_or_else(|| Type::Variant ..)`.
pub(super) fn converted_variant(exit: &str) -> Option<(&'static str, (String, String))> {
    // Most exits name no converter; they are answered without a parse.
    if !CONVERTERS.iter().any(|name| exit.contains(name)) {
        return None;
    }
    let ast::Expr::MethodCallExpr(call) = parse_expression(exit)? else {
        return None;
    };
    // `#[cfg(..)]` on an argument or a match arm picks the text a build runs.
    if call.generic_arg_list().is_some()
        || call
            .syntax()
            .descendants()
            .any(|node| node.kind() == SyntaxKind::ATTR)
    {
        return None;
    }
    let name = call.name_ref()?;
    let method = CONVERTERS
        .into_iter()
        .find(|method| name.text() == *method)?;
    let arguments = call.arg_list()?;
    let mut arguments = arguments.args();
    let (Some(argument), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let constructed = |value: &ast::Expr| error_variant_key(&format!("Err({})", value.syntax()));
    let key = match (&argument, method) {
        (ast::Expr::ClosureExpr(closure), "map_err" | "ok_or_else") => {
            let parameters = closure.param_list().map_or(0, |list| list.params().count());
            if closure.async_token().is_some() || parameters != usize::from(method == "map_err") {
                return None;
            }
            constructed(&closure.body()?)?
        }
        // A tuple variant passed as the function that builds it.
        (ast::Expr::PathExpr(path), "map_err") => {
            local_variant_path(&path.syntax().text().to_string())?
        }
        (value, "ok_or") => constructed(value)?,
        _ => return None,
    };
    Some((method, key))
}

/// Whether every converted exit reads the same in the old owner and calls the
/// standard method. `changed_lines` are the lines of the owner's file the diff
/// adds, or removes at; without them the old exit is not known.
pub(super) fn exits_established(
    exits: &[ConvertedExit],
    owner: &FunctionSummary,
    index: &RustIndex,
    changed_lines: Option<&[usize]>,
) -> bool {
    if exits.is_empty() {
        return true;
    }
    let Some(changed) = changed_lines else {
        return false;
    };
    let changed: Vec<usize> = changed
        .iter()
        .filter_map(|line| line.checked_sub(owner.start_line))
        .collect();
    // An added `/*` or `*/` switches unchanged lines between code and comment,
    // so an exit the diff leaves alone may not have been one before.
    let toggles_comment =
        owner.body.lines().enumerate().any(|(at, text)| {
            changed.contains(&at) && (text.contains("/*") || text.contains("*/"))
        });
    !toggles_comment
        && exits.iter().all(|exit| {
            !changed.iter().any(|line| exit.lines.contains(line))
                && !converter_may_be_redefined(exit.method, index)
        })
}

/// Whether an indexed file may define its own `method`, which could return any
/// error. Every spelling of the name in code must follow a `.` or a `::`: a
/// `fn map_err`, a `map_err` handed to a macro or a binding of the name does
/// not.
pub(super) fn converter_may_be_redefined(method: &str, index: &RustIndex) -> bool {
    // A `.` or `::` on the name's own line. Text before a line break may end a
    // comment (`fn // like Result.`), so only masked text is read across one.
    let definition = |text: &str, across_lines: bool| {
        whole_word_offsets(text, method).into_iter().any(|offset| {
            let raw = text[..offset].strip_suffix("r#").unwrap_or(&text[..offset]);
            let before = raw.trim_end();
            !(before.ends_with('.') || before.ends_with("::"))
                || !across_lines && raw[before.len()..].contains('\n')
        })
    };
    index.files().iter().any(|(_, facts)| {
        // Most files only call the method, which their raw text settles.
        definition(&facts.source, false)
            && definition(&mask_comments_and_strings(&facts.source), true)
    })
}
