//! #15274: an owner exit whose last call converts every error into one named
//! variant, such as `s.parse().map_err(|_| E::Other)`.
//!
//! The early error-variant gate needs to know which variants the other exits
//! can build. `Result::map_err`, `Option::ok_or` and `Option::ok_or_else`
//! return either `Ok(..)` or an `Err` holding exactly the converter's value.
//! A method of the same name on another type may return any error, and no
//! search can show there is none: generated files, symlinked files, macro
//! output and dependencies are not indexed. So the receiver must be a standard
//! `Result` or `Option` by construction: a `&str` parameter followed only by
//! the inherent `str`, `Result` and `Option` methods [`method_type`] lists. An
//! inherent method that takes the receiver as it stands is chosen before any
//! trait method of that name, so nothing a workspace defines changes it.
//!
//! The reading is a parse of the whole exit, not a suffix match, so an
//! operator, a cast or a further method around the conversion refuses.
//!
//! The exit is read in the new owner only, so [`exits_established`] also asks
//! that the diff left its lines alone: a conversion the diff appends
//! (`.map_err(|_| E::Other)` under `.map_err(|_| E::Invalid(0))`) removes no
//! line, yet the old exit built another error.

use ra_ap_syntax::ast::{self, HasArgList, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind};

use std::ops::RangeInclusive;

use super::{error_variant_key, local_variant_path};
use crate::analysis::classify::operand_pin::signature_leaves_primitive_name;
use crate::analysis::classify::owner_value_sink::parse_expression;
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::analysis::syntax::parse_clean_source_file;

/// One exit read as the variant it converts to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ConvertedExit {
    /// The name the receiver starts from, which must be a `&str` parameter.
    pub(super) receiver: String,
    /// The owner's body lines the exit spans, counted from the body's first.
    pub(super) lines: RangeInclusive<usize>,
}

/// The converting methods, each an inherent method of `Result` or `Option`.
const CONVERTERS: [&str; 3] = ["map_err", "ok_or", "ok_or_else"];

/// What a call in a converted exit's receiver holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Str,
    Result,
    Option,
}

/// What the standard inherent `method` returns on a `held` receiver.
fn method_type(held: Held, method: &str) -> Option<Held> {
    match (held, method) {
        (Held::Str, "trim" | "trim_start" | "trim_end") => Some(Held::Str),
        (Held::Str, "parse") => Some(Held::Result),
        (
            Held::Str,
            "find" | "rfind" | "split_once" | "rsplit_once" | "strip_prefix" | "strip_suffix",
        ) => Some(Held::Option),
        (Held::Result, "ok") => Some(Held::Option),
        _ => None,
    }
}

/// The name a receiver starts from and what it holds, when that name is a
/// `&str` and every call after it is one [`method_type`] reads.
fn standard_receiver(receiver: &ast::Expr) -> Option<(String, Held)> {
    match receiver {
        ast::Expr::PathExpr(path) => {
            let name = path.path()?.as_single_name_ref()?;
            Some((name.text().to_string(), Held::Str))
        }
        ast::Expr::MethodCallExpr(call) => {
            let (name, held) = standard_receiver(&call.receiver()?)?;
            let literal_arguments = call
                .arg_list()?
                .args()
                .all(|argument| matches!(argument, ast::Expr::Literal(_)));
            literal_arguments
                .then(|| method_type(held, &call.name_ref()?.text()))
                .flatten()
                .map(|held| (name, held))
        }
        _ => None,
    }
}

/// The receiver's name and the `(enum, variant)` converted to, when `exit` is one
/// `receiver.map_err(|..| Type::Variant ..)`, `receiver.map_err(Type::Variant)`,
/// `receiver.ok_or(Type::Variant ..)` or `receiver.ok_or_else(|| Type::Variant ..)`.
pub(super) fn converted_variant(exit: &str) -> Option<(String, (String, String))> {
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
    let (receiver, held) = standard_receiver(&call.receiver()?)?;
    let expected = if method == "map_err" {
        Held::Result
    } else {
        Held::Option
    };
    if held != expected {
        return None;
    }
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
    Some((receiver, key))
}

/// Whether every converted exit reads the same in the old owner and starts
/// from a parameter of the primitive type `&str`. `changed_lines` are the lines of the owner's file
/// the diff adds, or removes at; without them the old exit is not known.
pub(super) fn exits_established(
    exits: &[ConvertedExit],
    owner: &FunctionSummary,
    changed_lines: Option<&[usize]>,
    index: &RustIndex,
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
                && names_only_a_str_parameter(&owner.body, &exit.receiver)
        })
        && signature_leaves_primitive_name("str", owner, index)
}

/// Whether `name` is a `&str` parameter of the function `text` spells and
/// nothing else there can bind it: no other pattern has the name, no nested
/// item is declared, and no macro is handed the name. `r#name` is that name.
pub(super) fn names_only_a_str_parameter(text: &str, name: &str) -> bool {
    let same_name =
        |spelled: &str| spelled.trim_start_matches("r#") == name.trim_start_matches("r#");
    let read = || {
        let parse = parse_clean_source_file(text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let parameter = function.param_list()?.params().find(|parameter| {
            matches!(parameter.pat(), Some(ast::Pat::IdentPat(pattern))
                if pattern.name().is_some_and(|bound| same_name(&bound.text())))
        })?;
        let Some(ast::Type::RefType(reference)) = parameter.ty() else {
            return None;
        };
        let is_str = reference.mut_token().is_none()
            && matches!(reference.ty(), Some(ast::Type::PathType(path))
                if path.syntax().text() == "str");
        let bindings = function
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pattern| pattern.name().is_some_and(|bound| same_name(&bound.text())))
            .count();
        let nested_item =
            function.body()?.syntax().descendants().any(|node| {
                ast::Item::can_cast(node.kind()) && node.kind() != SyntaxKind::MACRO_CALL
            });
        let handed_to_macro = function
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| {
                same_name(token.text())
                    && token
                        .parent()
                        .is_some_and(|parent| parent.kind() == SyntaxKind::TOKEN_TREE)
            });
        (is_str && bindings == 1 && !nested_item && !handed_to_macro).then_some(())
    };
    read().is_some()
}
