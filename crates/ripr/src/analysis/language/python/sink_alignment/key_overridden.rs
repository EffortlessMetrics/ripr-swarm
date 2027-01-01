//! #21905: a whole-dict comparison whose compared dict no longer holds the
//! owner's value for the changed key.
//!
//! `info` changes the value it returns under `"size"`. A test that writes its
//! own value there or drops the key before it compares (`r["size"] = 6`,
//! `r.update(size=6)`, `r.pop("size")`, `{**info(2), "size": 6}`,
//! `info(2) | {"size": 6}`, `dict(info(2), size=6)`, a comprehension that
//! leaves `"size"` out) passes whatever the changed line returns. The
//! comparison then does not observe the changed element, as one that reads only
//! a sibling key does not.
//!
//! #21906: the keys alone of the owner's dict (`list(info(2))`,
//! `set(info(2))`, `sorted(r)`, `info(2).keys()`) do not hold the changed
//! value either, so comparing them observes no changed element.
//!
//! Withholding only: a shape that is not read keeps the earlier reading. Only
//! a key both versions spell, with only its value changed, is read: after a
//! rename or an added key the key names are what changed. Only a side that
//! carries the owner's value counts (an owner call in it, or a local bound
//! once to one), so `info(2) == {**BASE, "size": 5}` keeps its credit. A
//! write whose value reads the local (`r["size"] = r["size"] + 1`) keeps it
//! too, and so does writing or dropping a key that did not change.

use super::super::PythonTest;
use super::super::admission::mentions_word;
use super::super::source_facts::parse_module_result;
use super::{dedent_python, parse_dict_literal_fields};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Whether the assertion at file line `line` of `test`, or `assertion` when
/// that line is not found, compares a dict in which a changed key no longer
/// holds the owner's value.
pub(super) fn changed_key_overridden(
    assertion: &str,
    line: Option<usize>,
    test: Option<&PythonTest>,
    (old_line, new_line): (Option<&str>, &str),
    owner_name: &str,
) -> bool {
    let Some(changed_keys) = revalued_keys(old_line, new_line) else {
        return false;
    };
    let changed_keys = changed_keys.as_slice();
    if let (Some(line), Some(test)) = (line, test)
        && let Some(hidden) = hidden_in_test(test, line, changed_keys, owner_name)
    {
        return hidden;
    }
    let text = assertion.trim();
    let text = text.strip_prefix("assert ").unwrap_or(text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<assertion>"), text) else {
        return false;
    };
    match module.body.as_slice() {
        [Stmt::Expr(statement)] => {
            let owner = OwnerDict {
                name: owner_name,
                locals: Vec::new(),
            };
            compared_operands(&statement.value).iter().any(|operand| {
                hides_inline(operand, changed_keys, &owner) || keys_only(operand, &owner)
            })
        }
        _ => false,
    }
}

/// The keys whose value changed when both versions of the dict literal spell
/// the same keys; `None` when a key was added, dropped or renamed, or the
/// line is not such a literal.
fn revalued_keys(old_line: Option<&str>, new_line: &str) -> Option<Vec<String>> {
    let old = parse_dict_literal_fields(old_line?)?;
    let new = parse_dict_literal_fields(new_line)?;
    let mut old_keys: Vec<&str> = old.iter().map(|(key, _)| key.as_str()).collect();
    let mut new_keys: Vec<&str> = new.iter().map(|(key, _)| key.as_str()).collect();
    old_keys.sort_unstable();
    new_keys.sort_unstable();
    if old_keys != new_keys {
        return None;
    }
    let changed: Vec<String> = new
        .iter()
        .filter(|(key, value)| {
            old.iter()
                .any(|(old_key, old_value)| old_key == key && old_value != value)
        })
        .map(|(key, _)| key.clone())
        .collect();
    (!changed.is_empty()).then_some(changed)
}

/// The owner's dict as a compared side may spell it.
struct OwnerDict<'a> {
    name: &'a str,
    /// Locals bound once, before the assertion, to an owner call.
    locals: Vec<&'a str>,
}

impl OwnerDict<'_> {
    /// Whether `expr` is an owner call or one of the locals.
    fn holds(&self, expr: &Expr) -> bool {
        calls_owner(expr, self.name)
            || matches!(expr, Expr::Name(name) if self.locals.contains(&name.id.as_str()))
    }
}

