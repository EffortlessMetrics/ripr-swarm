//! #23408: [the rule](super) for a type with generic parameters.
//!
//! Inside `impl<A, B> Pair<A, B>`, the type `Pair<A, B>` is `Self`, and so is
//! it in the definition of `Pair` itself. The bare name `Pair` leaves its
//! arguments to inference, and a defaulted parameter can make `Pair::new()`
//! another type than `Self::new()`. It is read as `Self` only where the type is
//! settled elsewhere: in a pattern of an `impl` whose arguments are all its own
//! parameters, and in what the function returns, which takes it from the declared return type.
//! A type whose parameters are all lifetimes has no such choice.
//!
//! Each side of a pair is read alone: every mention shown to be the
//! implementing type is replaced by one mark, and the two lines have to be the
//! same text then.

use super::{
    ParsedSide, PathStartUse, SELF_TYPE, declared_type, holder_is_token_blind, path_start_use,
    walk_to_self_type,
};
use ra_ap_syntax::ast::{HasArgList, HasGenericArgs, HasGenericParams, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, ast};

/// Stands for the implementing type; no Rust source holds it outside a text.
const MARK: &str = "\u{0}";

/// Derives of the standard library: they act on the fields' types, not on how
/// these are written.
const STANDARD_DERIVES: [&str; 9] = [
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Eq",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
];

/// Whether the two lines are one text once the implementing type is written
/// the same way in both.
pub(super) fn is_one_line(
    (new, new_line, added): (&ParsedSide, usize, &str),
    (old, old_line, removed): (&ParsedSide, usize, &str),
) -> bool {
    marked_line(new, new_line, added)
        .is_some_and(|marked| Some(marked) == marked_line(old, old_line, removed))
}

/// `text` with each mention of the implementing type marked, and that type as
/// the `impl` or the definition spells it. `None` when there is no mention, or
/// when two mean different types.
fn marked_line(side: &ParsedSide, line: usize, text: &str) -> Option<(String, String)> {
    let start = side.line_start(line)?;
    let (mut marked, mut done, mut known) = (String::new(), 0, None);
    for (column, piece) in super::pieces(text) {
        if column < done {
            continue;
        }
        let Some((range, self_type)) = side
            .token_at(line, column)
            .filter(|token| token.text() == piece)
            .and_then(|token| mention(&token))
        else {
            continue;
        };
        if *known.get_or_insert_with(|| self_type.clone()) != self_type {
            return None;
        }
        // An argument list may run over to the next line.
        let end = usize::from(range.end()).checked_sub(start)?;
        marked.push_str(text.get(done..column)?);
        marked.push_str(MARK);
        text.get(column..end)?;
        done = end;
    }
    marked.push_str(text.get(done..)?);
    Some((marked, known?))
}

/// Where `token` starts a mention of the type its `impl` implements, or of the
/// type whose definition holds it, and that type's spelling.
fn mention(token: &SyntaxToken) -> Option<(TextRange, String)> {
    let is_self = token.kind() == SyntaxKind::SELF_TYPE_KW;
    if !is_self && token.kind() != SyntaxKind::IDENT {
        return None;
    }
    let segment = token
        .parent()
        .and_then(ast::NameRef::cast)?
        .syntax()
        .parent()
        .and_then(ast::PathSegment::cast)?;
    let (name, arguments, holder) = match walk_to_self_type(token, None)? {
        holder if ast::Impl::can_cast(holder.kind()) => {
            let (name, arguments) = bare_self_type(&ast::Impl::cast(holder.clone())?)?;
            (name, arguments, holder)
        }
        holder => {
            let (name, arguments) = defined_type(&holder)?;
            (name, arguments, holder)
        }
    };
    // With the name known, nothing on the way may give it another meaning.
    walk_to_self_type(token, Some(&name))?;
    let (declaration, owns_value) = declared_type(&holder, &name)?;
    let self_type = format!("{name}{arguments}");
    if is_self {
        return path_start_use(token).map(|_| (token.text_range(), self_type));
    }
    if token.text() != name || segment.coloncolon_token().is_some() {
        return None;
    }
    let path = segment.syntax().parent().and_then(ast::Path::cast)?;
    if path.qualifier().is_some() {
        return None;
    }
    let only_lifetimes = ast::AnyHasGenericParams::cast(declaration.clone())?
        .generic_param_list()
        .is_none_or(|list| {
            list.generic_params()
                .all(|param| matches!(param, ast::GenericParam::LifetimeParam(_)))
        });
    if let Some(list) = segment.generic_arg_list() {
        return (compact(list.syntax()) == arguments)
            .then(|| (segment.syntax().text_range(), self_type));
    }
    let usage = path_start_use(token)?;
    if usage == PathStartUse::Value && !owns_value {
        return None;
    }
    (only_lifetimes || is_settled_elsewhere(&path, &declaration, &holder, &self_type))
        .then(|| (token.text_range(), self_type))
}

