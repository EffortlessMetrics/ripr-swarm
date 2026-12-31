//! Literal-input evaluation of a changed `return` expression (RIPR-SPEC-0243
//! rule 18).
//!
//! A strong exact assertion on an owner call only discriminates a changed
//! `return` expression when the call's inputs make the old and new
//! expressions produce different values. When every input is a literal and
//! the expression is built from literals, owner parameters, arithmetic,
//! comparisons, conditionals and `Math.min` / `Math.max` / `Math.abs` /
//! `Math.floor` / `Math.ceil` / `Math.trunc`, both sides can be evaluated
//! exactly. Anything else (a free identifier, a call, a non-literal
//! argument, mixed-type coercion) is unsupported and evaluates to `None`, so
//! the caller keeps the existing verdict. Rule 18 uses it only to withdraw
//! credit by showing two expressions agree. Two rules grant on `Some(false)`
//! only, when the two sides are shown to differ on the asserted literal
//! inputs: `returned_value_witness` (#16325) credits a strict exact
//! assertion, and the #16969 dropped boolean operand rule keeps an `exposed`
//! verdict; an unsupported expression fails closed for both.
//!
//! The case and trim methods of a literal-bound plain ASCII string are folded
//! too (#17985, `string_methods`).
//!
//! `String(x)` and `JSON.stringify(x)` of a literal-bound integer, boolean or
//! string are also folded (#12296), but only for the built-in globals: a
//! parameter of the owner named `String` or `JSON` refuses the fold, and so
//! does any other occurrence of either name in the owner's file that is not
//! a plain `String(` call or `JSON.stringify(` call (a module-scope
//! binding, import, export, class, function declaration, assignment, or a
//! `globalThis` / `window` / `eval` / `with` reference); see
//! [`conversion_globals_unshadowed`].

use super::*;
use oxc_ast::ast::{BinaryOperator, LogicalOperator, UnaryOperator};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
    /// #19680: a literal array; only rule 18's withdrawal reads one
    /// (`array_methods`).
    Arr(Vec<Val>),
}

/// Whether `value` is an array: the readers that grant credit refuse one.
fn is_array(value: &Val) -> bool {
    matches!(value, Val::Arr(_))
}

pub(super) type Env = Vec<(String, Val)>;

/// `Some(true)` when the old and new `return` expressions evaluate to the
/// same value for the literal `arguments` bound to `params` AND are not
/// equivalent everywhere: some nearby probe input (each numeric argument
/// shifted by one, zero, one, minus one) separates them. A behavior-preserving
/// rewrite (`a + b` to `b + a`) never separates, so it returns `None` and the
/// caller keeps the existing verdict. `Some(false)` when they differ on the
/// asserted inputs; `None` when either side or any argument is outside the
/// supported subset.
pub(crate) fn return_expressions_agree(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
) -> Option<bool> {
    expressions_agree(
        file,
        old_expression,
        new_expression,
        params,
        arguments,
        false,
    )
}

/// [`return_expressions_agree`] that also reads literal arrays and their
/// `sort` / `toSorted` calls (#19680). Only rule 18's withdrawal uses it:
/// there `Some(true)` withholds credit, while the readers that keep credit on
/// `Some(false)` refuse arrays.
pub(crate) fn return_expressions_agree_over_arrays(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
) -> Option<bool> {
    expressions_agree(
        file,
        old_expression,
        new_expression,
        params,
        arguments,
        true,
    )
}

fn expressions_agree(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
    arrays: bool,
) -> Option<bool> {
    if params.is_empty() || params.len() != arguments.len() {
        return None;
    }
    let old = old_expression.to_string();
    let new = new_expression.to_string();
    let (old_text, new_text) = (old.clone(), new.clone());
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let old = parse_expression(file, allocator, &old)?;
        let new = parse_expression(file, allocator, &new)?;
        let mut values = Vec::new();
        for argument in &arguments {
            let parsed = parse_expression(file, allocator, argument)?;
            values.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
            if !arrays && values.iter().any(is_array) {
                return None;
            }
        }
        let env: Env = params.iter().cloned().zip(values.iter().cloned()).collect();
        let (old_value, new_value) = (
            evaluate(&old.expression, &env, 0)?,
            evaluate(&new.expression, &env, 0)?,
        );
        if !arrays
            && [&old_value, &new_value]
                .into_iter()
                .chain(&values)
                .any(is_array)
        {
            return None;
        }
        if !same_value(&old_value, &new_value) {
            return Some(false);
        }
        // The asserted input and its neighbours may sit far from the changed
        // constant (`Math.min(100, ...)` edited to `200`, asserted at 40), so
        // a second grid also tries each number the edit added or removed. An
        // operator edit (`>=` to `>`) changes no number and keeps the
        // boundary-witness reading instead.
        let (old_numbers, new_numbers) = (numeric_literals(&old_text), numeric_literals(&new_text));
        let constants: Vec<f64> = old_numbers
            .iter()
            .filter(|n| !new_numbers.contains(n))
            .chain(new_numbers.iter().filter(|n| !old_numbers.contains(n)))
            .copied()
            .collect();
        // A `typeof` kind test is separated by an input of another kind or a
        // flipped flag, never by a shifted number (#12380), so those edits
        // also probe the other kinds.
        let kinds = old_text.contains("typeof") || new_text.contains("typeof");
        (separated_on_probe_grid(
            &old.expression,
            &new.expression,
            &params,
            &values,
            &[],
            kinds,
        ) || (!constants.is_empty()
            && separated_on_probe_grid(
                &old.expression,
                &new.expression,
                &params,
                &values,
                &constants,
                kinds,
            ))
            || string_methods::case_probe_separates(&old.expression, &new.expression, env))
        .then_some(true)
    })
    .ok()
    .flatten()
}

