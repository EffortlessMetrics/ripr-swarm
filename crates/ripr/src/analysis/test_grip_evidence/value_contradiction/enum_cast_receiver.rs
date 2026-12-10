//! #17347: read a method that uses its receiver only as `*self as <int>`
//! (a fieldless enum cast to its discriminant) through the both-versions
//! fold.
//!
//! `fn to_level(&self) -> Option<Level> { Level::from_usize(*self as usize) }`
//! against a seeded `Level::from_usize((*self as usize).min(4))` returns the
//! same value for every variant whose discriminant is at most 4. A test that
//! calls it only on such variants (`LevelFilter::Error.to_level()`) passes on
//! both versions, so its exact assertion cannot reveal the change. The fold
//! could not say so: a receiver is read only through record fields, so the
//! cast left the owner unread and infection defaulted to yes.
//!
//! The reading is a rewrite into what the fold already evaluates. Every
//! `*self as T` becomes one integer parameter of type `T`, and a call spelled
//! `Type::Variant.name()` passes that variant's declared discriminant. The
//! discriminants come from the one `enum` declared beside the owner's `impl`
//! block. Nothing here evaluates anything new, and the caller uses the
//! reading only for "the versions agree at this call": it can withhold
//! credit and cannot grant it.

use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::syntax::{parse_clean_source_file, parse_clean_source_file_memoized};
use ra_ap_syntax::{
    AstNode, SyntaxKind, TextRange, TextSize,
    ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName},
};
use std::collections::BTreeMap;

use super::{strip_parens, whole_integer_literal};

/// The parameter the receiver's discriminant becomes in the free form. An
/// owner that already spells it is not read.
const DISCRIMINANT_PARAMETER: &str = "ripr_receiver_discriminant";

/// The declared discriminant of every variant of an owner's fieldless self
/// enum, by variant name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct ReceiverDiscriminants {
    self_type: String,
    variants: BTreeMap<String, i128>,
}

