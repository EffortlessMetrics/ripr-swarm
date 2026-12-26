//! The methods of a slice, a `Vec` and an iterator that take no closure, and
//! those that change a `Vec` or a `String` in place (#21646).
//!
//! An iterator is held as the list of what it has left to give. That is the
//! same thing as long as no part is taken out of one that a local holds, which
//! the reader refuses.

use super::values::{self, Data, IntType, length, optional};
use ra_ap_syntax::ast::{CmpOp, Ordering};

/// The parts of one list.
pub(super) const MAX_PARTS: usize = 256;

/// `parts.name(..)`.
pub(super) fn method(name: &str, parts: &[Data], arguments: &[Data]) -> Option<Data> {
    let list = |parts: Vec<Data>| (parts.len() <= MAX_PARTS).then_some(Data::Array(parts));
    match arguments {
        [] => match name {
            "len" | "count" => length(parts.len()),
            "is_empty" => Some(Data::Bool(parts.is_empty())),
            "iter" | "into_iter" | "as_slice" | "copied" => list(parts.to_vec()),
            "cloned" | "to_vec" => (parts.iter().all(Data::clones_by_part))
                .then(|| list(parts.to_vec()))
                .flatten(),
            "next" | "first" => Some(optional(parts.first().cloned())),
            "last" => Some(optional(parts.last().cloned())),
            "rev" => list(parts.iter().rev().cloned().collect()),
            "min" => Some(optional(extreme(parts, true)?)),
            "max" => Some(optional(extreme(parts, false)?)),
            "enumerate" => {
                let numbered = parts.iter().enumerate();
                let numbered =
                    numbered.map(|(at, part)| Some(Data::Tuple(vec![length(at)?, part.clone()])));
                list(numbered.collect::<Option<_>>()?)
            }
            "flatten" => {
                let mut held = Vec::new();
                for part in parts {
                    match part {
                        Data::Array(parts) => held.extend(parts.iter().cloned()),
                        Data::Variant("Some" | "Ok", Some(part)) => held.push((**part).clone()),
                        Data::Variant("None" | "Err", _) => {}
                        _ => return None,
                    }
                }
                list(held)
            }
            "split_first" => Some(optional(parts.split_first().map(|(first, rest)| {
                Data::Tuple(vec![first.clone(), Data::Array(rest.to_vec())])
            }))),
            "split_last" => Some(optional(parts.split_last().map(|(last, rest)| {
                Data::Tuple(vec![last.clone(), Data::Array(rest.to_vec())])
            }))),
            "concat" if !parts.iter().all(Data::clones_by_part) => None,
            "concat" if matches!(parts.first(), Some(Data::Array(_))) => {
                let parts = parts.iter().map(|part| match part {
                    Data::Array(parts) => Some(parts.as_slice()),
                    _ => None,
                });
                list(parts.collect::<Option<Vec<_>>>()?.concat())
            }
            "concat" => gathered_text(parts).map(Data::Text),
            "collect" => Some(Data::Gathered(parts.to_vec())),
            _ => None,
        },
        [Data::Int(count, _)] if matches!(name, "nth" | "get" | "take" | "skip" | "step_by") => {
            let count = usize::try_from(*count).ok()?;
            match name {
                "nth" | "get" => Some(optional(parts.get(count).cloned())),
                "take" => list(parts.iter().take(count).cloned().collect()),
                "skip" => list(parts.iter().skip(count).cloned().collect()),
                _ if count == 0 => None,
                _ => list(parts.iter().step_by(count).cloned().collect()),
            }
        }
        [Data::Int(count, _)] if matches!(name, "split_at" | "windows" | "chunks") => {
            let count = usize::try_from(*count).ok()?;
            let part = |part: &[Data]| Data::Array(part.to_vec());
            match name {
                "split_at" => {
                    let (before, after) = parts.split_at_checked(count)?;
                    Some(Data::Tuple(vec![part(before), part(after)]))
                }
                _ if count == 0 => None,
                "windows" => list(parts.windows(count).map(part).collect()),
                _ => list(parts.chunks(count).map(part).collect()),
            }
        }
        [Data::Array(others)] if name == "zip" => {
            let pairs = parts.iter().zip(others);
            list(
                pairs
                    .map(|(part, other)| Data::Tuple(vec![part.clone(), other.clone()]))
                    .collect(),
            )
        }
        [Data::Array(others)] if name == "chain" => {
            list(parts.iter().chain(others).cloned().collect())
        }
        [Data::Text(separator)] if name == "join" => {
            let texts = parts.iter().map(|part| match part {
                Data::Text(text) => Some(text.as_str()),
                _ => None,
            });
            Some(Data::Text(
                texts.collect::<Option<Vec<_>>>()?.join(separator),
            ))
        }
        [wanted] if name == "contains" => {
            let mut found = false;
            for part in parts {
                found |= part.equals(wanted)?;
            }
            Some(Data::Bool(found))
        }
        _ => None,
    }
}

