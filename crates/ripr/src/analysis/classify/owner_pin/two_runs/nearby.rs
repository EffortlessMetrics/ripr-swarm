//! Inputs near the ones a test uses.
//!
//! Tests that pass on both versions say nothing about a rewrite that changes
//! no result (`v + 5` for `5 + v`). So a credit is withheld only when some
//! input tells the versions apart, and these are the inputs tried.

use super::value::{Record, Value};

/// Values like `value`, with one part of it changed. `literals` are the ones
/// the function writes, since a change often sits at one of them.
pub(super) fn variants(value: &Value, literals: &[Value]) -> Vec<Value> {
    match value {
        Value::Int(number, range) => {
            let near = [*number, 0]
                .into_iter()
                .chain(literals.iter().filter_map(|literal| match literal {
                    Value::Int(number, _) => Some(*number),
                    _ => None,
                }))
                .flat_map(|center| {
                    [-1, 0, 1]
                        .into_iter()
                        .filter_map(move |step| center.checked_add(step))
                })
                .chain(number.checked_mul(7))
                .chain(number.checked_neg());
            near.map(|number| Value::Int(number, *range)).collect()
        }
        Value::Bool(value) => vec![Value::Bool(!value)],
        Value::Char(_) => ['a', 'A', ' ', '1', '-']
            .into_iter()
            .map(Value::Char)
            .chain(literals.iter().filter_map(|literal| match literal {
                Value::Char(_) => Some(literal.clone()),
                Value::Text(text) => text.chars().next().map(Value::Char),
                _ => None,
            }))
            .collect(),
        Value::Text(text) => {
            let mut parts = vec!["a".to_string(), "A".to_string(), " ".to_string()];
            parts.extend(literals.iter().filter_map(|literal| match literal {
                Value::Text(part) => Some(part.clone()),
                Value::Char(part) => Some(part.to_string()),
                _ => None,
            }));
            let mut texts = vec![
                String::new(),
                text.to_ascii_uppercase(),
                text.to_ascii_lowercase(),
                format!("{text}{text}"),
                text.chars().skip(1).collect(),
            ];
            for part in parts {
                texts.push(format!("{text}{part}"));
                texts.push(format!("{part}{text}"));
                texts.push(format!("a{part}{part}b"));
                texts.push(part);
            }
            texts.into_iter().map(Value::Text).collect()
        }
        Value::List(items) => {
            let mut lists = vec![
                Vec::new(),
                items.iter().rev().cloned().collect(),
                [items.as_slice(), items.as_slice()].concat(),
                items.iter().skip(1).cloned().collect(),
            ];
            if let Some(last) = items.last() {
                for other in variants(last, literals) {
                    lists.push([items.as_slice(), std::slice::from_ref(&other)].concat());
                    lists.push(vec![other]);
                }
            }
            lists.into_iter().map(Value::List).collect()
        }
        Value::Tuple(items) => one_changed(items, literals)
            .into_iter()
            .map(Value::Tuple)
            .collect(),
        Value::Some(inner) => variants(inner, literals)
            .into_iter()
            .map(|inner| Value::Some(Box::new(inner)))
            .chain([Value::None])
            .collect(),
        Value::Ok(inner) => variants(inner, literals)
            .into_iter()
            .map(|inner| Value::Ok(Box::new(inner)))
            .collect(),
        Value::Record(record) => {
            let (names, values): (Vec<_>, Vec<_>) = record.fields.iter().cloned().unzip();
            one_changed(&values, literals)
                .into_iter()
                .map(|values| {
                    Value::Record(Record {
                        fields: names.iter().cloned().zip(values).collect(),
                        ..record.clone()
                    })
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// `values` with one of them replaced by a variant.
pub(super) fn one_changed(values: &[Value], literals: &[Value]) -> Vec<Vec<Value>> {
    let mut changed = Vec::new();
    for (at, value) in values.iter().enumerate() {
        for other in variants(value, literals) {
            changed.push(
                values
                    .iter()
                    .enumerate()
                    .map(|(own, value)| if own == at { &other } else { value })
                    .cloned()
                    .collect(),
            );
        }
    }
    changed
}
