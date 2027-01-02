//! The one way from the Python adapter into `rustpython_parser` (#20754).
//!
//! Its lexer already builds the `num-bigint` value of a decimal literal, in
//! time quadratic in the digits, so each lex of a file with one very long
//! number takes seconds. [`lexer::lex`], [`parse`] and [`Parse`] have the
//! names and the results of the library's own, and answer such a source with a
//! lexical error instead. Whole-file readers ask
//! [`rustpython_substrate_refusal`] first, which also names the reason. The
//! tests of `decimal_integer_budget` keep direct uses of the library out.

use super::decimal_integer_budget::decimal_integer_budget_reason;
use rustpython_parser::lexer::{LexResult, LexicalError, LexicalErrorType};
use rustpython_parser::text_size::TextSize;
pub(in crate::analysis::language::python) use rustpython_parser::{
    Mode, StringKind, Tok, ast, text_size,
};
use rustpython_parser::{ParseError, ParseErrorType};

pub(in crate::analysis::language::python) mod lexer {
    use super::{LexResult, Mode, lex_refusal};

    /// The tokens of `source`, or one lexical error when a decimal literal is
    /// past the digit budget.
    pub(in crate::analysis::language::python) fn lex(
        source: &str,
        mode: Mode,
    ) -> impl Iterator<Item = LexResult> + '_ {
        let refused = lex_refusal(source);
        let admitted = refused.is_none().then_some(source);
        refused.map(Err).into_iter().chain(
            admitted
                .into_iter()
                .flat_map(move |source| rustpython_parser::lexer::lex(source, mode)),
        )
    }
}

fn lex_refusal(source: &str) -> Option<LexicalError> {
    decimal_integer_budget_reason(source).map(|reason| LexicalError {
        error: LexicalErrorType::OtherError(reason),
        location: TextSize::default(),
    })
}

fn parse_refusal(source: &str, source_path: &str) -> Option<ParseError> {
    lex_refusal(source).map(|refused| ParseError {
        error: ParseErrorType::Lexical(refused.error),
        offset: refused.location,
        source_path: source_path.to_string(),
    })
}

/// `rustpython_parser::parse` behind the digit budget.
pub(in crate::analysis::language::python) fn parse(
    source: &str,
    mode: Mode,
    source_path: &str,
) -> Result<ast::Mod, ParseError> {
    match parse_refusal(source, source_path) {
        Some(refused) => Err(refused),
        None => rustpython_parser::parse(source, mode, source_path),
    }
}

/// `rustpython_parser::Parse` behind the digit budget.
pub(in crate::analysis::language::python) trait Parse:
    rustpython_parser::Parse
{
    fn parse(source: &str, source_path: &str) -> Result<Self, ParseError> {
        match parse_refusal(source, source_path) {
            Some(refused) => Err(refused),
            None => <Self as rustpython_parser::Parse>::parse(source, source_path),
        }
    }
}

impl<T: rustpython_parser::Parse> Parse for T {}

/// Refuse `source` before invoking the RustPython lexer or parser.
pub(in crate::analysis::language::python) fn rustpython_substrate_refusal(
    source: &str,
) -> Option<String> {
    decimal_integer_budget_reason(source)
        .or_else(|| super::parse_budget::nesting_budget_reason(source))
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