/// #17759: `Some(true)` when, for the literal `arguments` bound to `params`,
/// the `condition` selects the `removed` arm of a collapsed conditional
/// (`selects_when_truthy` names the condition value that does) AND the removed
/// and the `kept` arm evaluate to different values. `Some(false)` when the
/// call never enters the removed arm or both arms agree there; `None` when
/// any part is outside the supported subset. Only an argument that selects
/// the removed arm can be a witness, so a condition read as a truthy string
/// or number (`proto ? ..`) is judged on the argument's literal truthiness.
pub(crate) fn collapsed_arm_differs(
    file: &Path,
    arms: (&str, &str, &str),
    selects_when_truthy: bool,
    params: &[String],
    arguments: &[String],
) -> Option<bool> {
    if params.is_empty() || params.len() != arguments.len() {
        return None;
    }
    let (condition, removed, kept) = (arms.0.to_string(), arms.1.to_string(), arms.2.to_string());
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let arrays = false;
        let condition = parse_expression(file, allocator, &condition)?;
        let removed = parse_expression(file, allocator, &removed)?;
        let kept = parse_expression(file, allocator, &kept)?;
        let mut values = Vec::new();
        for argument in &arguments {
            let parsed = parse_expression(file, allocator, argument)?;
            values.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
            if !arrays && values.iter().any(is_array) {
                return None;
            }
        }
        let env: Env = params.iter().cloned().zip(values.iter().cloned()).collect();
        let truthy = match evaluate(&condition.expression, &env, 0)? {
            Val::Bool(flag) => flag,
            Val::Num(number) => number != 0.0 && !number.is_nan(),
            Val::Str(text) => !text.is_empty(),
            Val::Arr(_) => return None,
        };
        if truthy != selects_when_truthy {
            return Some(false);
        }
        Some(!same_value(
            &evaluate(&removed.expression, &env, 0)?,
            &evaluate(&kept.expression, &env, 0)?,
        ))
    })
    .ok()
    .flatten()
}

/// Whether the literal `arguments` put some comparison of numbers in one of
/// `expressions` exactly on its boundary: both of its sides evaluate to the
/// same number (`x + 1 >= 100` at `99`, `Math.floor(x / 2) > 100` at `201`).
/// There `>` and `>=` give different answers, whatever the sides are made of.
pub(crate) fn a_comparison_is_on_its_boundary(
    file: &Path,
    expressions: [&str; 2],
    params: &[String],
    arguments: &[String],
) -> bool {
    struct Boundary<'e> {
        env: &'e Env,
        found: bool,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Boundary<'_> {
        fn visit_binary_expression(&mut self, binary: &oxc_ast::ast::BinaryExpression<'a>) {
            if binary.operator.is_equality() || binary.operator.is_compare() {
                let sides = [&binary.left, &binary.right].map(|side| evaluate(side, self.env, 0));
                if let [Some(Val::Num(left)), Some(Val::Num(right))] = sides {
                    self.found |= left
                        .partial_cmp(&right)
                        .is_some_and(std::cmp::Ordering::is_eq);
                }
            }
            oxc_ast_visit::walk::walk_binary_expression(self, binary);
        }
    }
    if params.len() != arguments.len() {
        return false;
    }
    let expressions = expressions.map(str::to_string);
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let mut env = Env::new();
        for (name, argument) in params.into_iter().zip(&arguments) {
            let argument = parse_expression(file, allocator, argument)?;
            env.push((name, evaluate(&argument.expression, &Vec::new(), 0)?));
        }
        let mut boundary = Boundary {
            env: &env,
            found: false,
        };
        for expression in &expressions {
            let expression = parse_expression(file, allocator, expression)?;
            oxc_ast_visit::Visit::visit_expression(&mut boundary, &expression.expression);
        }
        Some(boundary.found)
    })
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// Whether `Math` can only be the built-in object in `source`, with its
/// functions as they are: every mention outside comments and strings calls a
/// member or reads a constant (`Math.floor(x)`, `Math.PI`), and nothing names
/// the global object, `stubGlobal`, `eval` or `with`. `Math.floor = ..` and
/// `vi.spyOn(Math, "floor")` refuse, and so does a module imported only for
/// its side effects.
pub(crate) fn math_is_untouched(source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut rest = masked.as_str();
    let mut before = None;
    while let Some(start) = rest.find(is_word) {
        if start > 0 {
            before = rest[..start].trim_end().chars().next_back().or(before);
        }
        let tail = &rest[start..];
        let end = tail.find(|c| !is_word(c)).unwrap_or(tail.len());
        let after = tail[end..].trim_start();
        match &tail[..end] {
            "globalThis" | "global" | "window" | "self" | "eval" | "with" | "Function"
            | "Reflect" | "stubGlobal" => return false,
            // A module loaded only for what it does (`import "./patch"`).
            "import" if after.starts_with(['"', '\'']) => return false,
            "Math" if before != Some('.') => {
                let Some(member) = after.strip_prefix('.').map(str::trim_start) else {
                    return false;
                };
                let next = member.trim_start_matches(is_word);
                let name = &member[..member.len() - next.len()];
                // A call reads the function, and a constant (`Math.PI`) cannot
                // be written. Any other use may store one: `Math.floor &&= ..`,
                // `[Math.floor] = [..]`.
                let constant = name
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
                if name.is_empty() || !(constant || next.trim_start().starts_with('(')) {
                    return false;
                }
            }
            _ => {}
        }
        before = None;
        rest = &tail[end..];
    }
    true
}

