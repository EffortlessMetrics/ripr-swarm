//! RIPR-SPEC-0027: a strictness flip whose guarded branch returns one of the
//! compared operands names no discriminator a test can be asked for (#17779).
//!
//! `if (value < lo) return lo;` becoming `if (value <= lo) return lo;` adds
//! only the input `value == lo` to the guarded branch, and there the branch
//! returns `lo`, which is `value`. Whether the fall-through path returns
//! something else at that input is not modelled, so the `value == lo` check
//! may be one no test can tell apart. The boundary is then not a safe repair
//! target: the finding keeps its class and stays advisory, without a missing
//! discriminator that would complete a repair packet.

/// The single comparison of a changed guard: `left op right`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Guard<'a> {
    left: &'a str,
    operator: &'a str,
    right: &'a str,
    returned: &'a str,
}

fn simple_operand(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|ch| {
            crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$' | '.' | '-' | '\'' | '"')
        })
}

/// `left op right` with exactly one ordering operator and no other operator.
fn comparison(condition: &str) -> Option<(&str, &str, &str)> {
    if condition.contains(['!', '&', '|', '?', '(', ')', '+', '*', '/', '%', ',', '`'])
        || condition.contains("==")
    {
        return None;
    }
    let mut found = None;
    for (index, ch) in condition.char_indices() {
        if ch != '<' && ch != '>' {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let operator = if condition.get(index + 1..)?.starts_with('=') {
            condition.get(index..index + 2)?
        } else {
            condition.get(index..=index)?
        };
        found = Some((index, operator));
    }
    let (index, operator) = found?;
    let left = condition.get(..index)?.trim();
    let right = condition.get(index + operator.len()..)?.trim();
    (simple_operand(left) && simple_operand(right)).then_some((left, operator, right))
}

/// `if (left op right) return x;` or `if (left op right) { return x; }`.
fn if_return_guard(line: &str) -> Option<Guard<'_>> {
    let rest = line
        .trim()
        .strip_prefix("if")?
        .trim_start()
        .strip_prefix('(')?;
    let close = rest.find(')')?;
    let (left, operator, right) = comparison(rest.get(..close)?)?;
    let mut body = rest.get(close + 1..)?.trim();
    if let Some(block) = body.strip_prefix('{') {
        body = block.trim().strip_suffix('}')?.trim();
    }
    let returned = body
        .strip_prefix("return ")?
        .trim()
        .trim_end_matches(';')
        .trim();
    simple_operand(returned).then_some(Guard {
        left,
        operator,
        right,
        returned,
    })
}

/// `return left op right ? x : y;` where `x` is the guarded result.
fn ternary_return_guard(line: &str) -> Option<Guard<'_>> {
    let rest = line.trim().strip_prefix("return ")?;
    let (condition, arms) = rest.split_once('?')?;
    let (left, operator, right) = comparison(condition)?;
    let (returned, _) = arms.split_once(':')?;
    let returned = returned.trim();
    simple_operand(returned).then_some(Guard {
        left,
        operator,
        right,
        returned,
    })
}

fn guard(line: &str) -> Option<Guard<'_>> {
    if_return_guard(line).or_else(|| ternary_return_guard(line))
}

fn strictness_flip(old: &str, new: &str) -> bool {
    matches!(
        (old, new),
        ("<", "<=") | ("<=", "<") | (">", ">=") | (">=", ">")
    )
}

/// When the edit only flips the strictness of a guard whose branch returns
/// one of the compared operands, the operand it returns.
///
/// The changed input is `left == right`, where the guarded branch's result
/// equals both operands, so the two versions may agree on every input.
pub(crate) fn ts_boundary_arm_returns_compared_operand(
    old_line: &str,
    new_line: &str,
) -> Option<String> {
    let old = guard(old_line)?;
    let new = guard(new_line)?;
    let same_shape = old.left == new.left && old.right == new.right && old.returned == new.returned;
    (same_shape
        && strictness_flip(old.operator, new.operator)
        && (new.returned == new.left || new.returned == new.right))
        .then(|| new.returned.to_string())
}

/// The `missing` line for [`ts_boundary_arm_returns_compared_operand`].
pub(crate) fn ts_boundary_arm_returns_operand_missing(
    returned: &str,
    left: &str,
    right: &str,
) -> String {
    format!(
        "The changed comparison only moves the input `{left} == {right}` into the guarded branch, and that branch returns `{returned}`, which equals both sides there. RIPR cannot tell whether any input gives a different result after this edit, so it does not suggest a boundary assertion. Check by hand whether the code after the guard returns something other than `{returned}` when `{left} == {right}`."
    )
}