/// `impl Pair<A, B>` or `impl Trait for Pair<A, B>`: the name, and the
/// arguments without white space.
fn bare_self_type(implementation: &ast::Impl) -> Option<(String, String)> {
    let ast::Type::PathType(self_type) = implementation.self_ty()? else {
        return None;
    };
    let path = self_type.path()?;
    let segment = path.segment()?;
    if path.qualifier().is_some() || segment.coloncolon_token().is_some() {
        return None;
    }
    let arguments = segment
        .generic_arg_list()
        .map_or_else(String::new, |list| compact(list.syntax()));
    Some((segment.name_ref()?.text().to_string(), arguments))
}

/// The type `definition` declares, applied to its own parameters.
fn defined_type(definition: &SyntaxNode) -> Option<(String, String)> {
    let name = definition.children().find_map(ast::Name::cast)?;
    let parameters = definition
        .children()
        .find_map(ast::GenericParamList::cast)
        .map(|list| {
            list.generic_params()
                .map(|param| match param {
                    ast::GenericParam::TypeParam(param) => {
                        param.name().map(|name| name.text().to_string())
                    }
                    ast::GenericParam::ConstParam(param) => {
                        param.name().map(|name| name.text().to_string())
                    }
                    ast::GenericParam::LifetimeParam(param) => param
                        .lifetime()
                        .map(|lifetime| lifetime.syntax().text().to_string()),
                })
                .collect::<Option<Vec<_>>>()
        });
    let arguments = match parameters {
        Some(names) => format!("<{}>", names?.join(",")),
        None => String::new(),
    };
    Some((name.text().to_string(), arguments))
}

/// Whether a definition carries only attributes that do not care how a field's
/// type is written.
pub(super) fn definition_is_token_blind(definition: &SyntaxNode) -> bool {
    definition
        .children()
        .filter_map(ast::Attr::cast)
        .all(|attribute| {
            super::attribute_is_token_blind(&attribute) || derives_the_standard_way(&attribute)
        })
}

fn derives_the_standard_way(attribute: &ast::Attr) -> bool {
    let text = compact(attribute.syntax());
    text.strip_prefix("#[derive(")
        .and_then(|rest| rest.strip_suffix(")]"))
        .is_some_and(|names| {
            names
                .split(',')
                .filter(|name| !name.is_empty())
                .all(|name| STANDARD_DERIVES.contains(&name))
        })
}

fn compact(node: &SyntaxNode) -> String {
    node.text()
        .to_string()
        .split_whitespace()
        .collect::<String>()
        .replace(",>", ">")
}

/// Whether the arguments the bare `path` leaves out follow from the code around
/// it: a pattern, or a value of the type that the function returns.
fn is_settled_elsewhere(
    path: &ast::Path,
    declaration: &SyntaxNode,
    holder: &SyntaxNode,
    self_type: &str,
) -> bool {
    let Some(mut user) = path.syntax().parent() else {
        return false;
    };
    // `Tree::Leaf` is a value of the type; `Tree::new` may be anything.
    if let Some(longer) = ast::Path::cast(user.clone()) {
        let is_variant = longer
            .segment()
            .and_then(|segment| segment.name_ref())
            .zip(ast::Enum::cast(declaration.clone()).and_then(|declared| declared.variant_list()))
            .is_some_and(|(name, variants)| {
                variants
                    .variants()
                    .any(|variant| variant.name().is_some_and(|own| own.text() == name.text()))
            });
        let Some(outer) = longer.syntax().parent().filter(|_| is_variant) else {
            return false;
        };
        user = outer;
    }
    match user.kind() {
        SyntaxKind::RECORD_PAT | SyntaxKind::TUPLE_STRUCT_PAT | SyntaxKind::PATH_PAT => {
            ast::Impl::cast(holder.clone()).is_some_and(|own| takes_only_its_parameters(&own))
        }
        SyntaxKind::RECORD_EXPR => is_returned(&user, self_type),
        SyntaxKind::PATH_EXPR => {
            let call = user
                .parent()
                .and_then(ast::CallExpr::cast)
                .filter(|call| call.expr().is_some_and(|callee| *callee.syntax() == user));
            match call {
                Some(call) => is_returned(call.syntax(), self_type),
                None => is_returned(&user, self_type),
            }
        }
        _ => false,
    }
}

