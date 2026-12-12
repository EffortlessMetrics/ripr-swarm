//! Coarse-projection detection for owner calls inside an assertion
//! (RIPR-SPEC-0238 rule 30).
//!
//! `assertEqual(f(2) is None, False)`, `assertEqual(f(2) > 0, True)`,
//! `assert price(3) % 3 == 0`, `assertEqual(f(2).__class__.__name__, 'int')`
//! and `assertEqual(len(str(f(2))), 1)` compare with `==` and so look like
//! exact-value oracles, but what they compare is a coarse property of the
//! owner's result (its nullness, sign, residue, class name or length), which
//! the changed value usually shares with the old one. A projection that the
//! edit leaves unchanged cannot notice the edit, so the assertion earns no
//! `exposed` credit; the owner stays `weakly_exposed`.
//!
//! The rule refuses credit only when the assertion calls the owner and every
//! such call sits under a coarse projection. A direct operand, or an owner
//! call that also appears bare elsewhere in the assertion, keeps its verdict.
//! `len(...)` over an owner result is coarse only through a closed allow-list:
//! `len(str|repr(<owner mention>))` measures text, and `len(<owner call>)`
//! (optionally wrapped in `list`/`tuple`/`sorted`/`reversed`) counts elements
//! that a changed `yield` or comprehension element (`element_only_change`)
//! leaves as they were. Any other shape (`len(",".join(..))`, `len(f(3)[0])`,
//! `len(f(3).attr)`, `len(set(..))`) can change length and keeps its verdict.
//! `list`/`tuple`/`sorted`/`set`/`frozenset` over an owner call discard the
//! result's container type, so they are coarse for an edit that changes only
//! that type (`container_type_only_change`: `seq[-n:]` to `tuple(seq[-n:])`,
//! `[a, b]` to `(a, b)`); `list(tail(2, xs)) == [2, 1]` passes either way
//! (#17642).
//! Only the operands of a top-level `assert` (or the sole argument of
//! `assertTrue`/`assertFalse`) are the asserted values; a comparison there
//! is a genuine pin. A comparison passed as a value (`assertEqual(f(2) > 0,
//! True)`) is a coarse projection. `%` with a string left operand is string
//! formatting, not a remainder.

use super::source_facts::parse_module_result;
use super::{expr_full_name, source_utils::text_for_range};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Wrappers that re-materialize their one argument keeping every element, so
/// the count equals the count of the wrapped owner result. `set` and
/// `frozenset` are deliberately absent: they dedupe, so an element-only edit
/// can change the count.
const MATERIALIZERS: &[&str] = &["list", "tuple", "sorted", "reversed"];

/// Wrappers whose result does not depend on whether their one argument is a
/// list, a tuple or another iterable of the same elements in the same order.
const TYPE_NORMALIZERS: &[&str] = &["list", "tuple", "sorted", "set", "frozenset"];

/// Order-preserving conversions an edit may add or remove around an
/// expression without changing its elements. `set`, `frozenset` and `sorted`
/// are absent: they dedupe or reorder.
const ORDER_PRESERVING_CONVERSIONS: &[&str] = &["list", "tuple"];

/// Whether the edit from `old` to `new` changes only the container type of a
/// value: it wraps or unwraps one expression in `list(...)`/`tuple(...)`, or
/// turns a `[...]` display into a `(...)` display or back (#17642). `false`
/// when the old line is unknown.
pub(super) fn container_type_only_change(old: Option<&str>, new: &str) -> bool {
    let Some(old) = old else {
        return false;
    };
    let (old, new) = (old.trim(), new.trim());
    if old == new {
        return false;
    }
    unwraps_to(new, old) || unwraps_to(old, new) || display_kind_swap(old, new)
}