/// Whether a file that is neither the owner's nor the test's may replace a
/// member of `Math` for the whole run (`Math.floor = ..`,
/// `Object.assign(Math, ..)`, `vi.spyOn(Math, "floor")`,
/// `vi.stubGlobal("Math", ..)`), also through a cast or another name for the
/// object. Reading a member or taking the functions out of it
/// (`const { floor } = Math`) replaces nothing.
pub(crate) fn may_replace_math(source: &str) -> bool {
    if !source.contains("Math") {
        return false;
    }
    // The name in quotes reaches the object through its holder:
    // `globalThis["Math"]`, `stubGlobal("Math", ..)`.
    let named_by_holder = ["\"Math\"", "'Math'", "`Math`"].iter().any(|name| {
        source.match_indices(name).any(|(at, _)| {
            let before = source[..at].trim_end();
            if before.ends_with("stubGlobal(") || before.ends_with(")[") {
                return true;
            }
            before.strip_suffix(['[', ',']).is_some_and(|head| {
                ["globalThis", "global", "window", "self"]
                    .iter()
                    .any(|holder| head.trim_end().ends_with(holder))
            })
        })
    });
    if named_by_holder {
        return true;
    }
    let masked = ts_mask_literals_and_comments(source);
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    masked.match_indices("Math").any(|(at, word)| {
        let (before, after) = (&masked[..at], &masked[at + word.len()..]);
        if before.ends_with(is_word) || after.starts_with(is_word) {
            return false;
        }
        let after = after.trim_start();
        let Some(member) = after.strip_prefix('.') else {
            let taken_apart = before
                .trim_end()
                .strip_suffix('=')
                .is_some_and(|head| head.trim_end().ends_with('}'));
            // `keyof Math` and `keyof typeof Math` are types.
            let is_type = ["keyof", "typeof"].iter().any(|word| {
                before
                    .trim_end()
                    .strip_suffix(word)
                    .is_some_and(|head| !head.ends_with(is_word))
            });
            return !(taken_apart || is_type || reads_a_computed_member(before, after));
        };
        let deleted = before
            .trim_end()
            .strip_suffix("delete")
            .is_some_and(|head| !head.ends_with(is_word));
        // `(Math.floor) = ..` and `[Math.floor] = [..]` write it too.
        let next = member
            .trim_start()
            .trim_start_matches(is_word)
            .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '}'));
        let cast = next
            .strip_prefix("as")
            .is_some_and(|rest| !rest.starts_with(is_word));
        deleted || cast || is_assignment(next)
    })
}

/// Whether `Math[mode]` only reads: nothing deletes or writes what stands
/// there, also through brackets or a cast.
fn reads_a_computed_member(before: &str, after: &str) -> bool {
    let Some(key) = after.strip_prefix('[') else {
        return false;
    };
    let mut depth = 1_usize;
    let end = key.find(|c: char| {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        depth == 0
    });
    let Some(rest) = end.and_then(|end| key.get(end + 1..)) else {
        return false;
    };
    let closing = |c: char| c.is_whitespace() || matches!(c, ')' | ']' | '}');
    let rest = rest.trim_start_matches(closing);
    let rest = match rest.strip_prefix("as ") {
        Some(cast) => match cast.split_once(')') {
            Some((_, rest)) => rest.trim_start_matches(closing),
            None => return false,
        },
        None => rest,
    };
    let before = before.trim_end().trim_end_matches('(').trim_end();
    // `for (Math[name] of ..)` writes it for each round.
    !is_assignment(rest)
        && !rest.starts_with("of ")
        && !rest.starts_with("in ")
        && !["delete", "++", "--"]
            .iter()
            .any(|word| before.ends_with(word))
}

/// Whether `code` starts with an operator that writes what stands before it.
fn is_assignment(code: &str) -> bool {
    let operator = code
        .find(|c: char| !"+-*/%&|^?<>=".contains(c))
        .map_or(code, |end| &code[..end]);
    matches!(operator, "++" | "--")
        || operator.ends_with('=') && !matches!(operator, "==" | "===" | "<=" | ">=")
}