impl ReceiverDiscriminants {
    /// The discriminants of `owner`'s self type, read from `source` (the
    /// owner's file), or `None` when they are not established.
    ///
    /// Established means: `owner` is the one method of its name in an `impl`
    /// block whose self type is a bare name, exactly one `enum` of that name
    /// is declared in the file, and it sits in the same module scope as the
    /// `impl` block (an item declared in a scope is what a bare name there
    /// resolves to). The enum has no generics, every variant is a unit
    /// variant without attributes (a `cfg` could remove one and shift the
    /// rest), and every explicit discriminant is one integer literal. An
    /// implicit discriminant is the previous one plus one, starting at zero.
    pub(in crate::analysis) fn beside_owner(source: &str, owner: &FunctionSummary) -> Option<Self> {
        let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
            return None;
        };
        // Cheap refusal before the file is parsed: only an owner that casts
        // its receiver is read here.
        if !owner.body.as_str().contains("self as ") {
            return None;
        }
        let parse = parse_clean_source_file(source)?;
        let root = parse.tree();
        let mut enums = root
            .syntax()
            .descendants()
            .filter_map(ast::Enum::cast)
            .filter(|item| item.name().is_some_and(|name| name.text() == *self_type));
        let (Some(declaration), None) = (enums.next(), enums.next()) else {
            return None;
        };
        let mut owners = root
            .syntax()
            .descendants()
            .filter_map(ast::Impl::cast)
            .filter(|block| {
                block
                    .self_ty()
                    .is_some_and(|ty| ty.syntax().text().to_string().trim() == *self_type)
            })
            .filter(|block| {
                block.assoc_item_list().is_some_and(|items| {
                    items.assoc_items().any(|item| match item {
                        ast::AssocItem::Fn(function) => function_is_owner(&function, source, owner),
                        _ => false,
                    })
                })
            });
        let (Some(block), None) = (owners.next(), owners.next()) else {
            return None;
        };
        if block.syntax().parent() != declaration.syntax().parent() {
            return None;
        }
        // The shared scope is a module or the file: a function body may hold
        // statements that rebind nothing by name, yet it is not worth a rule.
        let scope = block.syntax().parent()?;
        if !(ast::SourceFile::can_cast(scope.kind()) || ast::ItemList::can_cast(scope.kind())) {
            return None;
        }
        // A type alias, struct, union or `use` of the same name beside the
        // declaration cannot compile, so the bare name is this enum.
        Some(Self {
            self_type: self_type.clone(),
            variants: declared_discriminants(&declaration)?,
        })
    }

    /// Whether every variant's discriminant is a value of the integer type
    /// `ty`, so `variant as ty` is the discriminant unchanged. Pointer-sized
    /// types are held to the 16 bits every target has.
    fn fit(&self, ty: &str) -> bool {
        let Some((low, high)) = cast_target_range(ty) else {
            return false;
        };
        self.variants
            .values()
            .all(|value| (low..=high).contains(value))
    }

    /// The discriminants, in ascending order.
    pub(super) fn values(&self) -> impl Iterator<Item = i128> + '_ {
        let mut values: Vec<i128> = self.variants.values().copied().collect();
        values.sort_unstable();
        values.dedup();
        values.into_iter()
    }

    /// The discriminant argument when `operand` is exactly
    /// `Type::Variant.name()`: a unit variant of the owner's self type,
    /// spelled as a two-segment path, with no argument and no turbofish. A
    /// parenthesized receiver reads the same. `None` for any other receiver:
    /// a binding or a call may hold a variant the assertion does not show.
    pub(super) fn variant_call_argument(&self, operand: &str, name: &str) -> Option<i128> {
        let wrapped = format!("fn ripr_operand() {{ let _ = {operand}\n; }}");
        let parse = parse_clean_source_file_memoized(&wrapped)?;
        let initializer = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::LetStmt::cast)?
            .initializer()?;
        let ast::Expr::MethodCallExpr(call) = initializer else {
            return None;
        };
        if call.name_ref()?.syntax().text() != name
            || call.generic_arg_list().is_some()
            || call.arg_list()?.args().next().is_some()
        {
            return None;
        }
        let ast::Expr::PathExpr(receiver) = strip_parens(call.receiver()?)? else {
            return None;
        };
        let path = receiver.path()?;
        let variant = path.segment()?;
        let qualifier = path.qualifier()?;
        if qualifier.qualifier().is_some()
            || variant.generic_arg_list().is_some()
            || qualifier.segment()?.generic_arg_list().is_some()
            || qualifier.segment()?.name_ref()?.text() != self.self_type
        {
            return None;
        }
        let variant = variant.name_ref()?.text().to_string();
        self.variants.get(&variant).copied()
    }
}

/// Whether `function` is `owner`: the same name, starting within the owner's
/// recorded lines.
fn function_is_owner(function: &ast::Fn, source: &str, owner: &FunctionSummary) -> bool {
    let Some(name) = function.name() else {
        return false;
    };
    if name.text() != owner.name {
        return false;
    }
    let offset: usize = name.syntax().text_range().start().into();
    let line = source.get(..offset).map_or(0, |head| {
        head.bytes().filter(|byte| *byte == b'\n').count() + 1
    });
    (owner.start_line..=owner.end_line).contains(&line)
}

fn declared_discriminants(declaration: &ast::Enum) -> Option<BTreeMap<String, i128>> {
    if declaration.generic_param_list().is_some() || declaration.where_clause().is_some() {
        return None;
    }
    let mut variants = BTreeMap::new();
    let mut next = 0i128;
    for variant in declaration.variant_list()?.variants() {
        if variant.field_list().is_some() || variant.attrs().next().is_some() {
            return None;
        }
        let value = match (variant.eq_token(), variant.const_arg()) {
            (None, None) => next,
            (Some(_), Some(value)) => whole_integer_literal(&value.syntax().text().to_string())?,
            _ => return None,
        };
        next = value.checked_add(1)?;
        if variants
            .insert(variant.name()?.text().to_string(), value)
            .is_some()
        {
            return None;
        }
    }
    (!variants.is_empty()).then_some(variants)
}