/// Whether removing one `list(`/`tuple(` call wrapper from `wrapped` gives
/// exactly `bare`.
fn unwraps_to(wrapped: &str, bare: &str) -> bool {
    ORDER_PRESERVING_CONVERSIONS.iter().any(|name| {
        let needle = format!("{name}(");
        wrapped.match_indices(&needle).any(|(start, _)| {
            let preceded_by_identifier = wrapped[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.');
            if preceded_by_identifier {
                return false;
            }
            let open = start + needle.len() - 1;
            matching_close(wrapped, open).is_some_and(|close| {
                let inner = &wrapped[open + 1..close];
                !inner.trim().is_empty()
                    && super::no_behavior::split_top_level_args(inner).len() == 1
                    && format!("{}{inner}{}", &wrapped[..start], &wrapped[close + 1..]) == bare
            })
        })
    })
}

/// The index of the bracket closing the one at `open`, outside string
/// literals.
fn matching_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in text[open..].char_indices() {
        if let Some(open_quote) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Keywords after which a `[` opens a display rather than a subscript.
const DISPLAY_KEYWORDS: &[&str] = &[
    "return", "yield", "in", "not", "and", "or", "is", "if", "else", "await", "assert", "del",
];

/// Whether `old` and `new` differ only by one `[...]` display becoming a
/// `(...)` display with at least one top-level comma, or back.
fn display_kind_swap(old: &str, new: &str) -> bool {
    let (old_bytes, new_bytes) = (old.as_bytes(), new.as_bytes());
    if old_bytes.len() != new_bytes.len() {
        return false;
    }
    let differing: Vec<usize> = (0..old_bytes.len())
        .filter(|&index| old_bytes[index] != new_bytes[index])
        .collect();
    let [open, close] = differing.as_slice() else {
        return false;
    };
    let swapped = |a: &[u8], b: &[u8]| {
        a[*open] == b'[' && a[*close] == b']' && b[*open] == b'(' && b[*close] == b')'
    };
    if !(swapped(old_bytes, new_bytes) || swapped(new_bytes, old_bytes)) {
        return false;
    }
    let (list_side, tuple_side) = if old_bytes[*open] == b'[' {
        (old, new)
    } else {
        (new, old)
    };
    // `[x]` to `(x)` is a parenthesised value, not a tuple; a subscript
    // `a[i]` is not a list display. A keyword before the bracket
    // (`return [a, b]`) is not an operand; a name that merely ends in one
    // (`myreturn[a, b]`) still is.
    let before = list_side[..*open].trim_end();
    let trailing_word_start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_')
        .last()
        .map(|(at, _)| at);
    let preceded_by_keyword =
        trailing_word_start.is_some_and(|at| DISPLAY_KEYWORDS.contains(&&before[at..]));
    let preceded_by_operand = !preceded_by_keyword
        && before.chars().next_back().is_some_and(|ch| {
            ch.is_alphanumeric() || matches!(ch, '_' | ')' | ']' | '}' | '"' | '\'')
        });
    !preceded_by_operand
        && matching_close(list_side, *open) == Some(*close)
        && matching_close(tuple_side, *open) == Some(*close)
        && super::no_behavior::split_top_level_args(&tuple_side[*open + 1..*close]).len() > 1
}

/// Whether the edit from `old` to `new` replaces only the element expression
/// of a `yield` or a comprehension, so the number of produced elements is
/// unchanged. `false` when the old line is unknown.
pub(super) fn element_only_change(old: Option<&str>, new: &str) -> bool {
    let Some(old) = old else {
        return false;
    };
    let (old, new) = (old.trim(), new.trim());
    if old == new {
        return false;
    }
    let plain_yield = |line: &str| {
        line.strip_prefix("yield ")
            .is_some_and(|rest| !rest.starts_with("from "))
    };
    if plain_yield(old) && plain_yield(new) {
        return true;
    }
    // A comprehension whose `for`/`if` clauses are untouched.
    match (old.find(" for "), new.find(" for ")) {
        (Some(old_at), Some(new_at)) => {
            old[old_at..] == new[new_at..]
                && old[..old_at].contains(['[', '(', '{'])
                && new[..new_at].contains(['[', '(', '{'])
        }
        _ => false,
    }
}

/// True when the assertion `text` calls one of `names` and every such call is
/// read only through a coarse projection of its result.
pub(super) fn owner_call_only_in_coarse_projection(
    text: &str,
    names: &[String],
    element_only: bool,
    container_type_only: bool,
) -> bool {
    let source = text.trim();
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<assertion>"), source) else {
        return false;
    };
    let [stmt] = module.body.as_slice() else {
        return false;
    };
    let mut walk = Walk {
        source,
        names,
        element_only,
        container_type_only,
        precise: 0,
        coarse: 0,
    };
    match stmt {
        Stmt::Assert(assert_stmt) => walk.operands(assert_stmt.test.as_ref()),
        Stmt::Expr(expr_stmt) => match expr_stmt.value.as_ref() {
            Expr::Call(call) => {
                let asserts_truth = expr_full_name(call.func.as_ref()).is_some_and(|name| {
                    matches!(
                        name.rsplit('.').next().unwrap_or(&name),
                        "assertTrue" | "assertFalse"
                    )
                });
                for argument in &call.args {
                    if asserts_truth {
                        walk.operands(argument);
                    } else {
                        walk.visit(argument, false);
                    }
                }
                for keyword in &call.keywords {
                    walk.visit(&keyword.value, false);
                }
            }
            other => walk.visit(other, false),
        },
        _ => return false,
    }
    walk.coarse > 0 && walk.precise == 0
}

struct Walk<'a> {
    source: &'a str,
    names: &'a [String],
    element_only: bool,
    container_type_only: bool,
    precise: usize,
    coarse: usize,
}

