//! Report every structural `ripr.toml` error in one run (#17935).
//!
//! serde stops at the first rejected key or value, so a file with three
//! mistakes used to need three runs. The typed `RawConfig` stays the only
//! schema authority: when it rejects the parsed table, the entry the error
//! points at is removed from the (span-preserving) table and the typed
//! deserialization runs again, until it succeeds or an error cannot be
//! located. Every error therefore keeps its own line/column excerpt and
//! hint, rendered by `raw_config_error`, and nothing here knows a key name.
//!
//! Limit: only structural errors (unknown keys, wrong value types, wrong
//! table shapes) are collected. Semantic checks that run after typed
//! deserialization (unknown severity or mode values, path rules, override
//! shape) report one error, and only once the structural ones are fixed.
//!
//! Every `Raw*` field is optional or defaulted, so removing an entry cannot
//! add a "missing field" error of its own; a required field would break that.

use super::{ConfigDiagnostic, RawConfig, raw_config_error};
use serde::Deserialize;
use std::ops::Range;
use toml::de::{DeTable, DeValue};

/// A bound on rounds, so one pathological file cannot make validation loop
/// long; each round removes one entry from the table.
const MAX_ERRORS: usize = 64;

/// Marker that starts every error after the first in the combined message.
/// Summaries for machine surfaces cut the message here and keep the first.
pub(super) const ERROR_SEPARATOR: &str = "\n\ninvalid ripr.toml: ";

/// What a separator decoded from `ripr.toml` text is rewritten to, so only
/// the combining step below ever writes [`ERROR_SEPARATOR`].
const QUOTED_SEPARATOR: &str = "\n\n(quoted) invalid ripr.toml: ";

pub(super) fn deserialize_all(
    mut root: toml::Spanned<DeTable<'_>>,
    text: &str,
) -> Result<RawConfig, Box<ConfigDiagnostic>> {
    let mut found: Vec<(usize, Box<ConfigDiagnostic>)> = Vec::new();
    let mut complete = true;
    loop {
        let result = RawConfig::deserialize(toml::de::Deserializer::from(root.clone()));
        let mut error = match result {
            Ok(raw) if found.is_empty() => return Ok(raw),
            Ok(_) => break,
            Err(error) => error,
        };
        error.set_input(Some(text));
        let span = error.span();
        // An error without a location sorts after every located one.
        let start = span.as_ref().map_or(usize::MAX, |span| span.start);
        found.push((start, raw_config_error(error)));
        let pruned = span.is_some_and(|span| prune(root.get_mut(), &span, &mut complete));
        if !pruned || found.len() >= MAX_ERRORS {
            // More errors may follow the one that could not be removed, or
            // the round bound: the count is then a lower bound.
            complete = false;
            break;
        }
    }
    found.sort_by_key(|(start, _)| *start);
    let total = found.len();
    let mut diagnostics = found.into_iter().map(|(_, mut diagnostic)| {
        // A quoted key or string value may decode to the separator itself;
        // summaries cut at the first separator, so file text must never
        // supply one (it would turn a multi-line, rejected reason into a
        // clean-looking one).
        if diagnostic.message.contains(ERROR_SEPARATOR) {
            diagnostic.message = diagnostic
                .message
                .replace(ERROR_SEPARATOR, QUOTED_SEPARATOR);
        }
        diagnostic
    });
    let Some(mut first) = diagnostics.next() else {
        return Err(Box::new(ConfigDiagnostic::structural(
            "invalid ripr.toml".to_string(),
        )));
    };
    if total > 1 {
        for diagnostic in diagnostics {
            first.message.push_str("\n\n");
            first.message.push_str(&diagnostic.message);
        }
        let count = if complete {
            format!("{total} errors")
        } else {
            format!("at least {total} errors")
        };
        first.message.push_str(&format!(
            "\n\nripr.toml has {count}, listed above in file order"
        ));
    }
    Err(first)
}

fn contains(outer: Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// Remove the entry an error points at and report whether the table changed.
/// An unknown key is found by its key span; a wrong type by the span of the
/// value, or of the array element, that holds it. The search covers every
/// nested table, because a header-defined table's own span does not contain
/// its entries.
///
/// A bad array element is removed on its own, so the elements after it are
/// still checked. When the error's span matches no element, the whole array
/// goes instead: later elements stay unchecked, so `complete` is cleared and
/// the count becomes a lower bound.
fn prune(table: &mut DeTable<'_>, span: &Range<usize>, complete: &mut bool) -> bool {
    remove_by_key_span(table, span) || remove_by_value_span(table, span, complete)
}

fn remove_by_key_span(table: &mut DeTable<'_>, span: &Range<usize>) -> bool {
    if let Some(key) = table
        .iter()
        .find(|(key, _)| key.span() == *span)
        .map(|(key, _)| key.get_ref().to_string())
    {
        return table.remove(key.as_str()).is_some();
    }
    table.iter_mut().any(|(_, value)| match value.get_mut() {
        DeValue::Table(inner) => remove_by_key_span(inner, span),
        DeValue::Array(items) => items.iter_mut().any(|item| match item.get_mut() {
            DeValue::Table(inner) => remove_by_key_span(inner, span),
            _ => false,
        }),
        _ => false,
    })
}

fn remove_by_value_span(table: &mut DeTable<'_>, span: &Range<usize>, complete: &mut bool) -> bool {
    let nested = table.iter_mut().any(|(_, value)| match value.get_mut() {
        DeValue::Table(inner) => remove_by_value_span(inner, span, complete),
        DeValue::Array(items) => {
            // Keep the other elements so they can each report their own type error.
            if items.iter().any(|item| item.span() == *span) {
                let original = std::mem::replace(items, toml::de::DeArray::new());
                *items = original
                    .into_iter()
                    .filter(|item| item.span() != *span)
                    .collect();
                return true;
            }
            items.iter_mut().any(|item| match item.get_mut() {
                DeValue::Table(inner) => remove_by_value_span(inner, span, complete),
                _ => false,
            })
        }
        _ => false,
    });
    if nested {
        return true;
    }
    // A table's own span is not trusted to contain its entries, so only a
    // table whose span is exactly the error's is removed; scalars and arrays
    // are removed when their span holds it.
    let Some((key, is_array)) = table
        .iter()
        .find(|(_, value)| match value.get_ref() {
            DeValue::Table(_) => value.span() == *span,
            _ => contains(value.span(), span),
        })
        .map(|(key, value)| {
            (
                key.get_ref().to_string(),
                matches!(value.get_ref(), DeValue::Array(_)) && value.span() != *span,
            )
        })
    else {
        return false;
    };
    // The error sits inside an array but on no element's own span: removing
    // the array leaves its other elements unchecked.
    if is_array {
        *complete = false;
    }
    table.remove(key.as_str()).is_some()
}
