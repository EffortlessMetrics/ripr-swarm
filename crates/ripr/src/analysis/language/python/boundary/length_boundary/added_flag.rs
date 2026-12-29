//! A flag added beside the same length comparison (#22359). The comparison
//! can mask the flag. Evaluate both parts on the same call, then let the
//! two-return reader check the actual assertion and the other calls in its test.

use super::{CallRow, LengthTest, PythonOwner, parse_module_result, row_length};
use crate::analysis::language::python::arm_activation::builtin_names_intact;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};

pub(in super::super) struct AddedFlag {
    length: LengthTest,
    pub(in super::super) flag: String,
    operation: ast::BoolOp,
    negated: bool,
}

impl AddedFlag {
    pub(in super::super) fn read(
        old: &str,
        new: &str,
        owner: &PythonOwner,
        source: &str,
    ) -> Option<Self> {
        if !old.contains("len")
            || !new.contains("len")
            || !(new.contains("and") || new.contains("or"))
            || old.len().max(new.len()) > 8192
        {
            return None;
        }
        // Compare the syntax nodes' spans. A simultaneous change to the bound,
        // sequence, comparison or wrapper needs its own evidence.
        let text = format!("{old}\n{new}\n");
        let Mod::Module(module) = parse_module_result(&owner.file, &text).ok()? else {
            return None;
        };
        let [Stmt::Expr(before), Stmt::Expr(after)] = module.body.as_slice() else {
            return None;
        };
        let (mut before, mut after) = (before.value.as_ref(), after.value.as_ref());
        let mut negated = false;
        let mut builtins: &[&str] = &["len"];
        loop {
            match (before, after) {
                (Expr::UnaryOp(a), Expr::UnaryOp(b))
                    if a.op == ast::UnaryOp::Not && b.op == a.op =>
                {
                    (before, after) = (&a.operand, &b.operand);
                    negated = !negated;
                }
                (Expr::Call(a), Expr::Call(b)) => {
                    (before, after) = (bool_argument(a)?, bool_argument(b)?);
                    builtins = &["len", "bool"];
                }
                _ => break,
            }
        }
        let length = LengthTest::read(before).filter(LengthTest::is_relational)?;
        let Expr::BoolOp(chain) = after else {
            return None;
        };
        let (comparison, flag) = match chain.values.as_slice() {
            [other, Expr::Name(flag)] | [Expr::Name(flag), other] => (other, flag.id.as_str()),
            _ => return None,
        };
        let spelling = |expr: &Expr| text.get(usize::from(expr.start())..usize::from(expr.end()));
        let parameter = |name: &str| owner.parameters.iter().any(|p| p.name == name);
        if spelling(before)? != spelling(comparison)?
            || !parameter(&length.name)
            || !parameter(flag)
            || length.name == flag
            || !builtin_names_intact(owner, source, builtins)
        {
            return None;
        }
        Some(Self {
            length,
            flag: flag.to_string(),
            operation: chain.op,
            negated,
        })
    }

    pub(in super::super) fn branches(&self, row: &CallRow) -> Option<(bool, bool)> {
        let before = self
            .length
            .holds(row_length(row, &self.length.name, None)?)?;
        let flag = match row.bindings.get(&self.flag)?.value.as_str() {
            "True" => true,
            "False" => false,
            _ => return None,
        };
        let after = match self.operation {
            ast::BoolOp::And => before && flag,
            ast::BoolOp::Or => before || flag,
        };
        Some((before ^ self.negated, after ^ self.negated))
    }
}

fn bool_argument(call: &ast::ExprCall) -> Option<&Expr> {
    match (call.func.as_ref(), call.args.as_slice()) {
        (Expr::Name(name), [argument])
            if name.id.as_str() == "bool" && call.keywords.is_empty() =>
        {
            Some(argument)
        }
        _ => None,
    }
}
