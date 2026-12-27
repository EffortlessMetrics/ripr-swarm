//! Shared refusal before any `rustpython_parser` lexer or parser work (#20754).
//!
//! Module parsing, foreign-index lexes and other substrate consumers must call
//! [`rustpython_substrate_refusal`] so hostile source never reaches quadratic
//! `num-bigint` decimal parsing.

/// Refuse `source` before invoking the RustPython lexer or parser.
pub(in crate::analysis::language::python) fn rustpython_substrate_refusal(
    source: &str,
) -> Option<String> {
    super::decimal_integer_budget::decimal_integer_budget_reason(source)
        .or_else(|| super::parse_budget::nesting_budget_reason(source))
}

/// Whether the RustPython lexer may run on `source`.
#[cfg(test)]
pub(in crate::analysis::language::python) fn substrate_allows_lex(source: &str) -> bool {
    rustpython_substrate_refusal(source).is_none()
}

#[cfg(test)]
thread_local! {
    static SUBSTRATE_LEXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::analysis::language::python) fn record_substrate_lex_invocation() {
    SUBSTRATE_LEXES.with(|count| count.set(count.get() + 1));
}

#[cfg(test)]
pub(in crate::analysis::language::python) fn substrate_lex_invocations() -> usize {
    SUBSTRATE_LEXES.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(in crate::analysis::language::python) fn reset_substrate_lex_invocations() {
    SUBSTRATE_LEXES.with(|count| count.set(0));
}
