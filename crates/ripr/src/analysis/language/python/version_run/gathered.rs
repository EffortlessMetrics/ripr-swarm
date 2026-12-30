//! Sets, merged dicts, and what their operators and methods give.
//!
//! The order a set hands its items out in is no part of its value, so a loop
//! over one is not read; `sorted`, `len`, `min` and the like do not show it.

use super::{Value, ast, entry};

/// The set of `items`. Python raises for an item that holds a list.
pub(super) fn set(items: Vec<Value>) -> Option<Value> {
    let mut held = Vec::new();
    for item in items {
        add(&mut held, item)?;
    }
    Some(Value::Set(held))
}

pub(super) fn add(held: &mut Vec<Value>, item: Value) -> Option<()> {
    if item.holds_container() {
        return None;
    }
    if !has(held, &item)? {
        held.push(item);
    }
    Some(())
}

pub(super) fn has(items: &[Value], value: &Value) -> Option<bool> {
    let mut held = false;
    for item in items {
        held |= item.equals(value)?;
    }
    Some(held)
}

/// Whether every one of `items` is in `others`.
pub(super) fn within(items: &[Value], others: &[Value]) -> Option<bool> {
    let mut all = true;
    for item in items {
        all &= has(others, item)?;
    }
    Some(all)
}

/// The dict of `(key, value)` items.
pub(super) fn dict(items: Vec<Value>) -> Option<Value> {
    let mut entries = Vec::new();
    for item in items {
        let (Value::Tuple(pair) | Value::List(pair)) = item else {
            return None;
        };
        let [key, value]: [Value; 2] = pair.try_into().ok()?;
        put(&mut entries, key, value)?;
    }
    Some(Value::Dict(entries))
}

/// `entries.update(more)`: a known key keeps its place.
pub(super) fn merge(entries: &mut Vec<(Value, Value)>, more: Vec<(Value, Value)>) -> Option<()> {
    for (key, value) in more {
        put(entries, key, value)?;
    }
    Some(())
}

/// `entries[key] = value`
pub(super) fn put(entries: &mut Vec<(Value, Value)>, key: Value, value: Value) -> Option<()> {
    if entry(entries, &key)?.is_none() {
        entries.push((key, value));
        return Some(());
    }
    let (_, held) = entries
        .iter_mut()
        .find(|(known, _)| known.equals(&key) == Some(true))?;
    *held = value;
    Some(())
}

/// The items of `items` that are, or are not, in `others`.
fn kept(items: &[Value], others: &[Value], shared: bool) -> Option<Vec<Value>> {
    let mut kept = Vec::new();
    for item in items {
        if has(others, item)? == shared {
            kept.push(item.clone());
        }
    }
    Some(kept)
}

/// `left | right` and the like.
pub(super) fn combined(op: &ast::Operator, left: &[Value], right: &[Value]) -> Option<Value> {
    let with = |mut first: Vec<Value>, more: Vec<Value>| {
        first.extend(more);
        first
    };
    Some(Value::Set(match op {
        ast::Operator::BitOr => with(left.to_vec(), kept(right, left, false)?),
        ast::Operator::BitAnd => kept(left, right, true)?,
        ast::Operator::Sub => kept(left, right, false)?,
        ast::Operator::BitXor => with(kept(left, right, false)?, kept(right, left, false)?),
        _ => return None,
    }))
}

/// A method that leaves the set as it is.
pub(super) fn method(items: &[Value], name: &str, arguments: &[Value]) -> Option<Value> {
    if name == "copy" && arguments.is_empty() {
        return Some(Value::Set(items.to_vec()));
    }
    let others = match arguments {
        [Value::Set(others)] => others.clone(),
        [Value::List(others) | Value::Tuple(others)] => match set(others.clone())? {
            Value::Set(others) => others,
            _ => return None,
        },
        _ => return None,
    };
    let op = match name {
        "union" => ast::Operator::BitOr,
        "intersection" => ast::Operator::BitAnd,
        "difference" => ast::Operator::Sub,
        "symmetric_difference" => ast::Operator::BitXor,
        "issubset" => return within(items, &others).map(Value::Bool),
        "issuperset" => return within(&others, items).map(Value::Bool),
        "isdisjoint" => {
            return kept(items, &others, true).map(|both| Value::Bool(both.is_empty()));
        }
        _ => return None,
    };
    combined(&op, items, &others)
}
