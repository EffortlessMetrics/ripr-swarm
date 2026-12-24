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

use ra_ap_syntax::ast::{self, HasArgList, HasGenericArgs};
use ra_ap_syntax::{AstNode, SyntaxKind};

use super::{error_variant_key, local_variant_path, mask_comments_and_strings, whole_word_offsets};
use crate::analysis::classify::owner_value_sink::parse_expression;
use crate::analysis::rust_index::RustIndex;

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

/// Whether an indexed file may define its own `method`, which could return any
/// error. Every spelling of the name in code must follow a `.` or a `::`: a
/// `fn map_err`, a `map_err` handed to a macro or a binding of the name does
/// not.
pub(super) fn converter_may_be_redefined(method: &str, index: &RustIndex) -> bool {
    let definition = |text: &str| {
        whole_word_offsets(text, method).into_iter().any(|offset| {
            let before = text[..offset].trim_end();
            let before = before.strip_suffix("r#").unwrap_or(before).trim_end();
            !before.ends_with('.') && !before.ends_with("::")
        })
    };
    index.files().iter().any(|(_, facts)| {
        // A comment or a string may spell the bare name; only then is the
        // file masked and read again.
        definition(&facts.source) && definition(&mask_comments_and_strings(&facts.source))
    })
}
