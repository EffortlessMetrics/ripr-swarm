//! The methods of an iterator, an `Option`, a `Result` and a `bool` that take
//! a closure (#21646).
//!
//! A closure that assigns is refused by the reader, so running it at once on
//! every part gives what a lazy iterator gives.

use super::lists::MAX_PARTS;
use super::machine::Machine;
use super::reader::Expression;
use super::texts;
use super::values::{Data, optional, order, ordered};

/// How many parts the closure takes that ends the arguments of the method.
pub(super) fn taken(method: &str) -> Option<usize> {
    match method {
        "map"
        | "for_each"
        | "filter"
        | "filter_map"
        | "flat_map"
        | "take_while"
        | "skip_while"
        | "any"
        | "all"
        | "find"
        | "position"
        | "and_then"
        | "map_err"
        | "map_or"
        | "is_some_and"
        | "is_ok_and"
        | "retain"
        | "sort_by_key"
        | "sort_unstable_by_key"
        | "max_by_key"
        | "min_by_key" => Some(1),
        "fold" | "reduce" | "sort_by" | "sort_unstable_by" | "max_by" | "min_by" => Some(2),
        _ => None,
    }
}

impl<'p> Machine<'p> {
    /// `receiver.name(..)` with a closure for its last argument. `values`
    /// holds the arguments before it.
    pub(super) fn adapted(
        &mut self,
        name: &str,
        receiver: &Data,
        values: &[Data],
        closure: &Expression,
    ) -> Option<Data> {
        match (receiver, values) {
            (Data::Array(parts), [])
                if matches!(name, "max_by_key" | "min_by_key" | "max_by" | "min_by") =>
            {
                // Of equal ones the last is the greatest, the first the least.
                let by = if name.ends_with("_key") {
                    "sort_by_key"
                } else {
                    "sort_by"
                };
                let sorted = self.rearranged(by, parts.clone(), closure)?;
                let end = if name.starts_with("max") {
                    sorted.last()
                } else {
                    sorted.first()
                };
                Some(optional(end.cloned()))
            }
            (Data::Array(parts), []) if name == "reduce" => {
                let mut parts = parts.iter().cloned();
                let mut held = parts.next();
                for part in parts {
                    held = Some(self.apply(closure, vec![held?, part])?);
                }
                Some(optional(held))
            }
            (Data::Array(parts), []) => self.adapted_list(name, parts, closure),
            (Data::Array(parts), [start]) if name == "fold" => {
                let mut held = start.clone();
                for part in parts {
                    held = self.apply(closure, vec![held, part.clone()])?;
                }
                Some(held)
            }
            (Data::Text(text), []) => {
                let mut characters: Vec<char> = Vec::new();
                for character in text.chars() {
                    if !characters.contains(&character)
                        && self.apply(closure, vec![Data::Char(character)])?.truth()?
                    {
                        characters.push(character);
                    }
                }
                texts::by_character(name, text, &characters)
            }
            (Data::Bool(holds), []) if name == "then" => Some(optional(if *holds {
                Some(self.apply(closure, Vec::new())?)
            } else {
                None
            })),
            (Data::Variant(variant, payload), _) => {
                self.adapted_variant((name, variant), payload.as_deref(), values, closure)
            }
            _ => None,
        }
    }

    /// What `retain` or a sort leaves of `parts`.
    pub(super) fn rearranged(
        &mut self,
        name: &str,
        parts: Vec<Data>,
        closure: &Expression,
    ) -> Option<Vec<Data>> {
        let mut held: Vec<(Data, Data)> = Vec::new();
        for part in parts {
            if name == "retain" {
                if self.apply(closure, vec![part.clone()])?.truth()? {
                    held.push((part, Data::Unit));
                }
                continue;
            }
            let by_key = name.ends_with("_key");
            let key = if by_key {
                self.apply(closure, vec![part.clone()])?
            } else {
                Data::Unit
            };
            let mut place = 0;
            for (other, other_key) in &held {
                let found = if by_key {
                    order(other_key, &key)??
                } else {
                    let found = ordered(&self.apply(closure, vec![other.clone(), part.clone()])?)?;
                    let back = ordered(&self.apply(closure, vec![part.clone(), other.clone()])?)?;
                    // `if a < b { Less } else { Greater }` puts equal ones in
                    // an order that depends on how the sort compares them.
                    if back != found.reverse() {
                        return None;
                    }
                    found
                };
                // How an unstable sort leaves equal ones is not said.
                if found.is_eq() && name.contains("unstable") && !other.same(&part) {
                    return None;
                }
                if found.is_gt() {
                    break;
                }
                place += 1;
            }
            held.insert(place, (part, key));
        }
        Some(held.into_iter().map(|(part, _)| part).collect())
    }