fn cast_target_range(ty: &str) -> Option<(i128, i128)> {
    match ty {
        "u8" => Some((0, i128::from(u8::MAX))),
        "u16" | "usize" => Some((0, i128::from(u16::MAX))),
        "u32" => Some((0, i128::from(u32::MAX))),
        "u64" => Some((0, i128::from(u64::MAX))),
        "i8" => Some((i128::from(i8::MIN), i128::from(i8::MAX))),
        "i16" | "isize" => Some((i128::from(i16::MIN), i128::from(i16::MAX))),
        "i32" => Some((i128::from(i32::MIN), i128::from(i32::MAX))),
        "i64" => Some((i128::from(i64::MIN), i128::from(i64::MAX))),
        _ => None,
    }
}

/// `body` (one method) as a free function of the receiver's discriminant,
/// with the integer type every receiver cast names: `&self` or `self`
/// becomes `ripr_receiver_discriminant: T` and each `*self as T` (or
/// `self as T` under a by-value receiver) becomes that parameter.
///
/// `None` unless the method has no other parameter and no generics, the
/// receiver is plain (`&self` or `self`: a `mut`, typed or lifetime-carrying
/// receiver refuses), every `self` in the text is the operand of such a cast
/// (a `self` in a macro's tokens, a field read or a method call refuses),
/// all casts name one primitive integer type, and every discriminant is a
/// value of it.
pub(super) fn discriminant_function(
    body: &str,
    discriminants: &ReceiverDiscriminants,
) -> Option<String> {
    if body.contains(DISCRIMINANT_PARAMETER) {
        return None;
    }
    let parse = parse_clean_source_file_memoized(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if function.generic_param_list().is_some() || function.where_clause().is_some() {
        return None;
    }
    let param_list = function.param_list()?;
    let receiver = param_list.self_param()?;
    if param_list.params().next().is_some()
        || receiver.mut_token().is_some()
        || receiver.ty().is_some()
        || receiver.lifetime().is_some()
    {
        return None;
    }
    let by_reference = receiver.amp_token().is_some();
    let receiver_range = receiver.syntax().text_range();
    let mut edits: Vec<(TextRange, String)> = Vec::new();
    let mut cast_type: Option<String> = None;
    for token in function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::SELF_KW)
    {
        if receiver_range.contains_range(token.text_range()) {
            continue;
        }
        let path = token.parent_ancestors().find_map(ast::PathExpr::cast)?;
        if path.syntax().text() != "self" {
            return None;
        }
        // `*self` under `&self`, bare `self` under a by-value receiver.
        let operand = if by_reference {
            let deref = path.syntax().parent().and_then(ast::PrefixExpr::cast)?;
            if deref.op_kind() != Some(ast::UnaryOp::Deref) {
                return None;
            }
            deref.syntax().clone()
        } else {
            path.syntax().clone()
        };
        let mut operand = operand;
        while let Some(paren) = operand.parent().and_then(ast::ParenExpr::cast) {
            operand = paren.syntax().clone();
        }
        let cast = operand.parent().and_then(ast::CastExpr::cast)?;
        if cast.expr()?.syntax() != &operand {
            return None;
        }
        let ty = cast.ty()?.syntax().text().to_string();
        let ty = ty.trim();
        if cast_type.as_deref().is_some_and(|seen| seen != ty) || !discriminants.fit(ty) {
            return None;
        }
        cast_type = Some(ty.to_string());
        edits.push((
            cast.syntax().text_range(),
            DISCRIMINANT_PARAMETER.to_string(),
        ));
    }
    let cast_type = cast_type?;
    edits.push((
        receiver_range,
        format!("{DISCRIMINANT_PARAMETER}: {cast_type}"),
    ));
    edits.sort_by_key(|(range, _)| range.start());
    let mut text = String::with_capacity(body.len());
    let mut cursor = TextSize::from(0);
    for (range, replacement) in edits {
        if range.start() < cursor {
            return None;
        }
        text.push_str(body.get(usize::from(cursor)..usize::from(range.start()))?);
        text.push_str(&replacement);
        cursor = range.end();
    }
    text.push_str(body.get(usize::from(cursor)..)?);
    Some(text)
}

#[cfg(test)]
mod tests;
