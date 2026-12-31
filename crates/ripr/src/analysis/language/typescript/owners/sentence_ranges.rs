//! Sentences in strings, which the CommonJS whole-export gate need not refuse
//! (RIPR-SPEC-0243 rule 19, #22713).

use oxc_ast::ast::{Program, StringLiteral};
use oxc_ast_visit::Visit;

/// The byte ranges of every quoted string that reads as a sentence
/// ([`is_sentence`]), such as fastify's
/// `'Async function has too many arguments.'`.
pub(super) fn sentence_ranges(program: &Program<'_>) -> Vec<std::ops::Range<usize>> {
    struct Finder(Vec<std::ops::Range<usize>>);
    impl<'a> Visit<'a> for Finder {
        fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
            if is_sentence(text.value.as_str()) {
                self.0
                    .push(text.span.start as usize..text.span.end as usize);
            }
        }
    }
    let mut finder = Finder(Vec::new());
    finder.visit_program(program);
    finder.0
}

/// Two words or more, written with nothing but letters, digits, spaces and
/// sentence marks. No bracket, `=` or backtick means no code that writes or
/// calls anything, wherever the string ends up.
fn is_sentence(text: &str) -> bool {
    text.trim().contains(' ')
        && text
            .chars()
            .all(|ch| ch.is_alphanumeric() || " .,:;!?'\"%-".contains(ch))
}

#[cfg(test)]
mod tests;
