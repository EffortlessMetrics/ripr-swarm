//! Production before tests in partial-diff selection (#17396).
//!
//! When a diff exceeds the partial-selection budget, the selector walks
//! changed files in a fixed order and stops at the budget. Ordering only by
//! package and path put `src/__tests__/**` before `src/logic/**`, so on a
//! large TypeScript diff the budget went to test files and the production
//! change, the behavior `ripr check` asks about, was never analyzed. Within
//! a language tier, a changed file its own language adapter names a test
//! file now sorts after the production files.
//!
//! Each language keeps its own test-file authority:
//!
//! - Rust: [`path_may_hold_unindexed_rust_tests`] (a `tests/` directory or a
//!   `tests.rs` / `*_tests.rs` / `*_test.rs` / `test_*.rs` name). An inline
//!   `#[cfg(test)]` module in an ordinary source file is production by name
//!   and keeps its place: selection never reads file content.
//! - TypeScript/JavaScript: the adapter's `is_test_file` (`*.test.*`,
//!   `*.spec.*`, `test/`, `tests/`, `__tests__/`, Cypress `*.cy.*`).
//! - Python: the adapter's `is_test_file` (`test_*.py`, `*_test.py`,
//!   `tests.py`, a `test/` or `tests/` directory).
//! - Any other language: production (unchanged order).
//!
//! The order stays deterministic and content-independent (RIPR-PROP-0019
//! decision 2), and the selection version records the revision.
//!
//! [`path_may_hold_unindexed_rust_tests`]: crate::analysis::rust_index::path_may_hold_unindexed_rust_tests

use crate::analysis::language::LanguageId;
use std::path::Path;

/// `1` for a changed file its language adapter names a test file, `0` for
/// production. Sorted ascending inside a language tier.
pub(super) fn partial_selection_test_tier(path: &Path, language: LanguageId) -> usize {
    usize::from(is_test_support_path(path, language))
}

fn is_test_support_path(path: &Path, language: LanguageId) -> bool {
    match language {
        LanguageId::Rust => crate::analysis::rust_index::path_may_hold_unindexed_rust_tests(path),
        #[cfg(feature = "lang-typescript")]
        LanguageId::TypeScript | LanguageId::JavaScript => {
            crate::analysis::language::is_test_file(path)
        }
        #[cfg(feature = "lang-python")]
        LanguageId::Python => crate::analysis::language::python::is_python_test_file(path),
        // `Pkg.test` runs `test/runtests.jl` and the files it includes.
        #[cfg(feature = "lang-julia")]
        LanguageId::Julia => path
            .parent()
            .is_some_and(|dir| dir.components().any(|part| part.as_os_str() == "test")),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
