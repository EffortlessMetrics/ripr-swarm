//! #20152 case 1: a `for...of` body that only scales the loop variable
//! into an accumulator (`t += x * 2` becoming `t += x * 3`) changes the
//! returned total only when the tested elements do not sum to zero.
//! `sum([0])` runs the body, but `0 * 2 === 0 * 3`, so an exact assertion
//! on the result passes on both versions. An `exposed` ladder result for
//! this shape keeps its credit only when an observed owner call passes an
//! array literal whose old and new totals differ; otherwise it reads
//! `weakly_exposed`. Anything this reader cannot model (a non-literal
//! argument, a non-numeric element, another write to the accumulator, an
//! early return, a second loop statement) keeps the verdict.

use super::*;

/// The scaled-accumulator shape the changed line sits in.
pub(crate) struct LoopScale {
    /// The accumulator the loop adds into and the owner returns.
    pub(crate) accumulator: String,
    /// The loop variable the edit scales (`x`).
    pub(crate) variable: String,
    /// The owner parameter the loop iterates (`xs`).
    pub(crate) iterable: String,
    /// That parameter's position in the owner's parameter list.
    pub(crate) param_index: usize,
    /// The factor as written on the old line (`x * 2`).
    pub(crate) old_factor: String,
    /// The factor as written on the new line (`x * 3`).
    pub(crate) new_factor: String,
    old_value: f64,
    new_value: f64,
}

impl LoopScale {
    /// The old and new returned totals for one call's arguments, or
    /// `None` when the iterated argument is not a numeric array literal.
    pub(crate) fn totals(&self, arguments: &[String]) -> Option<(f64, f64)> {
        let argument = arguments.get(self.param_index)?.trim();
        let inner = argument.strip_prefix('[')?.strip_suffix(']')?.trim();
        if inner.is_empty() {
            return Some((0.0, 0.0));
        }
        // One trailing comma (`[0, ]`) lists no extra element; a hole
        // (`[1, , 2]`) still fails the numeric parse below.
        let inner = inner.strip_suffix(',').unwrap_or(inner).trim();
        let mut old_total = 0.0f64;
        let mut new_total = 0.0f64;
        for element in inner.split(',') {
            let value: f64 = element.trim().parse().ok()?;
            if !value.is_finite() {
                return None;
            }
            old_total += value * self.old_value;
            new_total += value * self.new_value;
        }
        Some((old_total, new_total))
    }
}

/// One `IDENT * NUM` or `NUM * IDENT` operand: the variable and the
/// factor as written, with its value.
fn scaled_operand(text: &str) -> Option<(String, String, f64)> {
    let mut parts = text.split('*');
    let left = parts.next()?.trim();
    let right = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let is_ident = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
            && !part.chars().next().is_some_and(|c| c.is_ascii_digit())
    };
    let (variable, factor) = if is_ident(left) {
        (left, right)
    } else if is_ident(right) {
        (right, left)
    } else {
        return None;
    };
    let value: f64 = factor.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some((variable.to_string(), factor.to_string(), value))
}

/// `ACC += OPERAND;` as (accumulator, variable, factor text, factor value).
fn scale_line(text: &str) -> Option<(String, String, String, f64)> {
    let text = text.trim().strip_suffix(';').unwrap_or(text.trim()).trim();
    let (accumulator, rhs) = text.split_once("+=")?;
    let accumulator = accumulator.trim();
    if accumulator.is_empty()
        || !accumulator
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
    {
        return None;
    }
    let (variable, factor, value) = scaled_operand(rhs.trim())?;
    Some((accumulator.to_string(), variable, factor, value))
}

fn is_word_char(c: char) -> bool {
    crate::analysis::is_name_letter(c) || matches!(c, '_' | '$')
}

fn word_count(text: &str, word: &str) -> usize {
    text.match_indices(word)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_word_char)
                && !text[at + word.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word_char)
        })
        .count()
}