impl Walk<'_> {
    /// The operands of a top-level comparison are the asserted values.
    fn operands(&mut self, test: &Expr) {
        match test {
            Expr::Compare(compare) => {
                self.visit(compare.left.as_ref(), false);
                for comparator in &compare.comparators {
                    self.visit(comparator, false);
                }
            }
            // Each conjunct of `assert a and b` is asserted on its own, and
            // `assert not a == b` asserts the comparison's operands.
            Expr::BoolOp(bool_op) if bool_op.op == ast::BoolOp::And => {
                bool_op.values.iter().for_each(|value| self.operands(value));
            }
            Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
                self.operands(unary.operand.as_ref());
            }
            other => self.visit(other, false),
        }
    }

    fn is_owner_call(&self, call: &ast::ExprCall) -> bool {
        expr_full_name(call.func.as_ref()).is_some_and(|name| {
            self.names.iter().any(|owner| {
                !owner.is_empty() && (name == *owner || name.ends_with(&format!(".{owner}")))
            })
        })
    }

    fn mentions_owner(&self, expr: &Expr) -> bool {
        let text = text_for_range(self.source, expr.range());
        self.names
            .iter()
            .any(|name| !name.is_empty() && super::mentions_python_name(&text, name))
    }

    fn generators(&mut self, generators: &[ast::Comprehension], coarse: bool) {
        for generator in generators {
            self.visit(&generator.iter, coarse);
            generator
                .ifs
                .iter()
                .for_each(|cond| self.visit(cond, coarse));
        }
    }

    fn visit(&mut self, expr: &Expr, coarse: bool) {
        match expr {
            Expr::Call(call) => {
                if self.is_owner_call(call) {
                    if coarse {
                        self.coarse += 1;
                    } else {
                        self.precise += 1;
                    }
                }
                let callee = expr_full_name(call.func.as_ref());
                let name = callee
                    .as_deref()
                    .map(|name| name.rsplit('.').next().unwrap_or(name));
                let inner = match (name, call.args.as_slice()) {
                    // `len(str(f(x)))` measures text; `len(list(gen(n)))` of an
                    // element-only edit counts elements the edit did not change.
                    (Some("len"), [argument]) => coarse || self.len_is_coarse(argument),
                    // `list(f(x))` reads the elements, not whether `f` built a
                    // list or a tuple (#17642). Only directly over the owner's
                    // result: `list(f(3) + [9])` concatenates first, and that
                    // concatenation does read the container type.
                    (Some(wrapper), [Expr::Call(argument)])
                        if self.container_type_only
                            && TYPE_NORMALIZERS.contains(&wrapper)
                            && self.is_owner_call(argument) =>
                    {
                        true
                    }
                    _ => coarse,
                };
                self.visit(call.func.as_ref(), coarse);
                // `all(f(x) == 6 for x in xs)` asserts each element's equality
                // just as a top-level `assert` does, so its operands are the
                // asserted values and a `==` there is a pin. Any other element
                // (an ordering, `is`, a bare value) is walked as a value.
                if !coarse && matches!(name, Some("all" | "any")) {
                    let equality = |element: &Expr| {
                        matches!(element, Expr::Compare(c) if c.ops.iter().all(|op|
                            matches!(op, ast::CmpOp::Eq | ast::CmpOp::NotEq)))
                    };
                    let element_and_generators = match call.args.as_slice() {
                        [Expr::GeneratorExp(comp)] => Some((&comp.elt, &comp.generators)),
                        [Expr::ListComp(comp)] => Some((&comp.elt, &comp.generators)),
                        _ => None,
                    };
                    if let Some((element, generators)) =
                        element_and_generators.filter(|(element, _)| equality(element))
                    {
                        self.operands(element.as_ref());
                        self.generators(generators, false);
                        return;
                    }
                }
                for argument in &call.args {
                    self.visit(argument, inner);
                }
                for keyword in &call.keywords {
                    self.visit(&keyword.value, inner);
                }
            }
            // A comparison reached here is consumed as a value (compared again
            // or passed to `assertEqual`), so only its boolean outcome is read.
            // Asserted comparisons go through `operands` instead.
            Expr::Compare(compare) => {
                self.visit(compare.left.as_ref(), true);
                for comparator in &compare.comparators {
                    self.visit(comparator, true);
                }
            }
            // `a or b` yields one of its operands, so it keeps their reading.
            Expr::BoolOp(bool_op) => bool_op.values.iter().for_each(|v| self.visit(v, coarse)),
            Expr::UnaryOp(unary) => self.visit(
                unary.operand.as_ref(),
                coarse || matches!(unary.op, ast::UnaryOp::Not),
            ),
            Expr::BinOp(bin_op) => {
                // `"fmt %s" % f(x)` is string formatting, not a remainder: only a
                // left operand that is not a string literal reads as a residue.
                let remainder = matches!(bin_op.op, ast::Operator::Mod)
                    && !matches!(
                        bin_op.left.as_ref(),
                        Expr::JoinedStr(_)
                            | Expr::Constant(ast::ExprConstant {
                                value: ast::Constant::Str(_) | ast::Constant::Bytes(_),
                                ..
                            })
                    );
                self.visit(bin_op.left.as_ref(), coarse || remainder);
                self.visit(bin_op.right.as_ref(), coarse);
            }
            Expr::Attribute(attribute) => {
                let coarse = coarse || matches!(attribute.attr.as_str(), "__class__" | "__name__");
                self.visit(attribute.value.as_ref(), coarse);
            }
            Expr::Subscript(subscript) => {
                self.visit(subscript.value.as_ref(), coarse);
                self.visit(subscript.slice.as_ref(), coarse);
            }
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|e| self.visit(e, coarse)),
            Expr::List(list) => list.elts.iter().for_each(|e| self.visit(e, coarse)),
            Expr::Starred(starred) => self.visit(starred.value.as_ref(), coarse),
            Expr::Await(await_expr) => self.visit(await_expr.value.as_ref(), coarse),
            Expr::Set(set) => set.elts.iter().for_each(|e| self.visit(e, coarse)),
            Expr::Dict(dict) => {
                dict.keys
                    .iter()
                    .flatten()
                    .for_each(|k| self.visit(k, coarse));
                dict.values.iter().for_each(|v| self.visit(v, coarse));
            }
            Expr::GeneratorExp(comp) => {
                self.visit(comp.elt.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            Expr::ListComp(comp) => {
                self.visit(comp.elt.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            Expr::SetComp(comp) => {
                self.visit(comp.elt.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            Expr::DictComp(comp) => {
                self.visit(comp.key.as_ref(), coarse);
                self.visit(comp.value.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            // `a if c else b` yields one branch, so it keeps their reading; the
            // condition only selects the branch and is read as a value.
            Expr::IfExp(if_exp) => {
                self.visit(if_exp.test.as_ref(), coarse);
                self.visit(if_exp.body.as_ref(), coarse);
                self.visit(if_exp.orelse.as_ref(), coarse);
            }
            Expr::Lambda(lambda) => self.visit(lambda.body.as_ref(), coarse),
            Expr::Name(_) | Expr::Constant(_) => {}
            // A shape the walk still does not follow: an owner mention there is
            // a read it cannot place. Demotion needs proof that every owner
            // call is coarse, so it counts as precise and the verdict stays.
            other => {
                if self.mentions_owner(other) {
                    self.precise += 1;
                }
            }
        }
    }

    /// Whether `len(argument)` reads a length the edit leaves unchanged: text
    /// length of an owner result, or the element count of a bare owner call
    /// (through count-preserving materializers) under an element-only edit.
    fn len_is_coarse(&self, argument: &Expr) -> bool {
        let mut inner = argument;
        while let Expr::Call(call) = inner {
            let name = expr_full_name(call.func.as_ref());
            let name = name.as_deref().map(|n| n.rsplit('.').next().unwrap_or(n));
            match (name, call.args.as_slice()) {
                (Some("str" | "repr"), [_]) => return self.mentions_owner(inner),
                (Some(wrapper), [only]) if MATERIALIZERS.contains(&wrapper) => inner = only,
                _ => break,
            }
        }
        self.element_only && matches!(inner, Expr::Call(call) if self.is_owner_call(call))
    }
}

#[cfg(test)]
mod tests;
