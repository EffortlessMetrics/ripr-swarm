//! Dicts a module binds once and only reads: `RATES = {"gold": 3}`.
//!
//! Any code may change a module's dict in place, so a function's run may read
//! one only where every mention in the module is a read that neither changes
//! the dict nor gives it a second name. [`super::equal_answers`] asks the
//! other files of the workspace.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::{BTreeMap, BTreeSet, Expr, Stmt, ast};

/// Methods that leave the dict as it is.
const READS: &[&str] = &["get", "items", "keys", "values", "copy"];
/// Built-ins that keep nothing of the dict itself.
const PLAIN: &[&str] = &[
    "len", "dict", "sorted", "list", "tuple", "set", "sum", "min", "max",
];

/// The names of `constants` that hold a dict the module only reads.
pub(super) fn only_read<'a>(
    body: &[Stmt],
    constants: &BTreeMap<&'a str, &'a Expr>,
) -> BTreeSet<&'a str> {
    let mut mentions: BTreeMap<&str, (usize, usize)> = constants
        .iter()
        .filter(|(_, value)| matches!(value, Expr::Dict(_)))
        .map(|(name, _)| (*name, (0, 0)))
        .collect();
    if mentions.is_empty() {
        return BTreeSet::new();
    }
    let mut reads: Vec<String> = Vec::new();
    let mut read = |expression: &Expr| {
        if let Expr::Name(name) = expression {
            reads.push(name.id.to_string());
        }
    };
    visit_statements(body, &mut |statement| {
        if let Stmt::For(each) = statement {
            read(&each.iter);
        }
    });
    visit_exprs_in_statements(body, &mut |part| match part {
        Expr::Name(name) if matches!(name.ctx, ast::ExprContext::Load) => {
            if let Some((all, _)) = mentions.get_mut(name.id.as_str()) {
                *all += 1;
            }
        }
        Expr::Subscript(place) if matches!(place.ctx, ast::ExprContext::Load) => {
            read(&place.value);
        }
        Expr::Compare(compare) => {
            for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                if matches!(op, ast::CmpOp::In | ast::CmpOp::NotIn) {
                    read(right);
                }
            }
        }
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Attribute(method) if READS.contains(&method.attr.as_str()) => {
                read(&method.value);
            }
            Expr::Name(function) if PLAIN.contains(&function.id.as_str()) => {
                call.args.iter().for_each(&mut read);
            }
            _ => {}
        },
        // `{**RATES}`
        Expr::Dict(dict) => {
            for (key, value) in dict.keys.iter().zip(&dict.values) {
                if key.is_none() {
                    read(value);
                }
            }
        }
        Expr::ListComp(each) => each.generators.iter().for_each(|each| read(&each.iter)),
        Expr::SetComp(each) => each.generators.iter().for_each(|each| read(&each.iter)),
        Expr::DictComp(each) => each.generators.iter().for_each(|each| read(&each.iter)),
        Expr::GeneratorExp(each) => each.generators.iter().for_each(|each| read(&each.iter)),
        _ => {}
    });
    for name in &reads {
        if let Some((_, read)) = mentions.get_mut(name.as_str()) {
            *read += 1;
        }
    }
    mentions
        .into_iter()
        .filter(|(_, (all, read))| all == read)
        .filter_map(|(name, _)| constants.get_key_value(name).map(|(name, _)| *name))
        .collect()
}
