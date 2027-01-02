//! `if (size := len(text)) > 3:` binds `size` and compares it (#23566).
//!
//! Only a `:=` in a test is run, and only one that Python reads before
//! anything else in its comparison, so every other name there is read after it.

use super::{Expr, Locals, Names, Ranged, Run, Value, ast, walk_expr};

impl Run<'_, '_> {
    /// Whether the test of an `if` or a `while` holds.
    pub(super) fn tested(
        &mut self,
        test: &Expr,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<bool> {
        if binds(test) == 0 {
            return Some(self.local_value(test, names, locals)?.truth());
        }
        self.step()?;
        match test {
            // Python stops at the first part that settles it, and what a later
            // `:=` binds stays unbound.
            Expr::BoolOp(parts) => {
                let settles = matches!(parts.op, ast::BoolOp::Or);
                for part in &parts.values {
                    if self.tested(part, names, locals)? == settles {
                        return Some(settles);
                    }
                }
                Some(!settles)
            }
            Expr::UnaryOp(not) if matches!(not.op, ast::UnaryOp::Not) => {
                Some(!self.tested(&not.operand, names, locals)?)
            }
            _ => self.bound_and_tested(test, names, locals),
        }
    }

    fn bound_and_tested(
        &mut self,
        test: &Expr,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<bool> {
        let named = read_first(test).filter(|_| binds(test) == 1)?;
        let Expr::Name(target) = named.target.as_ref() else {
            return None;
        };
        let value = self.local_value(&named.value, names, locals)?;
        // Two names for one list are not followed.
        if value.holds_container() {
            return None;
        }
        names.insert(target.id.to_string(), value);
        self.named = Some(named.range().start().into());
        let holds = self.local_value(test, names, locals)?.truth();
        self.named = None;
        Some(holds)
    }

    /// The value of a `:=` that [`Self::tested`] has bound.
    pub(super) fn held_by(&mut self, named: &ast::ExprNamedExpr, names: &Names) -> Option<Value> {
        if self.named.take() != Some(named.range().start().into()) {
            return None;
        }
        let Expr::Name(target) = named.target.as_ref() else {
            return None;
        };
        self.copy(names.get(target.id.as_str())?)
    }
}

/// The `:=` that Python reads before anything else in `test`.
fn read_first(test: &Expr) -> Option<&ast::ExprNamedExpr> {
    match test {
        Expr::NamedExpr(named) => Some(named),
        Expr::Compare(compare) => read_first(&compare.left),
        Expr::BinOp(sum) => read_first(&sum.left),
        _ => None,
    }
}

fn binds(test: &Expr) -> usize {
    let mut found = 0;
    walk_expr(test, &mut |part| {
        found += usize::from(matches!(part, Expr::NamedExpr(_)))
    });
    found
}
