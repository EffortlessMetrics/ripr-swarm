//! #21481: conditions whose value the build fixes, not the call: `cfg!(..)`
//! and a same-file `const NAME: bool`.
//!
//! `if cfg!(debug_assertions) { return fast(n); }` returns first on every
//! call `cargo test` makes, whatever the arguments are. An option a plain
//! `cargo test` decides has a value here. Any other option (a platform, a
//! feature, a custom name) stays open: the call may leave first, so it does
//! not show that the changed comparison ran.

use crate::analysis::classify::arm_selection::cfg_value;
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind};

/// What a condition is worth to one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Truth {
    Known(bool),
    /// Fixed by the build, in a way this reading cannot tell.
    Open,
}

impl Truth {
    pub(super) fn may_be(self, value: bool) -> bool {
        match self {
            Self::Known(known) => known == value,
            Self::Open => true,
        }
    }

    pub(super) fn negated(self) -> Self {
        match self {
            Self::Known(known) => Self::Known(!known),
            Self::Open => Self::Open,
        }
    }

    /// `self && other`, or `self || other` when `absorbing` is `true`.
    pub(super) fn joined(self, other: Self, absorbing: bool) -> Self {
        let absorbs = Self::Known(absorbing);
        if self == absorbs || other == absorbs {
            absorbs
        } else if self == Self::Open || other == Self::Open {
            Self::Open
        } else {
            Self::Known(!absorbing)
        }
    }
}

/// The value of a `cfg!(..)` call, or `None` for any other macro. `test`
/// says whether the owner is compiled with `cfg(test)`, when that is known.
pub(super) fn cfg_macro(expr: &ast::MacroExpr, test: Option<bool>) -> Option<Truth> {
    let call = expr.macro_call()?;
    if call.path()?.syntax().text() != "cfg" {
        return None;
    }
    let text: String = call
        .token_tree()?
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), SyntaxKind::COMMENT | SyntaxKind::WHITESPACE))
        .map(|token| token.text().to_string())
        .collect();
    let options = text.strip_prefix('(')?.strip_suffix(')')?;
    let options = options.strip_suffix(',').unwrap_or(options);
    let value = cfg_value(options, &|option| match option {
        "test" => test,
        // The `test` profile turns both on unless a manifest says otherwise.
        "debug_assertions" | "overflow_checks" => Some(true),
        // Set only by a tool other than plain `cargo test`.
        "miri" | "kani" | "loom" | "fuzzing" | "doc" | "docsrs" => Some(false),
        _ => None,
    });
    Some(value.map_or(Truth::Open, Truth::Known))
}

/// The value of `name` when `file` declares it once, as a `const` of type
/// `bool` whose value is `true`, `false` or one `cfg!(..)`.
pub(super) fn constant(file: &SourceFile, name: &str, test: Option<bool>) -> Option<Truth> {
    let mut named = file
        .syntax()
        .descendants()
        .filter_map(ast::Const::cast)
        .filter(|item| item.name().is_some_and(|found| found.text() == name));
    let (Some(item), None) = (named.next(), named.next()) else {
        return None;
    };
    if item.attrs().next().is_some() || item.ty()?.syntax().text() != "bool" {
        return None;
    }
    match item.body()? {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::Bool(value) => Some(Truth::Known(value)),
            _ => None,
        },
        ast::Expr::MacroExpr(call) => cfg_macro(&call, test),
        _ => None,
    }
}
