//! Which module constants keep the value they are defined with.
//!
//! `LIMITS = [3]` is bound once, yet `LIMITS[0] = 9`, `LIMITS.append(9)`,
//! `other = LIMITS` or `fill(LIMITS)` can change what a function finds in it.
//! A list or dict is therefore read only when every other mention of its name
//! in the module is one that can neither change nor hand on the object, and
//! no setup code of a test names it.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::*;

/// Built-ins that neither change an argument nor keep it.
const READERS: [&str; 18] = [
    "len",
    "min",
    "max",
    "sum",
    "any",
    "all",
    "sorted",
    "list",
    "tuple",
    "set",
    "frozenset",
    "dict",
    "enumerate",
    "zip",
    "range",
    "str",
    "repr",
    "isinstance",
];
/// Methods of a list or dict that only read it.
const READING_METHODS: [&str; 7] = ["get", "keys", "values", "items", "index", "count", "copy"];

/// Names whose object the module may change after its definition.
pub(super) fn changeable_names(body: &[Stmt], names: &ModuleBindingFacts) -> BTreeSet<String> {
    let mut mentions: BTreeMap<String, usize> = BTreeMap::new();
    let mut reads: BTreeMap<String, usize> = BTreeMap::new();
    let mut read = |expression: &Expr| {
        if let Expr::Name(name) = expression {
            *reads.entry(name.id.to_string()).or_default() += 1;
        }
    };
    visit_exprs_in_statements(body, &mut |expression| {
        match expression {
            Expr::Name(name) => *mentions.entry(name.id.to_string()).or_default() += 1,
            Expr::Subscript(subscript) if matches!(subscript.ctx, ast::ExprContext::Load) => {
                read(&subscript.value);
            }
            Expr::Compare(compare) => {
                read(&compare.left);
                compare.comparators.iter().for_each(&mut read);
            }
            Expr::BinOp(binary) => {
                read(&binary.left);
                read(&binary.right);
            }
            Expr::UnaryOp(unary) => read(&unary.operand),
            Expr::IfExp(choice) => read(&choice.test),
            Expr::FormattedValue(part) => read(&part.value),
            Expr::ListComp(comprehension) => iterated(&comprehension.generators, &mut read),
            Expr::SetComp(comprehension) => iterated(&comprehension.generators, &mut read),
            Expr::DictComp(comprehension) => iterated(&comprehension.generators, &mut read),
            Expr::GeneratorExp(comprehension) => iterated(&comprehension.generators, &mut read),
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Name(callee)
                    if READERS.contains(&callee.id.as_str())
                        && names.unbound(callee.id.as_str()) =>
                {
                    call.args.iter().for_each(&mut read);
                }
                Expr::Attribute(method) if READING_METHODS.contains(&method.attr.as_str()) => {
                    read(&method.value);
                }
                Expr::Attribute(method)
                    if method.attr.as_str() == "join"
                        && matches!(method.value.as_ref(), Expr::Constant(_)) =>
                {
                    call.args.iter().for_each(&mut read);
                }
                _ => {}
            },
            _ => {}
        };
    });
    visit_statements(body, &mut |statement| match statement {
        Stmt::For(each) => read(&each.iter),
        Stmt::If(branch) => read(&branch.test),
        Stmt::While(repeated) => read(&repeated.test),
        _ => {}
    });
    // One mention is the definition itself.
    mentions
        .into_iter()
        .filter(|(name, count)| *count > reads.get(name).copied().unwrap_or(0) + 1)
        .map(|(name, _)| name)
        .collect()
}

fn iterated(generators: &[ast::Comprehension], read: &mut impl FnMut(&Expr)) {
    for generator in generators {
        read(&generator.iter);
    }
}

/// Whether code outside the module may change the value: a list or dict.
pub(super) fn is_changeable(value: &Value) -> bool {
    matches!(value, Value::List(_) | Value::Dict(_))
}

/// Whether `value` holds a list or dict inside another value, which a caller
/// can reach through an item.
pub(super) fn holds_changeable(value: &Value) -> bool {
    match value {
        Value::List(items) | Value::Tuple(items) => items
            .iter()
            .any(|item| is_changeable(item) || holds_changeable(item)),
        Value::Dict(entries) => entries
            .iter()
            .any(|(_, item)| is_changeable(item) || holds_changeable(item)),
        _ => false,
    }
}
