//! #21481: conditions whose value the build fixes, not the call: `cfg!(..)`
//! and a same-file `const NAME: bool`.
//!
//! `if cfg!(debug_assertions) { return fast(n); }` returns first on every
//! call `cargo test` makes, whatever the arguments are. An option a plain
//! `cargo test` decides has a value here. Any other option (a platform, a
//! feature, a custom name) stays open: the call may leave first, so it does
//! not show that the changed comparison ran.

use crate::analysis::classify::arm_selection::cfg_value;
use crate::analysis::facts::member_crates::{MemberCrates, TestProfileOption};
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind, SyntaxNode};
use std::path::Path;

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

/// The build a test call runs the owner in.
pub(super) struct Build<'a> {
    /// Whether the owner is compiled with `cfg(test)`, when known.
    pub(super) test: Option<bool>,
    pub(super) owner_file: &'a Path,
    pub(super) crates: &'a MemberCrates,
}

impl Build<'_> {
    fn option(&self, option: &str) -> Option<bool> {
        // The `test` profile turns both on unless a manifest says otherwise.
        let kept = |option| {
            self.crates
                .test_profile_keeps(self.owner_file, option)
                .then_some(true)
        };
        match option {
            "test" => self.test,
            "debug_assertions" => kept(TestProfileOption::DebugAssertions),
            "overflow_checks" => kept(TestProfileOption::OverflowChecks),
            // Set only by a tool other than plain `cargo test`.
            "miri" | "kani" | "loom" | "fuzzing" | "doc" | "docsrs" => Some(false),
            _ => None,
        }
    }
}

/// The value of a `cfg!(..)` call, bare or by its `core` or `std` path, with
/// any of the three delimiters; `None` for any other macro.
pub(super) fn cfg_macro(expr: &ast::MacroExpr, build: &Build<'_>) -> Option<Truth> {
    let call = expr.macro_call()?;
    let text = |node: &SyntaxNode| -> String {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !matches!(token.kind(), SyntaxKind::COMMENT | SyntaxKind::WHITESPACE))
            .map(|token| token.text().to_string())
            .collect()
    };
    let path = text(call.path()?.syntax());
    if !matches!(
        path.strip_prefix("::").unwrap_or(&path),
        "cfg" | "core::cfg" | "std::cfg"
    ) {
        return None;
    }
    let tree = text(call.token_tree()?.syntax());
    let options = [('(', ')'), ('[', ']'), ('{', '}')]
        .into_iter()
        .find_map(|(open, close)| tree.strip_prefix(open)?.strip_suffix(close))?;
    let options = options.strip_suffix(',').unwrap_or(options);
    let value = cfg_value(options, &|option| build.option(option));
    Some(value.map_or(Truth::Open, Truth::Known))
}

/// The value of `name` in the function `owner`, when the scopes of `file`
/// that hold such a function declare it once, as a `const` of type `bool`
/// whose value is `true`, `false` or one `cfg!(..)`. `None` when an import, a
/// `static` or a const parameter there may be what the condition reads.
pub(super) fn constant(
    file: &SourceFile,
    (name, owner): (&str, &str),
    build: &Build<'_>,
) -> Option<Truth> {
    let is_name = |found: Option<ast::Name>| found.is_some_and(|found| found.text() == name);
    let mut found = None;
    for node in file.syntax().descendants() {
        let constant = ast::Const::cast(node.clone()).filter(|item| is_name(item.name()));
        let other = match node.kind() {
            SyntaxKind::STATIC => is_name(ast::Static::cast(node.clone())?.name()),
            SyntaxKind::CONST_PARAM => is_name(ast::ConstParam::cast(node.clone())?.name()),
            SyntaxKind::USE_TREE => binds(&ast::UseTree::cast(node.clone())?, name),
            _ => false,
        };
        if (constant.is_none() && !other) || !in_scope_of(&node, owner) {
            continue;
        }
        if other || found.is_some() {
            return None;
        }
        found = constant;
    }
    let item = found?;
    if item.attrs().next().is_some() || item.ty()?.syntax().text() != "bool" {
        return None;
    }
    match item.body()? {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::Bool(value) => Some(Truth::Known(value)),
            _ => None,
        },
        ast::Expr::MacroExpr(call) => cfg_macro(&call, build),
        _ => None,
    }
}

/// Whether a function named `owner` can see `declaration` by its bare name
/// without an import: not one inside another function, in an inline module
/// without such a function, or associated with a type.
fn in_scope_of(declaration: &SyntaxNode, owner: &str) -> bool {
    let is_owner = |function: ast::Fn| function.name().is_some_and(|name| name.text() == owner);
    let associated = declaration.kind() == SyntaxKind::CONST
        && declaration
            .parent()
            .is_some_and(|parent| parent.kind() == SyntaxKind::ASSOC_ITEM_LIST);
    !associated
        && declaration
            .ancestors()
            .skip(1)
            .all(|scope| match scope.kind() {
                SyntaxKind::FN => ast::Fn::cast(scope).is_some_and(is_owner),
                SyntaxKind::MODULE => scope.descendants().filter_map(ast::Fn::cast).any(is_owner),
                _ => true,
            })
}

/// Whether an import tree binds `name` itself, by its last segment or `as`.
fn binds(tree: &ast::UseTree, name: &str) -> bool {
    if let Some(rename) = tree.rename() {
        return rename.name().is_some_and(|bound| bound.text() == name);
    }
    tree.use_tree_list().is_none()
        && tree.star_token().is_none()
        && tree
            .path()
            .and_then(|path| path.segment()?.name_ref())
            .is_some_and(|last| last.text() == name)
}
