//! An edited arm of a returned conditional, whatever its condition reads
//! (#23574).
//!
//! `ternary_arm_guard` works out which arm a call selects, so it reads a
//! comparison of one parameter with a constant. `(s) => (s.length > 3 ? 1 : 2)`
//! or `!s ? 1 : 2` has none. With the condition unchanged no boundary input is
//! asked for either: a call that gives the expected value on the new version
//! alone has run the edited arm.

use std::path::Path;

use oxc_ast::ast::ConditionalExpression;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::GetSpan;

use crate::analysis::language::typescript::probe_shape::returned_expression;
use crate::analysis::language::typescript::{parse_on_worker, source_type_for};

/// Whether both lines return conditionals with the same conditions.
pub(super) fn edits_only_an_arm(file: &Path, old: &str, new: &str) -> bool {
    match (conditions(file, old), conditions(file, new)) {
        (Some(old), Some(new)) => !new.is_empty() && old == new,
        _ => false,
    }
}

/// The condition of every conditional in the expression `line` returns.
/// `None` when it returns nothing or is not read.
fn conditions(file: &Path, line: &str) -> Option<Vec<String>> {
    struct Conditions<'s> {
        source: &'s str,
        read: Vec<String>,
    }
    impl<'a> Visit<'a> for Conditions<'_> {
        fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
            let span = it.test.span();
            let text = self
                .source
                .get(span.start as usize..span.end as usize)
                .unwrap_or_default();
            self.read.push(text.split_whitespace().collect());
            walk::walk_conditional_expression(self, it);
        }
    }
    let line = line.trim();
    let expression = returned_expression(line.strip_prefix("} ").unwrap_or(line).trim_start())?;
    let expression = expression.trim_end().trim_end_matches(';');
    parse_on_worker(
        file,
        &format!("({expression}\n);"),
        |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut conditions = Conditions {
                source,
                read: Vec::new(),
            };
            conditions.visit_program(&parsed.program);
            Some(conditions.read)
        },
    )
    .ok()?
}

#[cfg(test)]
mod tests {
    use super::edits_only_an_arm;
    use std::path::Path;

    #[test]
    fn the_conditions_have_to_stay_the_same() {
        let edits = |old: &str, new: &str| edits_only_an_arm(Path::new("src/f.ts"), old, new);
        for (old, new) in [
            ("return s ? 1 : 2;", "return s ? 3 : 2;"),
            ("return a && b ? 1 : 2;", "return a  &&  b ? 1 : 3;"),
            (
                "const f = (n) => (n > 9 ? 9 : n > 3 ? n * 2 : 0);",
                "const f = (n) => (n > 9 ? 9 : n > 3 ? n * 3 : 0);",
            ),
        ] {
            assert!(edits(old, new), "{new}");
        }
        for (old, new) in [
            ("return s ? 1 : 2;", "return !s ? 1 : 2;"),
            ("return n > 3 ? 1 : 2;", "return n > 4 ? 3 : 2;"),
            ("return s ? 1 : 2;", "return s ? 1 : t ? 2 : 3;"),
            ("return a > 1;", "return a > 2;"),
            ("s ? 1 : 2,", "s ? 3 : 2,"),
        ] {
            assert!(!edits(old, new), "{new}");
        }
    }
}