/// Whether every argument of the implemented type is a parameter of the `impl`
/// or a lifetime. In `impl Pair<u8>` the pattern `Self(v)` makes the `1` of
/// `Pair(1)` a `u8`, which `Pair(v)` leaves an `i32`. A parameter can decide no
/// literal: the code would not compile.
fn takes_only_its_parameters(implementation: &ast::Impl) -> bool {
    let parameters: Vec<String> = implementation
        .generic_param_list()
        .into_iter()
        .flat_map(|list| list.generic_params())
        .filter_map(|parameter| match parameter {
            ast::GenericParam::TypeParam(own) => own.name(),
            ast::GenericParam::ConstParam(own) => own.name(),
            ast::GenericParam::LifetimeParam(_) => None,
        })
        .map(|name| name.text().to_string())
        .collect();
    let Some(ast::Type::PathType(self_type)) = implementation.self_ty() else {
        return false;
    };
    self_type
        .path()
        .and_then(|path| path.segment())
        .and_then(|segment| segment.generic_arg_list())
        .is_none_or(|list| {
            list.generic_args().all(|argument| {
                matches!(argument, ast::GenericArg::LifetimeArg(_))
                    || parameters.contains(&compact(argument.syntax()))
            })
        })
}

/// Whether the value of `expression` is what its function returns, as the type
/// itself or in one `Ok(..)` or `Some(..)`.
fn is_returned(expression: &SyntaxNode, self_type: &str) -> bool {
    let (mut value, mut wrapped) = (expression.clone(), false);
    loop {
        let Some(parent) = value.parent() else {
            return false;
        };
        match parent.kind() {
            SyntaxKind::ARG_LIST if !wrapped => {
                let Some(call) = parent.parent().and_then(ast::CallExpr::cast) else {
                    return false;
                };
                let wraps = call.expr().is_some_and(|callee| {
                    matches!(callee.syntax().text().to_string().as_str(), "Ok" | "Some")
                });
                if !wraps || call.arg_list().is_none_or(|list| list.args().count() != 1) {
                    return false;
                }
                wrapped = true;
                value = call.syntax().clone();
            }
            SyntaxKind::RETURN_EXPR => {
                let function = parent.ancestors().find(|node| {
                    matches!(node.kind(), SyntaxKind::FN | SyntaxKind::CLOSURE_EXPR)
                        || is_a_scope_of_its_own(node)
                });
                return function
                    .and_then(ast::Fn::cast)
                    .is_some_and(|function| returns(&function, self_type, wrapped));
            }
            SyntaxKind::STMT_LIST => {
                let is_tail = ast::StmtList::cast(parent.clone())
                    .and_then(|list| list.tail_expr())
                    .is_some_and(|tail| *tail.syntax() == value);
                let Some(block) = parent.parent().filter(|_| is_tail) else {
                    return false;
                };
                if is_a_scope_of_its_own(&block) {
                    return false;
                }
                if let Some(function) = block.parent().and_then(ast::Fn::cast) {
                    return returns(&function, self_type, wrapped);
                }
                value = block;
            }
            // The condition or the matched value is not a result.
            SyntaxKind::IF_EXPR => {
                let is_condition = ast::IfExpr::cast(parent.clone())
                    .and_then(|branch| branch.condition())
                    .is_some_and(|condition| *condition.syntax() == value);
                if is_condition {
                    return false;
                }
                value = parent;
            }
            SyntaxKind::MATCH_ARM => {
                let is_result = ast::MatchArm::cast(parent.clone())
                    .and_then(|arm| arm.expr())
                    .is_some_and(|result| *result.syntax() == value);
                let Some(matched) = parent
                    .parent()
                    .and_then(|list| list.parent())
                    .filter(|_| is_result)
                else {
                    return false;
                };
                value = matched;
            }
            SyntaxKind::PAREN_EXPR => value = parent,
            _ => return false,
        }
    }
}

/// An `async`, `const`, `try` or labeled block: its tail is not the
/// function's.
fn is_a_scope_of_its_own(node: &SyntaxNode) -> bool {
    ast::BlockExpr::can_cast(node.kind())
        && node.children_with_tokens().any(|child| {
            matches!(
                child.kind(),
                SyntaxKind::ASYNC_KW
                    | SyntaxKind::GEN_KW
                    | SyntaxKind::CONST_KW
                    | SyntaxKind::TRY_KW
                    | SyntaxKind::LABEL
            )
        })
}

/// Whether `function` declares that it returns the type, or with `wrapped` a
/// type that takes it as its first argument (`io::Result<Self>`).
fn returns(function: &ast::Fn, self_type: &str, wrapped: bool) -> bool {
    let Some(returned) = function.ret_type().and_then(|declared| declared.ty()) else {
        return false;
    };
    let named = if wrapped {
        let ast::Type::PathType(outer) = returned else {
            return false;
        };
        let first = outer
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.generic_arg_list())
            .and_then(|list| list.generic_args().next());
        match first {
            Some(ast::GenericArg::TypeArg(first)) => first.ty(),
            _ => None,
        }
    } else {
        Some(returned)
    };
    named.is_some_and(|named| {
        let named = compact(named.syntax());
        named == SELF_TYPE || named == self_type
    })
}

/// Whether every item around `node` is free of attribute macros.
pub(super) fn surroundings_are_token_blind(node: &SyntaxNode) -> bool {
    node.ancestors()
        .skip(1)
        .all(|outer| holder_is_token_blind(&outer))
}