/// The numbers the old and the new `return` expression evaluate to for the
/// literal `arguments` bound to `params`, or `None` when either side or any
/// argument is outside the supported subset or does not evaluate to a number.
pub(crate) fn return_expression_numbers(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
) -> Option<(f64, f64)> {
    if params.is_empty() || params.len() != arguments.len() {
        return None;
    }
    let old = old_expression.to_string();
    let new = new_expression.to_string();
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let arrays = false;
        let old = parse_expression(file, allocator, &old)?;
        let new = parse_expression(file, allocator, &new)?;
        let mut values = Vec::new();
        for argument in &arguments {
            let parsed = parse_expression(file, allocator, argument)?;
            values.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
            if !arrays && values.iter().any(is_array) {
                return None;
            }
        }
        let env: Env = params.iter().cloned().zip(values).collect();
        match (
            evaluate(&old.expression, &env, 0)?,
            evaluate(&new.expression, &env, 0)?,
        ) {
            (Val::Num(old), Val::Num(new)) => Some((old, new)),
            _ => None,
        }
    })
    .ok()
    .flatten()
}

fn materialize_arguments(
    params: &[String],
    call_arguments: &[String],
    defaults: &[Option<String>],
) -> Option<Vec<String>> {
    if params.len() != defaults.len() {
        return None;
    }
    let mut materialized = Vec::with_capacity(params.len());
    for (index, _param) in params.iter().enumerate() {
        if index < call_arguments.len() {
            if call_arguments[index].trim() == "undefined" {
                materialized.push(defaults.get(index)?.clone()?);
            } else {
                materialized.push(call_arguments[index].clone());
            }
        } else {
            materialized.push(defaults.get(index)?.clone()?);
        }
    }
    Some(materialized)
}

/// `Some(true)` when materializing omitted parameters with the old vs new
/// default initializers makes the unchanged `return_expression` evaluate to
/// different values and exactly one equals `expected` (#17065). `None` when
/// any position lacks a known default or evaluation is unsupported.
pub(crate) fn expected_literal_splits_default_versions(
    file: &Path,
    return_expression: &str,
    params: &[String],
    call_arguments: &[String],
    old_defaults: &[Option<String>],
    new_defaults: &[Option<String>],
    expected: &str,
) -> Option<bool> {
    let arguments_old = materialize_arguments(params, call_arguments, old_defaults)?;
    let arguments_new = materialize_arguments(params, call_arguments, new_defaults)?;
    literal_argument_lists_split_expected(
        file,
        return_expression,
        params,
        &arguments_old,
        &arguments_new,
        expected,
    )
}

/// Whether `expression` evaluates to different values on two literal argument
/// lists and exactly one result equals `expected`.
fn literal_argument_lists_split_expected(
    file: &Path,
    expression: &str,
    params: &[String],
    arguments_old: &[String],
    arguments_new: &[String],
    expected: &str,
) -> Option<bool> {
    if params.is_empty()
        || params.len() != arguments_old.len()
        || params.len() != arguments_new.len()
    {
        return None;
    }
    let expression = expression.to_string();
    let expected = expected.to_string();
    let params = params.to_vec();
    let arguments_old = arguments_old.to_vec();
    let arguments_new = arguments_new.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let arrays = false;
        let expression = parse_expression(file, allocator, &expression)?;
        let expected = parse_expression(file, allocator, &expected)?;
        let expected = evaluate(&expected.expression, &Vec::new(), 0)?;
        let mut values_old = Vec::new();
        let mut values_new = Vec::new();
        for argument in &arguments_old {
            let parsed = parse_expression(file, allocator, argument)?;
            values_old.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
            if !arrays && values_old.iter().any(is_array) {
                return None;
            }
        }
        for argument in &arguments_new {
            let parsed = parse_expression(file, allocator, argument)?;
            values_new.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
            if !arrays && values_new.iter().any(is_array) {
                return None;
            }
        }
        let env_old: Env = params.iter().cloned().zip(values_old).collect();
        let env_new: Env = params.iter().cloned().zip(values_new).collect();
        let old = evaluate(&expression.expression, &env_old, 0)?;
        let new = evaluate(&expression.expression, &env_new, 0)?;
        if let (Val::Num(a), Val::Num(b)) = (&old, &new)
            && a.abs().to_bits() == 0
            && b.abs().to_bits() == 0
        {
            return Some(false);
        }
        Some(
            !same_value(&old, &new) && (same_value(&old, &expected) != same_value(&new, &expected)),
        )
    })
    .ok()
    .flatten()
}

/// `Some(true)` when, for the literal `arguments` bound to `params`, the old
/// and new `return` expressions evaluate to different values and exactly one
/// of them is the `expected` literal, so a strict equality assertion against
/// `expected` passes on one version and fails on the other (#16325). Two
/// zeros of opposite sign never count: a matcher that compares with `===`
/// accepts both. `Some(false)` when the outcome is the same on both versions;
/// `None` when any side is outside the supported subset.
pub(crate) fn expected_literal_splits_versions(
    file: &Path,
    old_expression: &str,
    new_expression: &str,
    params: &[String],
    arguments: &[String],
    expected: &str,
) -> Option<bool> {
    if params.is_empty() || params.len() != arguments.len() {
        return None;
    }
    let old = old_expression.to_string();
    let new = new_expression.to_string();
    let expected = expected.to_string();
    let params = params.to_vec();
    let arguments = arguments.to_vec();
    parse_on_worker(file, "", move |file, _source, allocator| {
        let arrays = false;
        let old = parse_expression(file, allocator, &old)?;
        let new = parse_expression(file, allocator, &new)?;
        let expected = parse_expression(file, allocator, &expected)?;
        let expected = evaluate(&expected.expression, &Vec::new(), 0)?;
        let mut values = Vec::new();
        for argument in &arguments {
            let parsed = parse_expression(file, allocator, argument)?;
            values.push(evaluate(&parsed.expression, &Vec::new(), 0)?);
            if !arrays && values.iter().any(is_array) {
                return None;
            }
        }
        let env: Env = params.iter().cloned().zip(values).collect();
        let old = evaluate(&old.expression, &env, 0)?;
        let new = evaluate(&new.expression, &env, 0)?;
        if let (Val::Num(a), Val::Num(b)) = (&old, &new)
            && a.abs().to_bits() == 0
            && b.abs().to_bits() == 0
        {
            return Some(false);
        }
        Some(
            !same_value(&old, &new) && (same_value(&old, &expected) != same_value(&new, &expected)),
        )
    })
    .ok()
    .flatten()
}

