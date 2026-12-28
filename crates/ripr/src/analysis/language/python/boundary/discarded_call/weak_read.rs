//! Reads of a bound owner result that say the same for everything the owner
//! returns (#20311): `assert r is not None`, `assert r` and
//! `assert isinstance(r, str)` pass on every branch of an owner that returns
//! only non-empty strings, so they do not observe which branch ran. They do
//! observe a branch that raises, as any call does, so an owner that may raise
//! past its first `if` keeps every read.

use super::super::super::module_constants::visit_exprs_in_statements;
use super::super::super::owner_method_result::{own_scope_returns, with_owner_body};
use super::super::super::related_tests::builtin_is_shadowed;
use super::super::super::source_facts::parse_module_result;
use super::super::super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{CmpOp, Constant, Expr, ExprCall, Mod, Stmt, UnaryOp};
use std::path::Path;

/// What every value the owner returns has in common. A property is `true`
/// only when each `return` shows it in its own text; a returned name or call
/// shows none, so a check that may tell such results apart stays a read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct ReturnShape {
    never_raises: bool,
    never_none: bool,
    always_true: bool,
    one_type: bool,
}

impl ReturnShape {
    /// The shape of `owner`'s results, or no shared property when the owner
    /// is wrapped, may yield, may raise on one branch only, may fall off its
    /// end, or cannot be found.
    pub(in super::super) fn of(owner: &PythonOwner, source: Option<&str>) -> Self {
        let plain = owner
            .decorators
            .iter()
            .all(|name| matches!(name.as_str(), "async_def" | "staticmethod" | "classmethod"));
        if !plain || owner.term_facts.may_yield() {
            return Self::default();
        }
        source
            .and_then(|source| {
                with_owner_body(source, owner, |body| {
                    if !branches_never_raise(body) || !always_leaves(body) {
                        return None;
                    }
                    let mut kinds = Vec::new();
                    own_scope_returns(body, &mut |value| kinds.push(value.and_then(Kind::of)));
                    kinds.into_iter().collect::<Option<Vec<Kind>>>()
                })
            })
            .flatten()
            .filter(|kinds| !kinds.is_empty())
            .map(|kinds| Self {
                never_raises: true,
                never_none: true,
                always_true: kinds.iter().all(|kind| kind.truthy),
                one_type: kinds
                    .iter()
                    .all(|kind| kind.type_name == kinds[0].type_name),
            })
            .unwrap_or_default()
    }
}

/// The builtin type a returned expression has whatever its operands hold,
/// and whether it is true whatever they hold. `None` itself has no kind.
struct Kind {
    type_name: &'static str,
    truthy: bool,
}

impl Kind {
    fn of(value: &Expr) -> Option<Self> {
        let kind = |type_name, truthy| Some(Self { type_name, truthy });
        let holds_element = |elements: &[Expr]| {
            elements
                .iter()
                .any(|item| !matches!(item, Expr::Starred(_)))
        };
        match value {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(text) => kind("str", !text.is_empty()),
                Constant::Bytes(bytes) => kind("bytes", !bytes.is_empty()),
                Constant::Bool(flag) => kind("bool", *flag),
                Constant::Int(number) => kind("int", number.to_string() != "0"),
                Constant::Float(number) => kind("float", number.abs() > 0.0),
                _ => None,
            },
            Expr::JoinedStr(joined) => kind(
                "str",
                joined.values.iter().any(|part| {
                    matches!(part, Expr::Constant(text)
                        if matches!(&text.value, Constant::Str(text) if !text.is_empty()))
                }),
            ),
            Expr::List(list) => kind("list", holds_element(&list.elts)),
            Expr::Tuple(tuple) => kind("tuple", holds_element(&tuple.elts)),
            Expr::Set(set) => kind("set", holds_element(&set.elts)),
            Expr::Dict(dict) => kind("dict", dict.keys.iter().any(Option::is_some)),
            _ => None,
        }
    }
}

/// Whether everything from the first `if` of `body` on only chooses between
/// returned values that evaluate without raising. A plain statement above that
/// `if` decides nothing, so it runs the same way whichever branch follows.
fn branches_never_raise(body: &[Stmt]) -> bool {
    let first = body
        .iter()
        .position(|stmt| matches!(stmt, Stmt::If(_)))
        .unwrap_or(0);
    let (above, rest) = body.split_at(first);
    let decides = |stmt: &Stmt| {
        let mut found = !matches!(stmt, Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::Expr(_));
        visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| {
            found |= matches!(expr, Expr::Compare(_) | Expr::BoolOp(_) | Expr::IfExp(_));
        });
        found
    };
    !above.iter().any(decides) && rest.iter().all(never_raises)
}

fn never_raises(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Pass(_) => true,
        Stmt::Return(returned) => returned.value.as_deref().is_none_or(is_inert),
        Stmt::If(branch) => {
            is_inert(&branch.test) && branch.body.iter().chain(&branch.orelse).all(never_raises)
        }
        _ => false,
    }
}