    fn adapted_list(&mut self, name: &str, parts: &[Data], closure: &Expression) -> Option<Data> {
        let mut found = Vec::new();
        for (at, part) in parts.iter().enumerate() {
            let result = self.apply(closure, vec![part.clone()])?;
            match name {
                "map" => found.push(result),
                "for_each" => {}
                "filter" => {
                    if result.truth()? {
                        found.push(part.clone());
                    }
                }
                "filter_map" => match result {
                    Data::Variant("Some", Some(payload)) => found.push(*payload),
                    Data::Variant("None", _) => {}
                    _ => return None,
                },
                "flat_map" => match result {
                    Data::Array(more) => found.extend(more),
                    _ => return None,
                },
                "take_while" => {
                    if !result.truth()? {
                        break;
                    }
                    found.push(part.clone());
                }
                "skip_while" => {
                    if !result.truth()? {
                        found = parts.get(at..)?.to_vec();
                        break;
                    }
                }
                "any" if result.truth()? => return Some(Data::Bool(true)),
                "all" if !result.truth()? => return Some(Data::Bool(false)),
                "find" if result.truth()? => return Some(optional(Some(part.clone()))),
                "position" if result.truth()? => {
                    return Some(optional(super::values::length(at)));
                }
                "any" | "all" | "find" | "position" => {}
                _ => return None,
            }
        }
        match name {
            "any" => Some(Data::Bool(false)),
            "all" => Some(Data::Bool(true)),
            "find" | "position" => Some(optional(None)),
            "for_each" => Some(Data::Unit),
            // On an empty list no name was looked at.
            "map" | "filter" | "filter_map" | "flat_map" | "take_while" | "skip_while" => {
                (found.len() <= MAX_PARTS).then_some(Data::Array(found))
            }
            _ => None,
        }
    }

    fn adapted_variant(
        &mut self,
        (name, variant): (&str, &'static str),
        payload: Option<&Data>,
        values: &[Data],
        closure: &Expression,
    ) -> Option<Data> {
        let holds = matches!(variant, "Some" | "Ok");
        let of_an_option = matches!(variant, "Some" | "None");
        let unchanged = || Data::Variant(variant, payload.cloned().map(Box::new));
        let payload = || payload.cloned();
        let wrapped = |variant, value| Some(Data::Variant(variant, Some(Box::new(value))));
        match (name, values) {
            ("map", []) if holds => {
                let value = self.apply(closure, vec![payload()?])?;
                wrapped(variant, value)
            }
            ("and_then", []) if holds => self.apply(closure, vec![payload()?]),
            ("map" | "and_then", []) => Some(unchanged()),
            ("map_err", []) if variant == "Err" => {
                let value = self.apply(closure, vec![payload()?])?;
                wrapped(variant, value)
            }
            ("map_err", []) if variant == "Ok" => Some(unchanged()),
            ("map_or", [other]) => {
                if holds {
                    self.apply(closure, vec![payload()?])
                } else {
                    Some(other.clone())
                }
            }
            ("is_some_and" | "is_ok_and", []) => {
                if holds {
                    self.apply(closure, vec![payload()?])
                } else {
                    Some(Data::Bool(false))
                }
            }
            ("filter", []) if of_an_option => {
                let keeps = holds && self.apply(closure, vec![payload()?])?.truth()?;
                Some(if keeps { unchanged() } else { optional(None) })
            }
            ("unwrap_or_else", []) if holds => payload(),
            ("unwrap_or_else", []) => self.apply(closure, payload().into_iter().collect()),
            ("or_else", []) if of_an_option => {
                if holds {
                    Some(unchanged())
                } else {
                    self.apply(closure, Vec::new())
                }
            }
            ("ok_or_else", []) if of_an_option => {
                if holds {
                    wrapped("Ok", payload()?)
                } else {
                    let error = self.apply(closure, Vec::new())?;
                    wrapped("Err", error)
                }
            }
            _ => None,
        }
    }
}
