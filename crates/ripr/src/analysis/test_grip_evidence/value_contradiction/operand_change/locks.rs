//! #23301: a value behind a `Mutex`.
//!
//! `*self.t.lock().unwrap() = n * 2;` writes to a place as `self.t = n * 2;`
//! does. Such a value is held as a record with one field, whose name no struct
//! can have, and `lock().unwrap()` names that field.
//!
//! `&self` is enough to write through a mutex, and a second `Arc` reaches the
//! same value. A write is followed only through the name it is made by, so no
//! name of a body, no copy and no returned value may hold a mutex that the
//! caller also has.

use super::body_owner::{held_at, place_in, plain_binding};
use super::{BTreeMap, Operand, parse_operand};
use ra_ap_syntax::{AstNode, ast, ast::HasArgList};

type Names = BTreeMap<String, Operand>;

const MUTEX: &str = "Mutex";
/// The field that holds the value.
const HELD: &str = "lock()";

/// `value` behind a new mutex.
pub(super) fn closed(value: Operand) -> Operand {
    Operand::Record(
        MUTEX.to_string(),
        BTreeMap::from([(HELD.to_string(), value)]),
    )
}

/// The value of `Mutex::new(2)`.
pub(super) fn constructor(path: &str, arguments: &[Operand]) -> Option<Operand> {
    let ([value], "Mutex::new" | "Mutex::from" | "std::sync::Mutex::new") = (arguments, path)
    else {
        return None;
    };
    Some(closed(value.clone()))
}

/// The value in a mutex.
pub(super) fn opened(value: Operand) -> Option<Operand> {
    match value {
        Operand::Record(path, mut fields) if path == MUTEX => fields.remove(HELD),
        _ => None,
    }
}

/// The mutex that `t.lock().unwrap()` opens, and the name of its field. In a
/// test that passes, no thread panicked while it held the lock, so it opens.
pub(super) fn opens(expr: &ast::Expr) -> Option<(ast::Expr, &'static str)> {
    let ast::Expr::MethodCallExpr(unwrapped) = expr else {
        return None;
    };
    if !matches!(
        unwrapped.name_ref()?.text(),
        "unwrap" | "expect" | "unwrap_or_else"
    ) {
        return None;
    }
    let ast::Expr::MethodCallExpr(lock) = unwrapped.receiver()? else {
        return None;
    };
    let is_lock = lock.name_ref()?.text() == "lock" && lock.arg_list()?.args().next().is_none();
    is_lock.then_some((lock.receiver()?, HELD))
}

/// Whether `statement` assigns to the value in a mutex or a field of it, as
/// `*self.t.lock().unwrap() = n * 2;` does.
pub(in crate::analysis) fn assigns_through_a_lock(statement: &str) -> bool {
    let statement = statement.trim().trim_end_matches(';');
    let Some(ast::Expr::BinExpr(write)) = parse_operand(statement) else {
        return false;
    };
    let mut place = write.lhs();
    while let Some(held) = place {
        if opens(&held).is_some() {
            return matches!(write.op_kind(), Some(ast::BinaryOp::Assignment { .. }));
        }
        place = match held {
            ast::Expr::FieldExpr(field) => field.expr(),
            ast::Expr::ParenExpr(inner) => inner.expr(),
            ast::Expr::PrefixExpr(of) if of.op_kind() == Some(ast::UnaryOp::Deref) => of.expr(),
            _ => None,
        };
    }
    false
}

/// Whether `function` may write through a mutex: it assigns to one, lends its
/// value, calls a method of it that is not known to read, or keeps it in a
/// `mut` name.
pub(super) fn writes_through(function: &ast::Fn) -> bool {
    let is_open = |expr: Option<ast::Expr>| expr.is_some_and(|expr| opens(&expr).is_some());
    let opens_within = |expr: Option<ast::Expr>| {
        expr.is_some_and(|expr| {
            let mut parts = expr.syntax().descendants().filter_map(ast::Expr::cast);
            parts.any(|part| opens(&part).is_some())
        })
    };
    function.syntax().descendants().any(|node| {
        if let Some(binding) = ast::LetStmt::cast(node.clone()) {
            return is_open(binding.initializer())
                && matches!(binding.pat(), Some(ast::Pat::IdentPat(name)) if name.mut_token().is_some());
        }
        match ast::Expr::cast(node) {
            Some(ast::Expr::BinExpr(write)) => {
                matches!(write.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                    && opens_within(write.lhs())
            }
            Some(ast::Expr::RefExpr(lent)) => {
                lent.mut_token().is_some() && opens_within(lent.expr())
            }
            Some(ast::Expr::MethodCallExpr(call)) => {
                is_open(call.receiver())
                    && call.name_ref().is_none_or(|name| {
                        !matches!(
                            name.text(),
                            "len" | "is_empty" | "get" | "iter" | "contains" | "clone" | "first" | "last"
                        )
                    })
            }
            _ => false,
        }
    })
}

/// The name of `let mut held = self.t.lock().unwrap();`, with the place it
/// opens. No one else reaches the value until the block ends, so what the name
/// holds then is what the mutex is left with.
pub(super) struct Guard {
    place: ast::Expr,
}

impl Guard {
    /// The guard that `binding` binds, its name, and the value it then holds.
    pub(super) fn of(binding: &ast::LetStmt, names: &Names) -> Option<(Self, String, Operand)> {
        let place = binding.initializer()?;
        opens(&place)?;
        let ast::Pat::IdentPat(pattern) = binding.pat()? else {
            return None;
        };
        if binding.ty().is_some() {
            return None;
        }
        let held = held_at(&place, names)?.clone();
        Some((Self { place }, plain_binding(&pattern)?, held))
    }

    /// Leave `value` in the mutex.
    pub(super) fn close(&self, value: Operand, names: &mut Names) -> Option<()> {
        *place_in(&self.place, names)? = value;
        Some(())
    }
}

impl Operand {
    /// Whether some part of the value is behind a mutex.
    pub(super) fn holds_lock(&self) -> bool {
        match self {
            Self::Record(path, fields) => path == MUTEX || fields.values().any(Self::holds_lock),
            Self::Maybe(Some(held)) | Self::Outcome(Ok(held) | Err(held)) => held.holds_lock(),
            Self::List(held) | Self::Vector(held) => held.iter().any(Self::holds_lock),
            Self::Keyed(entries) => entries.operands().any(Self::holds_lock),
            _ => false,
        }
    }
}
