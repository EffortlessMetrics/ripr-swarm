//! #20422: more spellings of one comparison of two collections.
//!
//! `assert_eq!(c.items, make_bag(20).items)` compares the collection the
//! changed owner wrote with one a helper built through the same owner, so both
//! sides move together and the test passes on both versions. #19582 refuses
//! the credit when both sides carry one wrapper from a fixed list. The same
//! comparison read `exposed` as `c.items.to_vec()`, `&c.items[..]`,
//! `c.items.contains(&21)` on both sides, or `format!("{got:?}")` of two locals.
//!
//! Everything here feeds that refusal only. The text it returns is never
//! credited on its own, so a reading can lower credit and never raise it.

use super::{
    OperandWrapper, assertion_comparison_operands, bound_wrapped_operand,
    has_module_qualified_call, literal_only_operand, mask_comments_and_strings,
    whole_binding_operand,
};

/// Both operands with every view of a whole collection taken off, or `None`
/// when neither carries one. A view keeps the elements and their order, so one
/// side may carry it alone. A comparison against literals is left as written:
/// it does not move with the owner, and has its own reading.
pub(super) fn strip_views<'a>(left: &'a str, right: &'a str) -> Option<(&'a str, &'a str)> {
    if literal_only_operand(left) || literal_only_operand(right) {
        return None;
    }
    let (viewed_left, viewed_right) = (without_views(left), without_views(right));
    let has_view =
        |operand: &str, viewed: &str| operand.trim().trim_start_matches('&').trim_start() != viewed;
    (has_view(left, viewed_left) || has_view(right, viewed_right))
        .then_some((viewed_left, viewed_right))
}

/// `operand` without a leading `&` and without the trailing readers that hand
/// out the whole collection.
fn without_views(operand: &str) -> &str {
    let mut operand = operand.trim();
    loop {
        let inner = [
            ".to_vec()",
            ".as_slice()",
            "[..]",
            ".iter().collect::<Vec<_>>()",
        ]
        .iter()
        .find_map(|view| operand.strip_suffix(view))
        .or_else(|| operand.strip_prefix('&'))
        .map(str::trim)
        .filter(|inner| !inner.is_empty() && !inner.ends_with('!'));
        match inner {
            Some(inner) => operand = inner,
            None => return operand,
        }
    }
}

/// `X.contains(ARGS)`, read as the wrapper with its argument text and `X`.
pub(super) fn contains_call(operand: &str) -> Option<(OperandWrapper<'_>, &str)> {
    let masked = mask_comments_and_strings(operand);
    let call = ".contains(";
    let at = masked.rfind(call)?;
    let argument = operand.get(at + call.len()..)?.strip_suffix(')')?;
    let collection = operand.get(..at)?.trim();
    // The closing parenthesis is the call's own when the argument balances.
    let mut depth = 0usize;
    for byte in masked.get(at + call.len()..operand.len() - 1)?.bytes() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0 && !collection.is_empty() && !argument.trim().is_empty())
        .then_some((OperandWrapper::Contains(argument.trim()), collection))
}

/// `"{name:?}"`, read as the format string that prints one argument the same
/// way and the local it captures.
pub(super) fn captured_format(format: &str) -> Option<(&'static str, &str)> {
    let placeholder = format.strip_prefix("\"{")?.strip_suffix("}\"")?;
    let (name, format) = match placeholder.split_once(':') {
        None => (placeholder, "\"{}\""),
        Some((name, "?")) => (name, "\"{:?}\""),
        Some((name, "#?")) => (name, "\"{:#?}\""),
        Some(_) => return None,
    };
    whole_binding_operand(name).then_some((format, name))
}

/// `unwrapped`, the equality left once the wrappers of `assertion` are off,
/// with a local that a `format!` printed replaced by the value it is bound to:
/// `let got = &c.items; let exp = make_bag(20).items;` then compares `c.items`
/// with `make_bag(20).items`. `None` when nothing is replaced. A local bound to
/// a module-qualified call (`app::make_bag(20).items`) stays a local: the
/// refusal follows a local to its value, and does not read such a call inline.
pub(super) fn formatted_locals_in_place(
    assertion: &str,
    unwrapped: &str,
    body: &str,
) -> Option<String> {
    if !assertion.contains("format!(") {
        return None;
    }
    let inlined = bound_wrapped_operand::inline_bound_operand(unwrapped, body)?;
    let [local_left, local_right] = assertion_comparison_operands(unwrapped)?;
    let [left, right] = assertion_comparison_operands(&inlined)?;
    let in_place = |local: &str, value: &str| {
        if has_module_qualified_call(value) {
            local.to_owned()
        } else {
            value.to_owned()
        }
    };
    let (left, right) = (in_place(local_left, left), in_place(local_right, right));
    let (left, right) =
        strip_views(&left, &right).unwrap_or_else(|| (without_views(&left), without_views(&right)));
    Some(format!("assert_eq!({left}, {right})"))
}
