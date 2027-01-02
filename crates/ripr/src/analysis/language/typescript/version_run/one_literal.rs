//! #23613: an edit of one literal that changes no returned value.
//!
//! `n * 2 * 0` edited to `n * 3 * 0`, or the default in `({ a = 4 }) => !a`
//! edited to `8`, gives one result for every input, so no nearby call tells
//! the versions apart. A rewrite that keeps the behavior (`a + b` to `b + a`,
//! `n * 2` to `n + n`) changes more than the value of one literal. An edit
//! that changes just that asks for a test that notices it, and an assertion
//! on inputs where both versions agree is none.

use super::{Allocator, Path, Range, parsed};
use oxc_ast::ast::{BooleanLiteral, NumericLiteral, StringLiteral};
use oxc_ast_visit::Visit;

#[derive(PartialEq)]
enum Literal {
    Number(f64),
    Text(String),
    Truth(bool),
}

/// Whether the two sources are the same but for the value of one literal.
pub(super) fn is_the_only_edit(path: &Path, old: &str, new: &str, allocator: &Allocator) -> bool {
    let (Some(old), Some(new)) = (
        Pieces::read(path, old, allocator),
        Pieces::read(path, new, allocator),
    ) else {
        return false;
    };
    let edited = old
        .literals
        .iter()
        .zip(&new.literals)
        .filter(|(old, new)| old != new)
        .count();
    edited == 1 && old.literals.len() == new.literals.len() && old.around == new.around
}

struct Pieces {
    /// The source with each literal cut out.
    around: Vec<String>,
    literals: Vec<Literal>,
}

impl Pieces {
    fn read(path: &Path, source: &str, allocator: &Allocator) -> Option<Self> {
        let mut found = Literals(Vec::new());
        found.visit_program(parsed(path, source, allocator)?);
        let mut found = found.0;
        found.sort_by_key(|(place, _)| place.start);
        let mut around = Vec::new();
        let mut literals = Vec::new();
        let mut from = 0;
        for (place, literal) in found {
            around.push(source.get(from..place.start)?.to_string());
            literals.push(literal);
            from = place.end;
        }
        around.push(source.get(from..)?.to_string());
        Some(Self { around, literals })
    }
}

struct Literals(Vec<(Range<usize>, Literal)>);

impl Literals {
    fn add(&mut self, span: oxc_span::Span, literal: Literal) {
        self.0
            .push((span.start as usize..span.end as usize, literal));
    }
}

impl<'a> Visit<'a> for Literals {
    fn visit_numeric_literal(&mut self, literal: &NumericLiteral<'a>) {
        self.add(literal.span, Literal::Number(literal.value));
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        self.add(literal.span, Literal::Text(literal.value.to_string()));
    }

    fn visit_boolean_literal(&mut self, literal: &BooleanLiteral) {
        self.add(literal.span, Literal::Truth(literal.value));
    }
}