/// Whether the method takes parts out of the iterator it is called on.
pub(super) fn advances(name: &str) -> bool {
    matches!(name, "next" | "nth")
}

/// Whether the method takes parts out of an iterator until it has its answer.
pub(super) fn stops_early(name: &str) -> bool {
    matches!(name, "any" | "all" | "find" | "position")
}

/// The text that `collect` or `concat` makes of characters and texts.
pub(super) fn gathered_text(parts: &[Data]) -> Option<String> {
    let mut whole = String::new();
    for part in parts {
        match part {
            Data::Text(text) => whole.push_str(text),
            Data::Char(character) => whole.push(*character),
            _ => return None,
        }
    }
    Some(whole)
}

fn before(left: &Data, right: &Data) -> Option<bool> {
    let less = CmpOp::Ord {
        ordering: Ordering::Less,
        strict: true,
    };
    values::compare(less, left, right)
}

/// The least or the greatest part. Equal ones are the same value.
fn extreme(parts: &[Data], least: bool) -> Option<Option<Data>> {
    let mut found: Option<&Data> = None;
    for part in parts {
        let further = match found {
            Some(found) if least => before(part, found)?,
            Some(found) => before(found, part)?,
            None => true,
        };
        if further {
            found = Some(part);
        }
    }
    Some(found.cloned())
}

/// Whether the method changes the list or the text it is called on.
pub(super) fn changes(name: &str) -> bool {
    matches!(
        name,
        "push"
            | "push_str"
            | "pop"
            | "insert"
            | "remove"
            | "sort"
            | "sort_unstable"
            | "reverse"
            | "dedup"
            | "clear"
            | "truncate"
            | "extend"
            | "extend_from_slice"
            | "retain"
            | "sort_by"
            | "sort_by_key"
            | "sort_unstable_by"
            | "sort_unstable_by_key"
            | "swap"
    )
}

