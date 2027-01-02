//! Names whose value another place may supply (#23094).
//!
//! ```python
//! VIEWS = {"plain": str}
//!
//! def shown(name):
//!     return VIEWS[name]("q").show()     # a conftest sets `VIEWS["c"] = NoOption`
//! ```
//!
//! The text of the file does not show such a value, so what a method does with
//! it may run the changed method.

use super::plain_dotted_name;
use rustpython_parser::ast::{Expr, Stmt};

/// Calls whose result stays what the call made it.
const FIXED: [&str; 17] = [
    "NewType",
    "ParamSpec",
    "Path",
    "TypeVar",
    "bool",
    "bytes",
    "compile",
    "float",
    "frozenset",
    "getLogger",
    "int",
    "join",
    "len",
    "namedtuple",
    "object",
    "str",
    "tuple",
];

/// `HOOK = None`, `REGISTRY = {}`, `VIEWS = {"plain": str}`,
/// `CURRENT = ContextVar("current")`, a class that holds one, and a function
/// under `@singledispatch`, which takes further versions from anywhere.
pub(super) fn may_be_refilled(statement: &Stmt) -> bool {
    match statement {
        Stmt::ClassDef(class) => class.body.iter().any(may_be_refilled),
        Stmt::FunctionDef(function) => dispatched(&function.decorator_list),
        Stmt::AsyncFunctionDef(function) => dispatched(&function.decorator_list),
        Stmt::Assign(assign) => changeable(&assign.value),
        Stmt::AnnAssign(assign) => assign.value.as_deref().is_some_and(changeable),
        _ => false,
    }
}

fn dispatched(decorators: &[Expr]) -> bool {
    decorators.iter().any(|decorator| {
        plain_dotted_name(decorator)
            .is_some_and(|name| matches!(last(&name), "singledispatch" | "singledispatchmethod"))
    })
}

fn changeable(value: &Expr) -> bool {
    match value {
        Expr::Constant(constant) => constant.value.is_none(),
        Expr::List(_)
        | Expr::Dict(_)
        | Expr::Set(_)
        | Expr::ListComp(_)
        | Expr::DictComp(_)
        | Expr::SetComp(_) => true,
        // `", ".join(NAMES)` is a text; the names in the arguments are read apart.
        Expr::Call(call) => {
            let text_method = matches!(
                call.func.as_ref(),
                Expr::Attribute(method) if matches!(method.value.as_ref(), Expr::Constant(_))
            );
            !text_method
                && plain_dotted_name(&call.func).is_none_or(|name| !FIXED.contains(&last(&name)))
        }
        Expr::Tuple(tuple) => tuple.elts.iter().any(changeable),
        Expr::BoolOp(either) => either.values.iter().any(changeable),
        Expr::IfExp(either) => changeable(&either.body) || changeable(&either.orelse),
        Expr::NamedExpr(named) => changeable(&named.value),
        _ => false,
    }
}

fn last(dotted: &str) -> &str {
    dotted.rsplit('.').next().unwrap_or(dotted)
}