/// The `for (const x of xs) {` header line: (loop variable, iterable).
fn for_of_header(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    let rest = text.strip_prefix("for")?.trim_start();
    if rest.chars().next().is_some_and(is_word_char) {
        return None;
    }
    let inner = rest.trim_start().strip_prefix('(')?;
    let close = inner.find(')')?;
    let header = &inner[..close];
    let (binding, iterable) = header.split_once(" of ")?;
    let mut words = binding.split_whitespace();
    let variable = match (words.next(), words.next(), words.next()) {
        (Some("const" | "let" | "var"), Some(name), None) => name,
        (Some(name), None, None) => name,
        _ => return None,
    };
    let iterable = iterable.trim();
    if variable.is_empty()
        || iterable.is_empty()
        || !variable.chars().all(is_word_char)
        || !iterable.chars().all(is_word_char)
    {
        return None;
    }
    // The loop body must open on the header line. Slice `inner`, which
    // `close` indexes, not `text`: the bases differ, and a non-ASCII
    // identifier would make a `text` slice land off a char boundary.
    inner[close..]
        .contains('{')
        .then(|| (variable.to_string(), iterable.to_string()))
}

/// The scaled shape at the changed line, or `None` when the owner does
/// not match the narrow accumulator form this reader models.
pub(crate) fn loop_scale_change(
    owner_source: &str,
    start_line: usize,
    line: usize,
    old_line: &str,
    new_line: &str,
    params: &[String],
) -> Option<LoopScale> {
    let (old_acc, old_var, old_factor, old_value) = scale_line(old_line)?;
    let (new_acc, new_var, new_factor, new_value) = scale_line(new_line)?;
    // Bit equality: both factors are written decimal literals, and a
    // respelled same value (`2` vs `2.0`) is not a scale change.
    if old_acc != new_acc || old_var != new_var || old_value.to_bits() == new_value.to_bits() {
        return None;
    }
    let masked = ts_mask_literals_and_comments(owner_source);
    let lines: Vec<&str> = masked.lines().collect();
    let changed = line.checked_sub(start_line)?;
    if lines.get(changed).map(|text| text.trim()) != Some(new_line.trim()) {
        return None;
    }
    // The loop header is the nearest `for...of` above the changed line,
    // with no other loop or return in between.
    let mut header_at = None;
    for at in (0..changed).rev() {
        let text = lines[at].trim();
        if text.starts_with("return") || text.contains(" while ") || text.starts_with("while") {
            return None;
        }
        if let Some(found) = for_of_header(lines[at]) {
            header_at = Some((at, found));
            break;
        }
        if text.starts_with("for") {
            return None;
        }
    }
    let (header_line, (variable, iterable)) = header_at?;
    if variable != old_var {
        return None;
    }
    let param_index = params.iter().position(|name| *name == iterable)?;
    // Brace depth from the header's opening brace: the changed line must
    // sit inside the loop, and the body holds no other statement.
    let mut depth = 0isize;
    let mut loop_end = None;
    for (at, text) in lines.iter().enumerate().skip(header_line) {
        if at > header_line && at != changed {
            let inner = text.trim().trim_matches(['{', '}', ';']);
            if !inner.is_empty() {
                return None;
            }
        }
        for c in text.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
        }
        if at >= changed && depth == 0 {
            loop_end = Some(at);
            break;
        }
        if depth < 0 {
            return None;
        }
    }
    let loop_end = loop_end?;
    if depth != 0 {
        return None;
    }
    let body = &masked;
    // The accumulator is written exactly twice (its `= 0` initializer and
    // the changed `+=`) and read once, by the return after the loop. The
    // iterable is named only by the signature and the loop header, and
    // the loop variable only by the header and the changed line, so no
    // other statement can rewrite what the loop sums. Any other mention
    // (a second update, a read inside the loop, a `break`) is outside
    // this reader.
    if word_count(body, &old_acc) != 3
        || word_count(body, "return") != 1
        || word_count(body, &iterable) != 2
        || word_count(body, &variable) != 2
    {
        return None;
    }
    let init_forms = [
        format!("let {old_acc} = 0;"),
        format!("var {old_acc} = 0;"),
        format!("let {old_acc} = 0"),
        format!("var {old_acc} = 0"),
    ];
    if lines[..header_line]
        .iter()
        .filter(|text| init_forms.iter().any(|form| text.trim() == form))
        .count()
        != 1
    {
        return None;
    }
    let returns_acc = lines[loop_end..].iter().any(|text| {
        text.trim() == format!("return {old_acc};") || text.trim() == format!("return {old_acc}")
    });
    if !returns_acc || body.contains("break") || body.contains("continue") {
        return None;
    }
    Some(LoopScale {
        accumulator: old_acc,
        variable,
        iterable,
        param_index,
        old_factor,
        new_factor,
        old_value,
        new_value,
    })
}
