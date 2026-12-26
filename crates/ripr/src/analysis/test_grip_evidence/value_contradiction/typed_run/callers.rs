//! Which tests name the owner when other types have a function of its name
//! (#21671).

use super::decimals::FloatType;
use super::values::IntType;
use crate::analysis::RustIndex;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::HasGenericArgs;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, SyntaxToken, ast};

/// The types of the standard library whose `from` calls none of the crate's.
const LIBRARY_TYPES: [&str; 8] = [
    "Arc", "Box", "Cow", "PathBuf", "Rc", "String", "Vec", "char",
];

/// Whether every mention of the owner's name in `test` is `Other::name`, for
/// a type that has its own function of that name.
pub(super) fn names_only_others(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    let body = mask_comments_and_strings(test.body.as_str());
    let Some(holders) = holders_of(&body, &owner.name) else {
        return false;
    };
    let Some(file) = index.files().get(&test.file) else {
        return false;
    };
    let source = &file.data().source;
    holders.iter().all(|holder| {
        let of_the_crate = || {
            index.functions().iter().any(|function| {
                function.name == owner.name
                    && matches!(&function.impl_context,
                        FunctionImplContext::Impl { self_type } if self_type == holder)
            })
        };
        let of_the_library = || {
            LIBRARY_TYPES.contains(holder)
                || IntType::named(holder).is_some()
                || FloatType::named(holder).is_some()
        };
        holder != self_type
            // Another name for the owner's type.
            && !source.contains(&format!(" as {holder}"))
            && !source.contains(&format!("type {holder}"))
            && (of_the_crate() || of_the_library())
    })
}

/// The `Other` of each `Other::name`. `None` when `name` stands alone, behind
/// a dot or behind anything else.
fn holders_of<'b>(body: &'b str, name: &str) -> Option<Vec<&'b str>> {
    let in_a_name = |character: char| character.is_alphanumeric() || character == '_';
    let mut holders = Vec::new();
    for (at, _) in body.match_indices(name) {
        let (before, after) = (body.get(..at)?, body.get(at + name.len()..)?);
        if before.ends_with(in_a_name) || after.starts_with(in_a_name) {
            continue;
        }
        let before = before.strip_suffix("::")?;
        let holder = before.rsplit(|character| !in_a_name(character)).next()?;
        holders.push(holder);
    }
    holders
        .iter()
        .all(|holder| !holder.is_empty())
        .then_some(holders)
}

/// Whether some file of the crate or its tests may call the `from` of a
/// `From` for `ty` without that name: through `into`, a bound such as
/// `T: From<i32>`, or the `?` of a function whose error may be a `ty`.
pub(super) fn converts_unnamed(ty: &str, index: &RustIndex) -> bool {
    let mut files = index.files().values();
    files.any(|file| file_converts_unnamed(ty, &file.data().source))
}

fn file_converts_unnamed(ty: &str, source: &str) -> bool {
    let Some(parsed) = parse_clean_source_file_memoized(source) else {
        return true;
    };
    let file = parsed.tree();
    let tokens = file.syntax().descendants_with_tokens();
    let mut tokens = tokens.filter_map(|element| element.into_token());
    tokens.any(|token| match token.kind() {
        SyntaxKind::IDENT => match token.text() {
            "into" | "Into" | "try_into" | "TryInto" => true,
            // `#[serde(from = "i32")]`.
            "from" => token
                .parent_ancestors()
                .any(|node| ast::Attr::can_cast(node.kind())),
            // `ty::try_from` calls it, and so may `T::try_from`.
            "try_from" => !is_declared(&token) && !behind_a_library_type(&token),
            "From" | "TryFrom" => !names_an_implemented_trait(&token),
            _ => false,
        },
        SyntaxKind::QUESTION => may_return_as_error(&token, ty),
        _ => false,
    })
}

/// `fn try_from` of another type.
fn is_declared(token: &SyntaxToken) -> bool {
    let named = token.parent().and_then(ast::Name::cast);
    named.is_some_and(|name| {
        name.syntax()
            .parent()
            .is_some_and(|item| ast::Fn::can_cast(item.kind()))
    })
}

/// `u8` in `u8::try_from`.
fn behind_a_library_type(token: &SyntaxToken) -> bool {
    let before = std::iter::successors(token.prev_token(), SyntaxToken::prev_token);
    let mut before = before.filter(|token| !token.kind().is_trivia());
    let mut colons = 0;
    before
        .find(|token| {
            let colon = matches!(token.kind(), SyntaxKind::COLON | SyntaxKind::COLON2);
            colons += usize::from(colon);
            !colon
        })
        .is_some_and(|holder| colons > 0 && IntType::named(holder.text()).is_some())
}

/// Whether `token` is in the trait of an `impl From<i32> for Row`, or in a
/// `use`, neither of which calls anything.
fn names_an_implemented_trait(token: &SyntaxToken) -> bool {
    token.parent_ancestors().any(|node| {
        ast::Use::can_cast(node.kind())
            || ast::Impl::cast(node).is_some_and(|block| {
                block.trait_().is_some_and(|held| {
                    held.syntax()
                        .text_range()
                        .contains_range(token.text_range())
                })
            })
    })
}

/// Whether the `?` may turn an error into a `ty`: always, unless the function
/// around it returns an `Option`, or a `Result` whose error is spelled as
/// something else.
fn may_return_as_error(question: &SyntaxToken, ty: &str) -> bool {
    // `T: ?Sized`.
    if question
        .parent()
        .is_some_and(|node| ast::TypeBound::can_cast(node.kind()))
    {
        return false;
    }
    let callable = question.parent_ancestors().find(|node: &SyntaxNode| {
        matches!(
            node.kind(),
            SyntaxKind::FN
                | SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::BLOCK_EXPR
                | SyntaxKind::MACRO_RULES
        ) && ast::BlockExpr::cast(node.clone()).is_none_or(|block| block.modifier().is_some())
    });
    let returned = callable
        .and_then(ast::Fn::cast)
        .and_then(|function| function.ret_type()?.ty());
    let Some(ast::Type::PathType(returned)) = returned else {
        return true;
    };
    let Some(segment) = returned.path().and_then(|path| path.segment()) else {
        return true;
    };
    let arguments = segment.generic_arg_list().into_iter();
    let arguments: Vec<_> = arguments.flat_map(|list| list.generic_args()).collect();
    let name = segment.name_ref().map(|name| name.text().to_string());
    match (name.as_deref(), arguments.as_slice()) {
        (Some("Option"), [_]) => false,
        (Some("Result"), [_, error]) => !is_a_known_other_error(error.syntax(), ty),
        _ => true,
    }
}

/// Whether the error type is one that no `type` or `use .. as` can make a
/// `ty`: `String`, `()`, an integer or a box of a trait object.
fn is_a_known_other_error(error: &SyntaxNode, ty: &str) -> bool {
    let text: String = error.text().to_string().split_whitespace().collect();
    let plain = matches!(text.as_str(), "()" | "String" | "std::string::String")
        || IntType::named(&text).is_some()
        || text.starts_with("Box<dyn");
    plain && text != ty
}

#[cfg(test)]
mod tests;