/// Whether some probe input makes the two expressions evaluate to different
/// values. Numeric arguments are shifted; a boolean or string argument takes
/// the few probe values of `string_methods::probe_axis`. Bounded so an owner with many parameters stays cheap.
fn separated_on_probe_grid(
    old: &Expression<'_>,
    new: &Expression<'_>,
    params: &[String],
    values: &[Val],
    constants: &[f64],
    kinds: bool,
) -> bool {
    const MAX_COMBINATIONS: usize = 4096;
    let axes: Vec<Vec<Val>> = values
        .iter()
        .map(|value| match value {
            Val::Num(n) => {
                let mut axis = Vec::new();
                let named = constants.iter().flat_map(|c| [*c, c - 1.0, c + 1.0]);
                for candidate in [*n, n - 1.0, n + 1.0, 0.0, 1.0, -1.0]
                    .into_iter()
                    .chain(named)
                {
                    if !axis.contains(&Val::Num(candidate)) {
                        axis.push(Val::Num(candidate));
                    }
                }
                if kinds {
                    axis.extend([Val::Str(String::new()), Val::Bool(true), Val::Bool(false)]);
                }
                axis
            }
            // #19680: an array is reversed and given a new least element.
            Val::Arr(items) => array_methods::probe_axis(items),
            other if kinds => {
                let mut axis = vec![other.clone()];
                for candidate in [
                    Val::Num(0.0),
                    Val::Str(String::new()),
                    Val::Bool(true),
                    Val::Bool(false),
                ] {
                    if !axis.contains(&candidate) {
                        axis.push(candidate);
                    }
                }
                axis
            }
            // #17985: a flag is flipped and a string re-cased, padded and
            // emptied, so `a && b` against `a || b` and `s.toLowerCase()`
            // against `s` are separated.
            other => string_methods::probe_axis(other),
        })
        .collect();
    let mut combinations: usize = 1;
    for axis in &axes {
        combinations = combinations.saturating_mul(axis.len());
    }
    if combinations > MAX_COMBINATIONS {
        return false;
    }
    for index in 0..combinations {
        let mut rest = index;
        let mut env: Env = Vec::new();
        for (param, axis) in params.iter().zip(&axes) {
            env.push((param.clone(), axis[rest % axis.len()].clone()));
            rest /= axis.len();
        }
        let (Some(a), Some(b)) = (evaluate(old, &env, 0), evaluate(new, &env, 0)) else {
            continue;
        };
        if a != b {
            return true;
        }
    }
    false
}

/// #11034: when multipliers are close, their products can round alike
/// throughout the local probe grid. Try an input at the scale where the
/// products are a unit apart. Floating-point rounding can defeat that
/// estimate, so only the evaluated results can establish separation.
pub(super) fn separating_floor_parameter<'a>(
    file: &Path,
    old: &'a str,
    new: &str,
    params: &[String],
) -> Option<&'a str> {
    let (name, before, after) = super::infection_shape::floor_multiplier_change(old, new)?;
    if params != [name] || before.to_bits() == after.to_bits() {
        return None;
    }
    let separates = |probe: f64| {
        let (a, b) = return_expression_numbers(file, old, new, params, &[probe.to_string()])?;
        Some(a.to_bits() != b.to_bits())
    };
    // When the estimate exceeds the safe range, the largest safe integer
    // can still straddle a floor boundary. If both products round down
    // alike there, try the largest safe power of two. Scaling by a power
    // of two preserves the factors' significant bits.
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    const MAX_SAFE_POWER_OF_TWO: f64 = 4_503_599_627_370_496.0;
    let estimate = (before - after).abs().recip().ceil();
    let distinct = separates(estimate.min(MAX_SAFE_INTEGER))?
        || (estimate > MAX_SAFE_INTEGER && separates(MAX_SAFE_POWER_OF_TWO)?);
    distinct.then_some(name)
}

