//! A reader of the latest appended row can select an element left untouched
//! by a value edit. Read only fixed-width literal rows and literal indices.

use crate::analysis::language::python::rustpython_substrate::{
    Parse,
    ast::{self, Expr, Ranged},
};

#[derive(Clone, Copy)]
pub(super) enum UnestablishedSlot {
    Unchanged(usize),
    Unresolved,
}

pub(super) struct AppendedRow {
    unchanged: Vec<bool>,
}

impl AppendedRow {
    pub(super) fn between(old: &str, new: &str) -> Option<Self> {
        if !new.contains(',') {
            return None;
        }
        let old = appended_elements(old)?;
        let new = appended_elements(new)?;
        if old.len() != new.len() {
            return None;
        }
        let unchanged: Vec<_> = old.iter().zip(&new).map(|(a, b)| a == b).collect();
        (unchanged.contains(&true) && unchanged.contains(&false)).then_some(Self { unchanged })
    }

    /// A single returned expression of the form self.<record>[-1][index].
    pub(super) fn unestablished_slot<'a>(
        &self,
        mut statements: impl Iterator<Item = &'a str>,
        name: &str,
    ) -> Option<UnestablishedSlot> {
        let first = statements.next()?;
        let (source, binding) = if let Some(second) = statements.next() {
            if statements.next().is_some() {
                return None;
            }
            let (name, value) = first.split_once('=')?;
            let name = name.trim();
            // A single local bound to an integer; calls, compound targets or
            // an intervening effect could observe something other than the slot.
            if name.is_empty()
                || !name
                    .chars()
                    .all(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
            {
                return None;
            }
            let value = literal_index(&Expr::parse(value.trim(), "<row index>").ok()?)?;
            (second.strip_prefix("return ")?, Some((name, value)))
        } else {
            (first.strip_prefix("return ")?, None)
        };
        let Expr::Subscript(slot) = Expr::parse(source, "<row reader>").ok()? else {
            return None;
        };
        let Expr::Subscript(row) = slot.value.as_ref() else {
            return None;
        };
        // A slice can return the changed element as part of a row or subrow.
        // It is a value reader outside the scalar-index rule.
        if matches!(row.slice.as_ref(), Expr::Slice(_))
            || matches!(slot.slice.as_ref(), Expr::Slice(_))
        {
            return None;
        }
        let Expr::Attribute(attr) = row.value.as_ref() else {
            return None;
        };
        if attr.attr.as_str() != name
            || !matches!(attr.value.as_ref(), Expr::Name(n) if n.id.as_str() == "self")
        {
            return None;
        }
        let resolve = |index: &Expr| {
            literal_index(index).or_else(|| match (index, binding) {
                (Expr::Name(index), Some((name, value))) if index.id.as_str() == name => {
                    Some(value)
                }
                _ => None,
            })
        };
        if resolve(&row.slice) != Some(-1) {
            return Some(UnestablishedSlot::Unresolved);
        }
        let position = resolve(&slot.slice).and_then(|index| {
            if index < 0 {
                self.unchanged.len().checked_add_signed(index)
            } else {
                usize::try_from(index).ok()
            }
        });
        match position.and_then(|pos| self.unchanged.get(pos).map(|same| (pos, *same))) {
            Some((_, false)) => None,
            Some((pos, true)) => Some(UnestablishedSlot::Unchanged(pos)),
            None => Some(UnestablishedSlot::Unresolved),
        }
    }
}

fn appended_elements(source: &str) -> Option<Vec<&str>> {
    let source = source.trim();
    let Expr::Call(mut call) = Expr::parse(source, "<append>").ok()? else {
        return None;
    };
    if !matches!(call.func.as_ref(), Expr::Attribute(attr) if attr.attr.as_str() == "append")
        || !call.keywords.is_empty()
        || call.args.len() != 1
    {
        return None;
    }
    let Expr::List(list) = call.args.pop()? else {
        return None;
    };
    // Equal source spans identify the same expression. A string can itself
    // contain text that resembles an AST debug range.
    list.elts
        .iter()
        .map(|element| {
            if matches!(element, Expr::Starred(_)) {
                return None;
            }
            source.get(usize::from(element.start())..usize::from(element.end()))
        })
        .collect()
}

fn literal_index(expr: &Expr) -> Option<isize> {
    let (integer, negative) = match expr {
        Expr::Constant(value) => (&value.value, false),
        Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::USub => {
            let Expr::Constant(value) = unary.operand.as_ref() else {
                return None;
            };
            (&value.value, true)
        }
        _ => return None,
    };
    let ast::Constant::Int(value) = integer else {
        return None;
    };
    let value: isize = value.to_string().parse().ok()?;
    if negative {
        value.checked_neg()
    } else {
        Some(value)
    }
}