/// `place.name(..)`, which changes what `place` holds.
pub(super) fn change(name: &str, place: &mut Data, arguments: Vec<Data>) -> Option<Data> {
    let mut arguments = arguments.into_iter();
    let (first, second) = (arguments.next(), arguments.next());
    if arguments.next().is_some() {
        return None;
    }
    let at = |place: &Option<Data>| place.as_ref().and_then(Data::index);
    // `value.take()` and `std::mem::take(&mut value)`.
    if name == "take" {
        let left = match place {
            Data::Variant("Some" | "None", _) => optional(None),
            Data::Text(_) => Data::Text(String::new()),
            Data::Array(_) => Data::Array(Vec::new()),
            Data::Bool(_) => Data::Bool(false),
            Data::Int(_, ty) => Data::Int(0, *ty),
            _ => return None,
        };
        return (first.is_none()).then(|| std::mem::replace(place, left));
    }
    // Only `std::mem::replace(&mut place, value)`: a text has another method.
    if name == "replace" {
        let value = first.filter(|_| second.is_none())?.in_place_of(place);
        return Some(std::mem::replace(place, value));
    }
    match place {
        Data::Text(text) => {
            match (name, first, second) {
                ("push", Some(Data::Char(character)), None) => text.push(character),
                ("push_str", Some(Data::Text(more)), None) => text.push_str(&more),
                ("clear", None, None) => text.clear(),
                _ => return None,
            }
            super::texts::bounded(text).then_some(Data::Unit)
        }
        Data::Array(parts) => {
            match (name, first, second) {
                ("push", Some(part), None) => parts.push(part),
                ("pop", None, None) => return Some(optional(parts.pop())),
                ("insert", place, Some(part)) => {
                    let place = at(&place).filter(|place| *place <= parts.len())?;
                    parts.insert(place, part);
                }
                ("remove", place, None) => {
                    let place = at(&place).filter(|place| *place < parts.len())?;
                    return Some(parts.remove(place));
                }
                ("sort" | "sort_unstable", None, None) => {
                    let mut left = std::mem::take(parts);
                    while let Some(least) = extreme(&left, true)? {
                        let mut place = 0;
                        while !left.get(place)?.equals(&least)? {
                            place += 1;
                        }
                        parts.push(left.remove(place));
                    }
                }
                ("reverse", None, None) => parts.reverse(),
                ("swap", first, second) => {
                    let (first, second) = (at(&first)?, at(&second)?);
                    if first.max(second) >= parts.len() {
                        return None;
                    }
                    parts.swap(first, second);
                }
                ("dedup", None, None) => {
                    let mut kept: Vec<Data> = Vec::new();
                    for part in parts.iter() {
                        let repeated = match kept.last() {
                            Some(last) => last.equals(part)?,
                            None => false,
                        };
                        if !repeated {
                            kept.push(part.clone());
                        }
                    }
                    *parts = kept;
                }
                ("clear", None, None) => parts.clear(),
                ("truncate", length, None) => parts.truncate(at(&length)?),
                ("extend" | "extend_from_slice", Some(Data::Array(more)), None) => {
                    if name != "extend" && !more.iter().all(Data::clones_by_part) {
                        return None;
                    }
                    parts.extend(more);
                }
                _ => return None,
            }
            (parts.len() <= MAX_PARTS).then_some(Data::Unit)
        }
        _ => None,
    }
}

/// The lists tried to find a call that tells two versions apart, of parts of
/// one type. `spelled` holds the values that the versions spell.
pub(super) fn example_lists(part: &super::reader::Type, spelled: &[Data]) -> Vec<Data> {
    use super::reader::Type;
    let integers = |ty: IntType, parts: &[i128]| {
        let parts = parts.iter().map(|part| Data::Int(*part, Some(ty)));
        Data::Array(parts.collect())
    };
    let texts = |parts: &[&str]| {
        let parts = parts.iter().map(|part| Data::Text((*part).to_string()));
        Data::Array(parts.collect())
    };
    let bools = |parts: &[bool]| Data::Array(parts.iter().copied().map(Data::Bool).collect());
    let mut lists = vec![Data::Array(Vec::new())];
    lists.extend(match part {
        Type::Int(ty) => vec![
            integers(*ty, &[1]),
            integers(*ty, &[3, 1, 2]),
            integers(*ty, &[2, 2, 5, 0, 7, 100]),
            integers(*ty, &[-3, 4, -1]),
        ],
        Type::Text => {
            let mut lists = vec![
                texts(&["a"]),
                texts(&["b", "", "a"]),
                texts(&[" A\u{c9}b ", "b", "b", "c"]),
            ];
            // One text that is no number stops a version that parses.
            let alone = spelled.iter().skip(1).take(3);
            lists.extend(alone.map(|text| Data::Array(vec![text.clone()])));
            lists
        }
        Type::Bool => vec![
            bools(&[true]),
            bools(&[true, false]),
            bools(&[false, true, true]),
        ],
        // The first one alone, two of them twice, and all in another order.
        _ => match spelled {
            [] => return lists,
            [first, rest @ ..] => {
                let second = rest.first().unwrap_or(first);
                let mut turned = spelled.to_vec();
                turned.reverse();
                vec![
                    Data::Array(vec![first.clone()]),
                    Data::Array([second, first, first, second].map(Clone::clone).to_vec()),
                    Data::Array(turned),
                ]
            }
        },
    });
    lists.push(Data::Array(spelled.to_vec()));
    lists
}