/// Only a module containing one plain exported function with a single
/// parameter and this return. Imports, shadows, writes and defaults all
/// decline the extra floor probe, including escaped identifier spellings.
pub(super) fn isolated_floor_return(
    root: &Path,
    owner: &TypeScriptOwner,
    param: &str,
    line: &str,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> bool {
    let read = |path: &Path| {
        let bytes = crate::analysis::committed_source::read_source_bytes(root, path).ok()??;
        String::from_utf8(bytes).ok()
    };
    let Some(source) = read(&owner.file) else {
        return false;
    };
    if owner.name == "Math" || param == "Math" || owner.params != [param] {
        return false;
    }
    let mut lines = source.trim().lines();
    let Some((binding, tail)) = lines
        .next()
        .and_then(|head| head.strip_prefix(&format!("export function {}(", owner.name)))
        .and_then(|signature| signature.split_once(')'))
    else {
        return false;
    };
    if !(binding.trim() == param || binding.trim() == format!("{param}: number"))
        || !matches!(tail.trim(), "{" | ": number {")
        || lines.next().map(str::trim) != Some(line.trim())
        || lines.next().map(str::trim) != Some("}")
        || lines.next().is_some()
    {
        return false;
    }
    let files: std::collections::BTreeSet<_> = candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .map(|candidate| &candidate.test.file)
        .collect();
    files.into_iter().all(|file| {
        read(file).is_some_and(|test| {
            ![
                "Math",
                "global",
                "window",
                "self",
                "eval",
                "Function",
                "stubGlobal",
                "\\",
            ]
            .iter()
            .any(|name| test.contains(name))
        })
    })
}

/// The decimal number literals in `text`, at most `MAX_CONSTANTS` of them,
/// so the second probe grid stays within its combination bound.
fn numeric_literals(text: &str) -> Vec<f64> {
    const MAX_CONSTANTS: usize = 3;
    let mut found: Vec<f64> = Vec::new();
    let mut token = String::new();
    let flush = |token: &mut String, found: &mut Vec<f64>| {
        if let Ok(number) = token.parse::<f64>()
            && number.is_finite()
            && !found.contains(&number)
            && found.len() < MAX_CONSTANTS
        {
            found.push(number);
        }
        token.clear();
    };
    let mut previous_word = false;
    for c in text.chars().chain(std::iter::once(' ')) {
        let word = c == '_' || c == '$' || c.is_alphanumeric();
        if (c.is_ascii_digit() || (c == '.' && !token.is_empty()))
            && (!token.is_empty() || !previous_word)
        {
            token.push(c);
        } else {
            flush(&mut token, &mut found);
        }
        previous_word = word;
    }
    found
}

/// `Object.is` equality: `0` and `-0` differ, so a sign-only change is never
/// reported as agreeing.
fn same_value(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Num(x), Val::Num(y)) => !x.is_nan() && x.to_bits() == y.to_bits(),
        // #19680: deep equality, element by element (`toEqual`).
        (Val::Arr(x), Val::Arr(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_value(a, b))
        }
        _ => a == b,
    }
}

struct Parsed<'a> {
    expression: Expression<'a>,
}

fn parse_expression<'a>(
    file: &Path,
    allocator: &'a oxc_allocator::Allocator,
    text: &str,
) -> Option<Parsed<'a>> {
    let snippet = format!("({});", text.trim());
    let snippet: &str = allocator.alloc_str(&snippet);
    let ret = Parser::new(allocator, snippet, source_type_for(file)).parse();
    if !ret.errors.is_empty() || ret.program.body.len() != 1 {
        return None;
    }
    let mut body = ret.program.body;
    match body.pop()? {
        Statement::ExpressionStatement(statement) => Some(Parsed {
            expression: statement.unbox().expression,
        }),
        _ => None,
    }
}

const MAX_DEPTH: usize = 32;

