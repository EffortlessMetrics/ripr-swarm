//! `text.parse()` (#21656). The parser is the one of the standard library.

use super::decimals::{self, FloatType};
use super::reader::Type;
use super::values::{Data, IntType};
use ra_ap_syntax::ast::{self, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};
use std::fmt::Debug;
use std::num::{IntErrorKind, ParseIntError};
use std::str::FromStr;

/// `ty::from_str_radix(text, radix)`.
pub(super) fn digits(text: &Data, radix: &Data, ty: IntType) -> Option<Data> {
    let (Data::Text(text), Data::Int(radix @ 2..=36, _)) = (text, radix) else {
        return None;
    };
    let radix = u32::try_from(*radix).ok()?;
    let spelled = text.strip_prefix('+').unwrap_or(text);
    let unsigned = spelled.strip_prefix('-').filter(|_| ty.signed());
    let plain = !spelled.is_empty()
        && unsigned
            .unwrap_or(spelled)
            .chars()
            .all(|c| c.is_digit(radix));
    if plain {
        // A number past the type is an error of one kind or the other.
        let value = i128::from_str_radix(text, radix).ok()?;
        return super::integers::fitted(&Data::Int(value, IntType::named("i64")), ty);
    }
    let refused = Data::Refusal("no number".to_string());
    Some(Data::Variant("Err", Some(Box::new(refused))))
}

/// `Ok(..)` or `Err(..)` for a text read as the type.
pub(super) fn parse(text: &Data, ty: &Type) -> Option<Data> {
    let Data::Text(text) = text else {
        return None;
    };
    let read = match ty {
        Type::Int(ty) => {
            let read = match ty.spelling() {
                "u8" => integer::<u8>(text),
                "u16" => integer::<u16>(text),
                "u32" => integer::<u32>(text),
                "u64" => integer::<u64>(text),
                "i8" => integer::<i8>(text),
                "i16" => integer::<i16>(text),
                "i32" => integer::<i32>(text),
                "i64" => integer::<i64>(text),
                "usize" => integer::<usize>(text),
                "isize" => integer::<isize>(text),
                _ => return None,
            };
            match read {
                Ok(value) if ty.holds(value) => Ok(Data::Int(value, Some(*ty))),
                // Whether a number fits depends on the target.
                Ok(_) => return None,
                Err(error) => {
                    let too_large = matches!(
                        error.kind(),
                        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow
                    );
                    if too_large && ty.pointer_sized() {
                        return None;
                    }
                    Err(format!("{error:?}"))
                }
            }
        }
        Type::Float(FloatType::Single) => {
            let decimal = |value: f32| {
                let ty = Some(FloatType::Single);
                decimals::literal(f64::from(value), ty)
            };
            other::<f32>(text).map(decimal)
        }
        Type::Float(ty) => other::<f64>(text).map(|value| decimals::literal(value, Some(*ty))),
        Type::Bool => other::<bool>(text).map(Data::Bool),
        Type::Char => other::<char>(text).map(Data::Char),
        Type::Text => Ok(Data::Text(text.clone())),
        _ => return None,
    };
    Some(match read {
        Ok(value) => Data::Variant("Ok", Some(Box::new(value))),
        Err(error) => Data::Variant("Err", Some(Box::new(Data::Refusal(error)))),
    })
}

fn integer<T: FromStr<Err = ParseIntError>>(text: &str) -> Result<i128, ParseIntError>
where
    i128: TryFrom<T>,
{
    // Every one of these types fits.
    text.parse::<T>()
        .map(|value| i128::try_from(value).unwrap_or(i128::MAX))
}

fn other<T: FromStr>(text: &str) -> Result<T, String>
where
    T::Err: Debug,
{
    text.parse::<T>().map_err(|error| format!("{error:?}"))
}

/// What stands around the call holds the parsed value itself, or an `Option`
/// or `Result` of it.
#[derive(Clone, Copy)]
enum Held {
    Alone,
    Option,
    Result,
}