/// [`changed_key_overridden`] read from the test's own statements: `None`
/// when no top-level `assert` starts on `line`.
fn hidden_in_test(
    test: &PythonTest,
    line: usize,
    changed_keys: &[String],
    owner_name: &str,
) -> Option<bool> {
    let source = dedent_python(&test.body_text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-test-body>"), &source)
    else {
        return None;
    };
    let body = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => &function.body,
        [Stmt::AsyncFunctionDef(function)] => &function.body,
        _ => return None,
    };
    let line_of = |statement: &Stmt| {
        let at = usize::from(statement.range().start());
        test.line
            + source
                .get(..at)
                .map_or(0, |before| before.matches('\n').count())
    };
    let at = body
        .iter()
        .position(|statement| matches!(statement, Stmt::Assert(_)) && line_of(statement) == line)?;
    let Stmt::Assert(assertion) = &body[at] else {
        return None;
    };
    let operands = compared_operands(&assertion.test);
    let owner = OwnerDict {
        name: owner_name,
        locals: owner_locals(&body[..at], owner_name),
    };
    Some(operands.iter().any(|operand| {
        hides_inline(operand, changed_keys, &owner)
            || keys_only(operand, &owner)
            || match operand {
                Expr::Name(name) if owner.locals.contains(&name.id.as_str()) => {
                    body[..at].iter().any(|statement| {
                        overrides_key(statement, name.id.as_str(), changed_keys, &source)
                    })
                }
                _ => false,
            }
    }))
}

/// The locals that `statements` bind, once each, to the whole result of a
/// call of the owner (`r = info(2)`).
fn owner_locals<'a>(statements: &'a [Stmt], owner_name: &str) -> Vec<&'a str> {
    let mut bound: Vec<(&str, bool)> = Vec::new();
    for statement in statements {
        let Stmt::Assign(assign) = statement else {
            continue;
        };
        for target in &assign.targets {
            let Expr::Name(name) = target else {
                continue;
            };
            let owner_call = calls_owner(&assign.value, owner_name);
            match bound.iter_mut().find(|(seen, _)| *seen == name.id.as_str()) {
                Some(entry) => entry.1 = false,
                None => bound.push((name.id.as_str(), owner_call)),
            }
        }
    }
    bound
        .into_iter()
        .filter_map(|(name, owner_call)| owner_call.then_some(name))
        .collect()
}

/// Whether `expr` is a call of the owner: `info(2)`, `m.info(2)`, `Box().info()`.
fn calls_owner(expr: &Expr, owner_name: &str) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str() == owner_name,
        Expr::Attribute(attribute) => attribute.attr.as_str() == owner_name,
        _ => false,
    }
}

/// Whether `expr` holds only the keys of the owner's dict: `list(..)`,
/// `set(..)`, `frozenset(..)`, `sorted(..)` or `tuple(..)` of it, or its
/// `.keys()`, where it is an owner call or one of the owner's locals.
fn keys_only(expr: &Expr, owner: &OwnerDict<'_>) -> bool {
    let owner_dict = |expr: &Expr| owner.holds(expr);
    let Expr::Call(call) = expr else {
        return false;
    };
    if !call.keywords.is_empty() {
        return false;
    }
    match (call.func.as_ref(), call.args.as_slice()) {
        (Expr::Name(name), [argument])
            if matches!(
                name.id.as_str(),
                "list" | "set" | "frozenset" | "sorted" | "tuple"
            ) =>
        {
            owner_dict(argument)
                || matches!(argument, Expr::Call(inner)
                    if inner.args.is_empty()
                        && matches!(inner.func.as_ref(), Expr::Attribute(attribute)
                            if attribute.attr.as_str() == "keys" && owner_dict(&attribute.value)))
        }
        (Expr::Attribute(attribute), []) => {
            attribute.attr.as_str() == "keys" && owner_dict(&attribute.value)
        }
        _ => false,
    }
}

/// Both sides of a lone `==`.
fn compared_operands(test: &Expr) -> Vec<&Expr> {
    match test {
        Expr::Compare(compare)
            if matches!(compare.ops.as_slice(), [ast::CmpOp::Eq])
                && compare.comparators.len() == 1 =>
        {
            vec![compare.left.as_ref(), &compare.comparators[0]]
        }
        _ => Vec::new(),
    }
}

fn is_changed_key(expr: &Expr, changed_keys: &[String]) -> bool {
    matches!(expr, Expr::Constant(constant)
        if matches!(&constant.value, Constant::Str(key) if changed_keys.iter().any(|changed| changed == key)))
}