pub(super) fn evaluate(expression: &Expression<'_>, env: &Env, depth: usize) -> Option<Val> {
    if depth > MAX_DEPTH {
        return None;
    }
    let next = depth + 1;
    match expression {
        Expression::ParenthesizedExpression(inner) => evaluate(&inner.expression, env, next),
        Expression::NumericLiteral(literal) => Some(Val::Num(literal.value)),
        Expression::StringLiteral(literal) => Some(Val::Str(literal.value.to_string())),
        Expression::BooleanLiteral(literal) => Some(Val::Bool(literal.value)),
        Expression::Identifier(identifier) => env
            .iter()
            .find(|(name, _)| name == identifier.name.as_str())
            .map(|(_, value)| value.clone()),
        Expression::TemplateLiteral(template) => {
            let mut out = String::new();
            for (index, quasi) in template.quasis.iter().enumerate() {
                out.push_str(quasi.value.cooked.as_ref()?.as_str());
                if let Some(substitution) = template.expressions.get(index) {
                    out.push_str(&to_text(&evaluate(substitution, env, next)?)?);
                }
            }
            Some(Val::Str(out))
        }
        Expression::UnaryExpression(unary) => {
            let operand = evaluate(&unary.argument, env, next)?;
            match (unary.operator, operand) {
                (UnaryOperator::UnaryNegation, Val::Num(n)) => finite(-n),
                (UnaryOperator::UnaryPlus, Val::Num(n)) => finite(n),
                (UnaryOperator::LogicalNot, Val::Bool(b)) => Some(Val::Bool(!b)),
                // `typeof` of a literal-bound value: the kind string (#12380).
                (UnaryOperator::Typeof, Val::Num(_)) => Some(Val::Str("number".to_string())),
                (UnaryOperator::Typeof, Val::Str(_)) => Some(Val::Str("string".to_string())),
                (UnaryOperator::Typeof, Val::Bool(_)) => Some(Val::Str("boolean".to_string())),
                _ => None,
            }
        }
        Expression::BinaryExpression(binary) => {
            let left = evaluate(&binary.left, env, next)?;
            let right = evaluate(&binary.right, env, next)?;
            binary_value(binary.operator, left, right)
        }
        Expression::LogicalExpression(logical) => {
            let Val::Bool(left) = evaluate(&logical.left, env, next)? else {
                return None;
            };
            match logical.operator {
                LogicalOperator::And if !left => Some(Val::Bool(false)),
                LogicalOperator::Or if left => Some(Val::Bool(true)),
                LogicalOperator::And | LogicalOperator::Or => {
                    match evaluate(&logical.right, env, next)? {
                        Val::Bool(right) => Some(Val::Bool(right)),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        Expression::ConditionalExpression(conditional) => {
            let Val::Bool(test) = evaluate(&conditional.test, env, next)? else {
                return None;
            };
            // Lazy: only the selected arm needs to be supported.
            if test {
                evaluate(&conditional.consequent, env, next)
            } else {
                evaluate(&conditional.alternate, env, next)
            }
        }
        Expression::ArrayExpression(array) => array_methods::array_literal(array, env, next),
        Expression::CallExpression(call) => math_call(call, env, next)
            .or_else(|| conversion_call(call, env, next))
            .or_else(|| string_methods::string_method_call(call, env, next))
            .or_else(|| array_methods::array_method_call(call, env, next)),
        _ => None,
    }
}

/// #21930. The old body returns `before`. Only an entering call returns
/// `after` on the new side. Evaluate the condition itself, including operand
/// order and strictness, in the same environment as both numeric returns.
pub(super) fn guarded_results(
    test: &Expression<'_>,
    before: &Expression<'_>,
    after: &Expression<'_>,
    parameters: &[&str],
    inputs: &[u64],
) -> Option<(f64, f64)> {
    if parameters.len() != inputs.len() {
        return None;
    }
    let env = parameters
        .iter()
        .zip(inputs)
        .map(|(name, bits)| ((*name).to_owned(), Val::Num(f64::from_bits(*bits))))
        .collect();
    let Val::Num(old) = evaluate(before, &env, 0)? else {
        return None;
    };
    match evaluate(test, &env, 0)? {
        Val::Bool(false) => Some((old, old)),
        Val::Bool(true) => match evaluate(after, &env, 0)? {
            Val::Num(new) => Some((old, new)),
            _ => None,
        },
        _ => None,
    }
}

/// The direct option reader calls this only on a literal or a binary
/// expression over literals. JavaScript string concatenation here also
/// handles `true + "suffix"` without widening the general evaluator.
pub(super) fn option_fallback_value(
    expr: &Expression<'_>,
) -> Option<spread_override_guard::LiteralValue> {
    use spread_override_guard::LiteralValue;
    let env = Env::new();
    if let Expression::BinaryExpression(binary) = expr
        && binary.operator == BinaryOperator::Addition
        && (binary.left.is_string_literal() || binary.right.is_string_literal())
    {
        let left = to_text(&evaluate(&binary.left, &env, 0)?)?;
        let right = to_text(&evaluate(&binary.right, &env, 0)?)?;
        return Some(LiteralValue::Text(left + &right));
    }
    Some(match evaluate(expr, &env, 0)? {
        Val::Bool(value) => LiteralValue::Word(if value { "true" } else { "false" }),
        Val::Num(value) => LiteralValue::Number(value.to_bits()),
        Val::Str(value) => LiteralValue::Text(value),
        Val::Arr(_) => return None,
    })
}

fn finite(value: f64) -> Option<Val> {
    value.is_finite().then_some(Val::Num(value))
}

fn to_text(value: &Val) -> Option<String> {
    match value {
        Val::Str(text) => Some(text.clone()),
        Val::Bool(flag) => Some(flag.to_string()),
        Val::Num(number) if number.fract() == 0.0 && number.abs() < 1e15 => {
            Some(format!("{}", *number as i64))
        }
        Val::Num(_) | Val::Arr(_) => None,
    }
}

fn binary_value(operator: BinaryOperator, left: Val, right: Val) -> Option<Val> {
    use BinaryOperator as Op;
    match (operator, left, right) {
        (Op::Addition, Val::Num(a), Val::Num(b)) => finite(a + b),
        (Op::Addition, Val::Str(a), Val::Str(b)) => Some(Val::Str(a + &b)),
        (Op::Subtraction, Val::Num(a), Val::Num(b)) => finite(a - b),
        (Op::Multiplication, Val::Num(a), Val::Num(b)) => finite(a * b),
        (Op::Division, Val::Num(a), Val::Num(b)) => finite(a / b),
        (Op::Remainder, Val::Num(a), Val::Num(b)) => finite(a % b),
        // Two arrays compare by identity, which this evaluator does not hold.
        (Op::StrictEquality | Op::Equality, a, b) => {
            (same_type(&a, &b) && !is_array(&a)).then(|| Val::Bool(a == b))
        }
        (Op::StrictInequality | Op::Inequality, a, b) => {
            (same_type(&a, &b) && !is_array(&a)).then(|| Val::Bool(a != b))
        }
        (Op::LessThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a < b)),
        (Op::LessEqualThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a <= b)),
        (Op::GreaterThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a > b)),
        (Op::GreaterEqualThan, Val::Num(a), Val::Num(b)) => Some(Val::Bool(a >= b)),
        _ => None,
    }
}

fn same_type(a: &Val, b: &Val) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// `true` only when every use of `String` and `JSON` in the owner's file is
/// a plain `String(...)` call or `JSON.stringify(...)` call, so both names can
/// only be the built-in globals. This is an allowlist over the comment- and
/// string-masked source: a declaration, import, export, class, assignment,
/// member write, or any other mention of either name, and any reference to
/// `globalThis`, `global`, `window`, `self`, `eval`, `with` or `Function`
/// (which can rebind a global), refuses.
pub(crate) fn conversion_globals_unshadowed(source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    let bytes = masked.as_bytes();
    let word = |ch: u8| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'$');
    let mut index = 0;
    while index < bytes.len() {
        if !word(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && word(bytes[index]) {
            index += 1;
        }
        let token = &masked[start..index];
        if matches!(
            token,
            "globalThis" | "global" | "window" | "self" | "eval" | "with" | "Function"
        ) {
            return false;
        }
        if token != "String" && token != "JSON" {
            continue;
        }
        let before = masked[..start].trim_end();
        let after = masked[index..].trim_start();
        // A property read (`x.String`) is no binding of the global.
        let preceded_by_dot = before.ends_with('.');
        if preceded_by_dot {
            continue;
        }
        let previous_word = before
            .rsplit(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .next()
            .unwrap_or("");
        if matches!(
            previous_word,
            "function"
                | "class"
                | "const"
                | "let"
                | "var"
                | "import"
                | "as"
                | "type"
                | "interface"
                | "enum"
                | "namespace"
                | "declare"
                | "export"
                | "typeof"
        ) {
            return false;
        }
        let plain_use = if token == "String" {
            after.starts_with('(')
        } else {
            after
                .strip_prefix('.')
                .map(str::trim_start)
                .and_then(|rest| rest.strip_prefix("stringify"))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        };
        if !plain_use {
            return false;
        }
    }
    true
}

/// `String(<primitive>)` and `JSON.stringify(<primitive>)` of a literal-bound
/// number, boolean or string (#12296): the two conversions agree on every
/// number and boolean and differ on a string (`JSON.stringify` quotes it), so
/// a `typeof` branch whose arms are these calls can be shown to converge for
/// the asserted input. A shadowing parameter named `String` or `JSON`, any
/// other argument count, or a value the conversion cannot print exactly is
/// unsupported.
fn conversion_call(
    call: &oxc_ast::ast::CallExpression<'_>,
    env: &Env,
    depth: usize,
) -> Option<Val> {
    let shadowed = |name: &str| env.iter().any(|(bound, _)| bound == name);
    let [argument] = call.arguments.as_slice() else {
        return None;
    };
    let value = evaluate(argument.as_expression()?, env, depth)?;
    match &call.callee {
        Expression::Identifier(callee) if callee.name == "String" && !shadowed("String") => {
            to_text(&value).map(Val::Str)
        }
        Expression::StaticMemberExpression(member)
            if member.property.name == "stringify"
                && matches!(&member.object, Expression::Identifier(object)
                    if object.name == "JSON")
                && !shadowed("JSON") =>
        {
            match value {
                Val::Str(text) => json_quote(&text).map(Val::Str),
                other => to_text(&other).map(Val::Str),
            }
        }
        _ => None,
    }
}

/// The JSON text of a string with no character that needs more than the two
/// plain escapes; anything else is unsupported rather than guessed.
fn json_quote(text: &str) -> Option<String> {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ch if ch.is_control() || !ch.is_ascii() => return None,
            ch => out.push(ch),
        }
    }
    out.push('"');
    Some(out)
}