/// The type that a `parse()` or an `into()` without one takes from the declared
/// type of the `let`, the field or the function that its value goes to.
pub(super) fn wanted_type(
    call: &ast::MethodCallExpr,
    of_a_field: impl Fn(&ast::RecordExprField) -> Option<ast::Type>,
) -> Option<ast::Type> {
    let mut held = if matches!(call.name_ref()?.text(), "parse" | "try_into") {
        Held::Result
    } else {
        Held::Alone
    };
    // `Err(text.into())`: the variant, and the place of its type.
    let mut variant: Option<(&str, usize)> = None;
    let mut node: SyntaxNode = call.syntax().clone();
    let declared = loop {
        let parent = node.parent()?;
        if let Some(next) = ast::MethodCallExpr::cast(parent.clone()) {
            // Else the value is an argument.
            if next.receiver()?.syntax() != &node || variant.is_some() {
                return None;
            }
            held = match (held, next.name_ref()?.text().to_string().as_str()) {
                (Held::Result, "ok") => Held::Option,
                (Held::Result, "map_err") => Held::Result,
                (Held::Option, "ok_or" | "ok_or_else") => Held::Result,
                (
                    Held::Option | Held::Result,
                    "unwrap" | "expect" | "unwrap_or" | "unwrap_or_else" | "unwrap_or_default",
                ) => Held::Alone,
                _ => return None,
            };
        } else if ast::TryExpr::can_cast(parent.kind()) {
            if matches!(held, Held::Alone) {
                return None;
            }
            held = Held::Alone;
        } else if ast::ArgList::can_cast(parent.kind()) {
            let ast::Expr::PathExpr(made) = ast::CallExpr::cast(parent.parent()?)?.expr()? else {
                return None;
            };
            let place = match made.syntax().text().to_string().as_str() {
                "Some" => ("Option", 0),
                "Ok" => ("Result", 0),
                "Err" => ("Result", 1),
                _ => return None,
            };
            if !matches!(held, Held::Alone) || variant.replace(place).is_some() {
                return None;
            }
            node = parent.parent()?;
            continue;
        } else if let Some(field) = ast::RecordExprField::cast(parent.clone()) {
            break of_a_field(&field)?;
        } else if let Some(statement) = ast::LetStmt::cast(parent.clone()) {
            break statement.ty()?;
        } else if ast::ReturnExpr::can_cast(parent.kind()) {
            let function = parent.ancestors().find(|node| {
                ast::Fn::can_cast(node.kind()) || ast::ClosureExpr::can_cast(node.kind())
            })?;
            break ast::Fn::cast(function)?.ret_type()?.ty()?;
        } else if ast::StmtList::can_cast(parent.kind()) {
            // The tail of a function; a statement has a node of its own.
            let function = ast::Fn::cast(parent.parent()?.parent()?)?;
            function.name()?;
            break function.ret_type()?.ty()?;
        } else if !ast::ParenExpr::can_cast(parent.kind()) {
            return None;
        }
        node = parent;
    };
    match (held, variant) {
        (Held::Alone, None) => Some(declared),
        (Held::Alone, Some((wrapper, place))) => part(declared, wrapper, place),
        (Held::Option, _) => part(declared, "Option", 0),
        (Held::Result, _) => part(declared, "Result", 0),
    }
}

/// The type at `place` of `Result<T, E>`, for `Result` as the `wrapper`.
fn part(declared: ast::Type, wrapper: &str, place: usize) -> Option<ast::Type> {
    let ast::Type::PathType(path) = declared else {
        return None;
    };
    let segment = path.path()?.segment()?;
    if segment.name_ref()?.text() != wrapper {
        return None;
    }
    match segment.generic_arg_list()?.generic_args().nth(place)? {
        ast::GenericArg::TypeArg(part) => part.ty(),
        _ => None,
    }
}
