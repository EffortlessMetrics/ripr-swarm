//! Packages that hand on Vitest's own API under another import path (#21309).
//!
//! `vite-plus/test` is `export * from 'vitest'`. A test file that takes `it`
//! and `expect` from there is a Vitest file, and every reader of a test's
//! imports compares the path with `vitest`. The parse sees the import with
//! Vitest's name, padded to the length it was written with, so every offset
//! and line stays where the file has it.

use super::{Allocator, Parser, Statement, source_type_for};
use std::borrow::Cow;
use std::path::Path;

/// Import paths whose module re-exports everything `vitest` exports.
///
/// `@effect/vitest` adds methods to `it` (`it.effect`) and changes nothing
/// about a plain `it(..)` or `expect(..)`.
pub(crate) const VITEST_REEXPORTS: &[&str] = &["vite-plus/test", "@effect/vitest"];

/// `source` with each import or export from a re-export naming `vitest`
/// instead. Only the module of a top-level declaration changes: the same words
/// inside a string, a template or a comment are the program's own text.
///
/// A source without such a `from` is not parsed. The caller has checked the
/// nesting budget and runs this on the parse worker's stack.
pub(crate) fn with_vitest_imports<'s>(file: &Path, source: &'s str) -> Cow<'s, str> {
    if !may_import_a_reexport(source) {
        return Cow::Borrowed(source);
    }
    crate::analysis::work_counts::record_typescript_parse_job();
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type_for(file)).parse();
    let mut text = Cow::Borrowed(source);
    for statement in &parsed.program.body {
        let module = match statement {
            Statement::ImportDeclaration(import) => Some(&import.source),
            Statement::ExportAllDeclaration(export) => Some(&export.source),
            Statement::ExportNamedDeclaration(export) => export.source.as_ref(),
            _ => None,
        };
        let Some(module) =
            module.filter(|module| VITEST_REEXPORTS.contains(&module.value.as_str()))
        else {
            continue;
        };
        let written = module.span.start as usize..module.span.end as usize;
        let quote = source
            .get(written.clone())
            .and_then(|text| text.chars().next());
        if let Some(quote) = quote {
            let named = format!("{quote}vitest{quote}");
            let padded = format!("{named:<width$}", width = written.len());
            text.to_mut().replace_range(written, &padded);
        }
    }
    text
}

/// Whether some `'<re-export>'` in `source` follows a `from`.
fn may_import_a_reexport(source: &str) -> bool {
    VITEST_REEXPORTS.iter().any(|module| {
        source.match_indices(module).any(|(at, _)| {
            source[..at]
                .strip_suffix(['\'', '"'])
                .is_some_and(|before| {
                    before.trim_end().ends_with("from") || before.trim_end().ends_with("*/")
                })
        })
    })
}

#[cfg(test)]
mod tests;