/// Whether evaluating `expr` runs none of the program's own code and cannot
/// raise for ordinary values: names, constants and displays, comparisons and
/// `and`/`or`/`not` of them, and f-strings that insert them unformatted.
pub(in crate::analysis::language::python) fn is_inert(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::UnaryOp(operation) => match operation.op {
            UnaryOp::Not => is_inert(&operation.operand),
            _ => matches!(operation.operand.as_ref(), Expr::Constant(_)),
        },
        Expr::BoolOp(joined) => joined.values.iter().all(is_inert),
        Expr::Compare(compare) => {
            is_inert(&compare.left) && compare.comparators.iter().all(is_inert)
        }
        Expr::JoinedStr(joined) => joined.values.iter().all(is_inert),
        Expr::FormattedValue(value) => value.format_spec.is_none() && is_inert(&value.value),
        Expr::List(list) => list.elts.iter().all(is_inert),
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_inert),
        // A list as an element or a key raises.
        Expr::Set(set) => set
            .elts
            .iter()
            .all(|item| matches!(item, Expr::Constant(_))),
        Expr::Dict(dict) => {
            dict.keys
                .iter()
                .all(|key| matches!(key, Some(Expr::Constant(_))))
                && dict.values.iter().all(is_inert)
        }
        _ => false,
    }
}

/// Whether a run of `body` ends in a `return` on every path this reader
/// follows, so the function never hands back the implicit `None`.
fn always_leaves(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::Return(_) => true,
        Stmt::If(branch) => always_leaves(&branch.body) && always_leaves(&branch.orelse),
        _ => false,
    })
}

/// Whether the statement `text`, a line of `test` that mentions `name`, only
/// checks what every result of the owner has in common, or prints it.
pub(super) fn says_the_same_for_every_result(
    text: &str,
    name: &str,
    test: &PythonTest,
    returns: ReturnShape,
) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<result-read>"), text.trim())
    else {
        return false;
    };
    let [stmt] = module.body.as_slice() else {
        return false;
    };
    let is_name = |expr: &Expr| matches!(expr, Expr::Name(read) if read.id.as_str() == name);
    // `isinstance(r, T)`, whatever `T` is, once every result has one type.
    let type_arguments = |arguments: &[Expr]| {
        returns.one_type
            && matches!(arguments, [read, class]
                if is_name(read) && matches!(class, Expr::Name(_) | Expr::Attribute(_)))
    };
    match stmt {
        Stmt::Assert(assertion) if assertion.msg.is_none() => match assertion.test.as_ref() {
            read if is_name(read) => returns.always_true,
            Expr::Compare(compare) => {
                returns.never_none
                    && is_name(&compare.left)
                    && matches!(compare.ops.as_slice(), [CmpOp::IsNot | CmpOp::NotEq])
                    && matches!(compare.comparators.as_slice(), [Expr::Constant(none)]
                        if none.value == Constant::None)
            }
            Expr::Call(call) => {
                matches!(call.func.as_ref(), Expr::Name(callee)
                    if callee.id.as_str() == "isinstance")
                    && call.keywords.is_empty()
                    && type_arguments(&call.args)
                    && !builtin_is_shadowed(test, "isinstance")
            }
            _ => false,
        },
        Stmt::Expr(statement) => match statement.value.as_ref() {
            Expr::Call(call) if super::is_unittest_assertion(&call.func) => {
                let Expr::Attribute(method) = call.func.as_ref() else {
                    return false;
                };
                call.keywords.is_empty()
                    && match (method.attr.as_str(), call.args.as_slice()) {
                        ("assertTrue", [read]) => is_name(read) && returns.always_true,
                        ("assertIsNotNone", [read]) => is_name(read) && returns.never_none,
                        ("assertIsInstance", arguments) => type_arguments(arguments),
                        _ => false,
                    }
            }
            Expr::Call(call) => only_prints(call, test, returns),
            _ => false,
        },
        _ => false,
    }
}

/// Whether `call` is the builtin `print` in a test that shows no way to read
/// what was printed, of a result that every branch of the owner gives.
pub(in super::super) fn only_prints(
    call: &ExprCall,
    test: &PythonTest,
    returns: ReturnShape,
) -> bool {
    returns.never_raises
        && matches!(call.func.as_ref(), Expr::Name(callee) if callee.id.as_str() == "print")
        && call.keywords.is_empty()
        && !builtin_is_shadowed(test, "print")
        && test
            .fixtures
            .iter()
            .all(|fixture| test.direct_parametrized.contains(fixture))
        && !std::iter::once(&test.body_text)
            .chain(&test.decorators)
            .any(|text| {
                ["stdout", "builtins", "patch", "capture"]
                    .iter()
                    .any(|channel| text.contains(channel))
            })
}
