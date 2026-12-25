//! Packages that hand on Vitest's own API under another import path (#21309).
//!
//! `vite-plus/test` is `export * from 'vitest'`. A test file that takes `it`
//! and `expect` from there is a Vitest file, and every reader of a test's
//! imports compares the path with `vitest`. The parse sees the import with
//! Vitest's name, padded to the length it was written with, so every offset
//! and line stays where the file has it.

use std::borrow::Cow;

/// Import paths whose module re-exports everything `vitest` exports.
///
/// `@effect/vitest` adds methods to `it` (`it.effect`) and changes nothing
/// about a plain `it(..)` or `expect(..)`.
pub(crate) const VITEST_REEXPORTS: &[&str] = &["vite-plus/test", "@effect/vitest"];

/// `source` with each `from '<re-export>'` naming `vitest` instead.
pub(crate) fn with_vitest_imports(source: &str) -> Cow<'_, str> {
    let mut text = Cow::Borrowed(source);
    for module in VITEST_REEXPORTS {
        if !source.contains(module) {
            continue;
        }
        for quote in ['\'', '"'] {
            let written = format!("{quote}{module}{quote}");
            let named = format!("{quote}vitest{quote}");
            let padded = format!("{named:<width$}", width = written.len());
            let places: Vec<usize> = source
                .match_indices(&written)
                .map(|(at, _)| at)
                .filter(|at| follows_from(&source[..*at]))
                .collect();
            for at in places {
                text.to_mut().replace_range(at..at + written.len(), &padded);
            }
        }
    }
    text
}

/// Whether `before` ends with the `from` of an import or export.
fn follows_from(before: &str) -> bool {
    before.trim_end().strip_suffix("from").is_some_and(|rest| {
        rest.ends_with(|ch: char| ch.is_whitespace() || matches!(ch, '}' | '*'))
    })
}

#[cfg(test)]
mod tests;
