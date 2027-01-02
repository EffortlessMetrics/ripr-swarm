//! A caught error compared after its `with` block (#22040).
//!
//! `assert str(error.value) == "bad"` pins the changed `raise` only when that
//! `raise` gives `"bad"` and a call in the block can reach it. Another `raise`
//! of the function, or of a function it calls, may give the same text:
//!
//! ```python
//! with pytest.raises(ValueError) as error:
//!     check(200)                      # the other `raise ValueError("bad")`
//! assert str(error.value) == "bad"
//! ```
//!
//! The comparison is read with the error before and after the edit
//! (`local_read.rs`). Where the test names the caught error anywhere else, a
//! later line may check more, and nothing is read.

use super::super::module_constants::visit_exprs_in_statements;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::text_for_range;
use super::super::{PythonAssertion, PythonTest};
use super::local_read::{LocalPin, RaiseChange};
use rustpython_parser::ast::{CmpOp, Expr, ExprContext, Mod, Ranged, Stmt};
use std::path::Path;

/// What the joined comparison says of the changed `raise`.
pub(super) struct Compared<'t> {
    pub(super) text: &'t str,
    /// Whether the comparison holds for the error before and after the edit.
    pub(super) holds: (bool, bool),
}

/// The comparison that follows the `with` block of `assertion`.
pub(super) fn joined_comparison(assertion: &PythonAssertion) -> Option<&str> {
    let end = assertion.exception_body_end?;
    let after = assertion.gate_text.get(end..)?.trim();
    after.starts_with("assert ").then_some(after)
}

impl<'t> Compared<'t> {
    pub(super) fn read(
        change: &RaiseChange,
        test: &PythonTest,
        assertion: &'t PythonAssertion,
    ) -> Option<Self> {
        let text = joined_comparison(assertion)?;
        let (pin, bound) = pin(text)?;
        let compared = test
            .assertions
            .iter()
            .filter_map(joined_comparison)
            .filter(|other| self::pin(other).is_some_and(|(_, name)| name == bound))
            .count();
        (reads_of(test, &bound)? == compared).then_some(())?;
        Some(Self {
            text,
            holds: change.holds(test, &pin)?,
        })
    }
}

/// The comparison with a literal, and the name of the caught error.
fn pin(text: &str) -> Option<(LocalPin, String)> {
    let Mod::Module(module) = parse_module_result(Path::new("<comparison>"), text).ok()? else {
        return None;
    };
    let [Stmt::Assert(assertion)] = module.body.as_slice() else {
        return None;
    };
    let Expr::Compare(compare) = assertion.test.as_ref() else {
        return None;
    };
    let ([CmpOp::Eq], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let left = compare.left.as_ref();
    [(left, right), (right, left)]
        .into_iter()
        .find_map(|(read, literal)| {
            let bound = caught_name(read)?;
            let read = text_for_range(text, read.range());
            Some((LocalPin::new(text.to_string(), &read, literal)?, bound))
        })
}

/// `N` of `str(N.value)`, `N.value.args` and `N.value.args[0]`.
fn caught_name(read: &Expr) -> Option<String> {
    let error = match read {
        Expr::Call(call) if matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "str") => {
            match call.args.as_slice() {
                [error] if call.keywords.is_empty() => error,
                _ => return None,
            }
        }
        Expr::Subscript(subscript) => arguments_of(&subscript.value)?,
        read => arguments_of(read)?,
    };
    let Expr::Attribute(error) = error else {
        return None;
    };
    match error.value.as_ref() {
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    }
}

/// The error of `error.args`.
fn arguments_of(read: &Expr) -> Option<&Expr> {
    match read {
        Expr::Attribute(attribute) if attribute.attr.as_str() == "args" => Some(&attribute.value),
        _ => None,
    }
}

/// How often the test reads `name`.
fn reads_of(test: &PythonTest, name: &str) -> Option<usize> {
    let Mod::Module(module) = parse_module_result(&test.file, &test.body_text).ok()? else {
        return None;
    };
    let mut reads = 0;
    let mut nested = false;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        nested |= matches!(expr, Expr::Lambda(_));
        reads += usize::from(matches!(expr, Expr::Name(read)
            if read.id.as_str() == name && read.ctx == ExprContext::Load));
    });
    (!nested).then_some(reads)
}

#[cfg(test)]
mod tests;