/// `Math.min` puts `-0` below `0`; `f64::min` may return either.
fn smaller(left: f64, right: f64) -> f64 {
    match left.total_cmp(&right) {
        std::cmp::Ordering::Greater => right,
        _ => left,
    }
}

/// `Math.max` puts `0` above `-0`.
fn larger(left: f64, right: f64) -> f64 {
    match left.total_cmp(&right) {
        std::cmp::Ordering::Less => right,
        _ => left,
    }
}

fn math_call(call: &oxc_ast::ast::CallExpression<'_>, env: &Env, depth: usize) -> Option<Val> {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::Identifier(object) = &member.object else {
        return None;
    };
    // A parameter named `Math` would shadow the global.
    if object.name != "Math" || env.iter().any(|(name, _)| name == "Math") {
        return None;
    }
    let mut numbers = Vec::new();
    for argument in &call.arguments {
        match evaluate(argument.as_expression()?, env, depth)? {
            Val::Num(number) => numbers.push(number),
            _ => return None,
        }
    }
    match (member.property.name.as_str(), numbers.as_slice()) {
        ("min", [first, rest @ ..]) => finite(rest.iter().fold(*first, |acc, n| smaller(acc, *n))),
        ("max", [first, rest @ ..]) => finite(rest.iter().fold(*first, |acc, n| larger(acc, *n))),
        ("abs", [n]) => finite(n.abs()),
        ("floor", [n]) => finite(n.floor()),
        ("ceil", [n]) => finite(n.ceil()),
        ("trunc", [n]) => finite(n.trunc()),
        _ => None,
    }
}

mod array_methods;
mod string_methods;
#[cfg(test)]
mod tests;