/// Whether `expr` itself puts its own value under a changed key, or leaves the
/// key out, of the owner's dict.
fn hides_inline(expr: &Expr, changed_keys: &[String], owner: &OwnerDict<'_>) -> bool {
    match expr {
        // `{**info(2), "size": 6}`: a key after the unpacking wins.
        Expr::Dict(dict) => {
            let unpacked = dict
                .keys
                .iter()
                .zip(&dict.values)
                .position(|(key, value)| key.is_none() && owner.holds(value));
            unpacked.is_some_and(|first| {
                dict.keys[first..]
                    .iter()
                    .flatten()
                    .any(|key| is_changed_key(key, changed_keys))
            })
        }
        // `info(2) | {"size": 6}`
        Expr::BinOp(binary) if matches!(binary.op, ast::Operator::BitOr) => {
            owner.holds(&binary.left)
                && matches!(binary.right.as_ref(), Expr::Dict(dict)
                    if dict.keys.iter().flatten().any(|key| is_changed_key(key, changed_keys)))
        }
        // `dict(info(2), size=6)`
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "dict")
                && call.args.len() == 1
                && owner.holds(&call.args[0])
                && call.keywords.iter().any(|keyword| {
                    keyword
                        .arg
                        .as_ref()
                        .is_some_and(|arg| changed_keys.iter().any(|key| key == arg.as_str()))
                })
        }
        // `{k: v for k, v in info(2).items() if k != "size"}`
        Expr::DictComp(comprehension) => comprehension.generators.iter().any(|generator| {
            let over_owner = matches!(&generator.iter, Expr::Call(call)
                if call.args.is_empty()
                    && matches!(call.func.as_ref(), Expr::Attribute(attribute)
                        if attribute.attr.as_str() == "items" && owner.holds(&attribute.value)));
            if !over_owner {
                return false;
            }
            let key = match &generator.target {
                Expr::Tuple(tuple) => match tuple.elts.first() {
                    Some(Expr::Name(name)) => name.id.as_str(),
                    _ => return false,
                },
                _ => return false,
            };
            generator
                .ifs
                .iter()
                .any(|condition| excludes_key(condition, key, changed_keys))
        }),
        _ => false,
    }
}

/// `k != "size"` or `k not in ("size", ..)` with `k` the comprehension's key.
fn excludes_key(condition: &Expr, key: &str, changed_keys: &[String]) -> bool {
    let Expr::Compare(compare) = condition else {
        return false;
    };
    let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return false;
    };
    if !matches!(compare.left.as_ref(), Expr::Name(name) if name.id.as_str() == key) {
        return false;
    }
    match op {
        ast::CmpOp::NotEq => is_changed_key(right, changed_keys),
        ast::CmpOp::NotIn => match right {
            Expr::Tuple(ast::ExprTuple { elts, .. })
            | Expr::List(ast::ExprList { elts, .. })
            | Expr::Set(ast::ExprSet { elts, .. }) => elts
                .iter()
                .any(|element| is_changed_key(element, changed_keys)),
            _ => false,
        },
        _ => false,
    }
}

/// Whether `statement` writes or drops a changed key of the dict `local`:
/// `r["size"] = ..`, `del r["size"]`, `r.pop("size")`, `r.update(size=..)`,
/// `r.update({"size": ..})`, where the written value does not read `local`
/// (`r["size"] = r["size"] + 1` still reads the owner's value).
fn overrides_key(statement: &Stmt, local: &str, changed_keys: &[String], source: &str) -> bool {
    let reads_local = |expr: &Expr| {
        let range = expr.range();
        source
            .get(usize::from(range.start())..usize::from(range.end()))
            .is_none_or(|text| mentions_word(text, local))
    };
    let subscripts_key = |target: &Expr| {
        matches!(target, Expr::Subscript(subscript)
            if matches!(subscript.value.as_ref(), Expr::Name(name) if name.id.as_str() == local)
                && is_changed_key(&subscript.slice, changed_keys))
    };
    match statement {
        Stmt::Assign(assign) => {
            assign.targets.iter().any(subscripts_key) && !reads_local(&assign.value)
        }
        Stmt::Delete(delete) => delete.targets.iter().any(subscripts_key),
        Stmt::Expr(statement) => {
            let Expr::Call(call) = statement.value.as_ref() else {
                return false;
            };
            let Expr::Attribute(attribute) = call.func.as_ref() else {
                return false;
            };
            if !matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == local) {
                return false;
            }
            match attribute.attr.as_str() {
                "pop" => call
                    .args
                    .first()
                    .is_some_and(|key| is_changed_key(key, changed_keys)),
                "update" if call.args.iter().any(reads_local)
                    || call.keywords.iter().any(|keyword| reads_local(&keyword.value)) =>
                {
                    false
                }
                "update" => {
                    call.keywords.iter().any(|keyword| {
                        keyword
                            .arg
                            .as_ref()
                            .is_some_and(|arg| changed_keys.iter().any(|key| key == arg.as_str()))
                    }) || call.args.first().is_some_and(|argument| {
                        matches!(argument, Expr::Dict(dict)
                            if dict.keys.iter().flatten().any(|key| is_changed_key(key, changed_keys)))
                    })
                }
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
