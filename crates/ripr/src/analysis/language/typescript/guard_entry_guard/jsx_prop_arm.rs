//! A changed arm of a JSX ternary over a destructured prop that no related
//! render selects (#18263, RIPR-SPEC-0243).
//!
//! `({ loading }) => <button>{loading ? 'wait' : 'go'}</button>` runs its
//! consequent only when the rendered element's `loading` prop is truthy. A
//! test that renders `<Btn />` leaves `loading` `undefined`, so the changed
//! `'wait'` never runs and an exact assertion on `'go'` passes on both
//! versions. This is the JSX counterpart of the #8569 `if`-arm rule: a JSX
//! element `<Owner a={lit} />` is read as a call whose single props object
//! holds the literal attributes, and an absent attribute is `undefined`.
//!
//! The reading only withdraws credit, and only on proof. It needs:
//! - the changed line to differ from its old text only inside one arm of one
//!   top-level `{ cond ? a : b }` expression whose condition is unchanged and
//!   is a bare destructured prop `p` or `!p`;
//! - the owner to take exactly one destructured props parameter that binds
//!   `p` by its own name, with no default (`{ p = true }`), rename
//!   (`{ p: q }`) or whole-parameter default, and to name `p` nowhere else
//!   after its parameter list, so nothing rebinds, shadows or reassigns it;
//! - every element of the owner a test renders to set `p` by a readable
//!   literal (`p`, `p="x"`, `p={false}`, absent) with no spread attribute.
//!
//! Anything else is `None`, which keeps the existing verdict. Which tests
//! render the owner, and whether their files can feed it props by another
//! route, is the classifier's glue.

use super::super::ts_mask_literals_and_comments_for_source_type;
use super::{
    Lit, header_prefix_is_binding, is_identifier_char, parameter_part_ranges, parse_literal,
};
use oxc_span::SourceType;

/// The changed arm of a JSX ternary and the prop that selects it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PropArm {
    /// The destructured prop the condition reads.
    pub(crate) prop: String,
    /// The condition is `!prop`.
    negated: bool,
    /// `true` when the changed arm runs while the condition holds.
    arm_runs_when: bool,
}

impl PropArm {
    /// The condition as a reader would write the changed arm's guard.
    pub(crate) fn display(&self) -> String {
        let condition = if self.negated {
            format!("!{}", self.prop)
        } else {
            self.prop.clone()
        };
        if self.arm_runs_when {
            condition
        } else {
            format!("!({condition})")
        }
    }

    /// Whether a render whose `prop` holds `value` provably leaves the
    /// changed arm untaken.
    fn excluded_by(&self, value: &Lit) -> bool {
        let holds = value.truthy() != self.negated;
        holds != self.arm_runs_when
    }
}

/// The JSX source type of `path`'s extension; only `.tsx` and `.jsx` files
/// hold JSX.
pub(crate) fn jsx_source_type(path: &std::path::Path) -> Option<SourceType> {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("tsx") => Some(SourceType::tsx()),
        Some("jsx") => Some(SourceType::jsx()),
        _ => None,
    }
}

/// The `PropArm` of a one-arm edit to a JSX ternary over a destructured prop,
/// read from the owner's source and the changed line's new and old text.
pub(crate) fn changed_prop_arm(
    owner_source: &str,
    line_text: &str,
    old_line_text: &str,
    source_type: SourceType,
) -> Option<PropArm> {
    if !line_sits_in_owner_jsx(owner_source, line_text, source_type) {
        return None;
    }
    let new = Line::read(line_text, source_type)?;
    let old = Line::read(old_line_text, source_type)?;
    if new.outside != old.outside || new.containers.len() != old.containers.len() {
        return None;
    }
    let mut changed = new
        .containers
        .iter()
        .zip(&old.containers)
        .filter(|(new, old)| normalize(new) != normalize(old));
    let (new_inner, old_inner) = changed.next()?;
    if changed.next().is_some() {
        return None;
    }
    let new_parts = conditional_parts(new_inner, source_type)?;
    let old_parts = conditional_parts(old_inner, source_type)?;
    if normalize(new_parts.0) != normalize(old_parts.0) {
        return None;
    }
    let arm_runs_when = match (
        normalize(new_parts.1) != normalize(old_parts.1),
        normalize(new_parts.2) != normalize(old_parts.2),
    ) {
        (true, false) => true,
        (false, true) => false,
        _ => return None,
    };
    let condition = new_parts.0.trim();
    let (negated, prop) = match condition.strip_prefix('!') {
        Some(rest) => (true, rest.trim()),
        None => (false, condition),
    };
    // `children` comes from the element body (`<Owner>text</Owner>`), not
    // from an attribute, so an absent attribute does not make it undefined.
    // React keeps `key` and `ref` off the props it passes (Devin on #18310),
    // so their attributes say nothing about the prop the component reads.
    if matches!(prop, "children" | "key" | "ref")
        || !is_plain_identifier(prop)
        || !owner_binds_prop_plainly(owner_source, prop, source_type)
    {
        return None;
    }
    Some(PropArm {
        prop: prop.to_string(),
        negated,
        arm_runs_when,
    })
}

/// Whether the changed line occurs once in the owner and its expression
/// containers are code there: a line inside a template literal
/// (`` `<b>{loading ? 'a' : 'b'}</b>` ``) reads the same on its own but its
/// braces are text in the owner (CodeRabbit on #18310).
fn line_sits_in_owner_jsx(owner_source: &str, line_text: &str, source_type: SourceType) -> bool {
    let line = line_text.trim();
    if line.is_empty() {
        return false;
    }
    let mut found = owner_source.match_indices(line).map(|(at, _)| at);
    let (Some(at), None) = (found.next(), found.next()) else {
        return false;
    };
    let owner_masked = ts_mask_literals_and_comments_for_source_type(owner_source, source_type);
    let line_masked = ts_mask_literals_and_comments_for_source_type(line, source_type);
    if owner_masked.len() != owner_source.len() || line_masked.len() != line.len() {
        return false;
    }
    let Some(in_owner) = owner_masked.get(at..at + line.len()) else {
        return false;
    };
    line_masked
        .char_indices()
        .filter(|(_, c)| matches!(c, '{' | '}'))
        .all(|(offset, c)| {
            in_owner
                .get(offset..)
                .is_some_and(|rest| rest.starts_with(c))
        })
}

/// A line split into its top-level `{ ... }` contents and the text outside
/// them.
struct Line {
    outside: Vec<String>,
    containers: Vec<String>,
}

impl Line {
    fn read(text: &str, source_type: SourceType) -> Option<Line> {
        // JSX text keeps its spaces (`<b>a b</b>` renders them), so text
        // outside the containers is compared as written, past the indent.
        let text = text.trim();
        let masked = ts_mask_literals_and_comments_for_source_type(text, source_type);
        if masked.len() != text.len() {
            return None;
        }
        let mut outside = Vec::new();
        let mut containers = Vec::new();
        let (mut depth, mut last) = (0usize, 0usize);
        for (at, c) in masked.char_indices() {
            match c {
                '{' => {
                    if depth == 0 {
                        outside.push(text.get(last..at)?.to_string());
                        last = at + 1;
                    }
                    depth += 1;
                }
                '}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        containers.push(text.get(last..at)?.to_string());
                        last = at + 1;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 {
            return None;
        }
        outside.push(text.get(last..)?.to_string());
        Some(Line {
            outside,
            containers,
        })
    }
}

/// `cond ? a : b` split into its three parts, or `None` for anything with a
/// nested or second top-level conditional, `?.`, `??`, or no `:`.
fn conditional_parts(text: &str, source_type: SourceType) -> Option<(&str, &str, &str)> {
    let masked = ts_mask_literals_and_comments_for_source_type(text, source_type);
    if masked.len() != text.len() {
        return None;
    }
    let (mut depth, mut question, mut colon) = (0usize, None, None);
    for (at, c) in masked.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            '?' if depth == 0 => {
                let next = masked.get(at + 1..)?.chars().next();
                if matches!(next, Some('?' | '.')) || masked[..at].ends_with('?') {
                    return None;
                }
                if question.is_some() {
                    return None;
                }
                question = Some(at);
            }
            ':' if depth == 0 => {
                if question.is_none() || colon.is_some() {
                    return None;
                }
                colon = Some(at);
            }
            _ => {}
        }
    }
    let (question, colon) = (question?, colon?);
    Some((
        text.get(..question)?,
        text.get(question + 1..colon)?,
        text.get(colon + 1..)?,
    ))
}

/// Whether the owner takes exactly one destructured props parameter that
/// binds `prop` by its own name with no default, and names `prop` exactly
/// once after its parameter list (the condition itself).
fn owner_binds_prop_plainly(owner_source: &str, prop: &str, source_type: SourceType) -> bool {
    let masked = ts_mask_literals_and_comments_for_source_type(owner_source, source_type);
    if masked.len() != owner_source.len() {
        return false;
    }
    let Some(open) = masked.find('(') else {
        return false;
    };
    if !header_prefix_is_binding(&masked[..open]) {
        return false;
    }
    let Some(ranges) = parameter_part_ranges(&masked, open) else {
        return false;
    };
    let [(start, end)] = ranges.parts.as_slice() else {
        return false;
    };
    let part = &masked[*start..*end];
    let leading = part.len() - part.trim_start().len();
    let part = part.trim();
    if !part.starts_with('{') {
        return false;
    }
    let mut depth = 0usize;
    let mut close = None;
    for (at, c) in part.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return false;
    };
    // After the pattern only a type annotation may follow: a whole-parameter
    // default (`= {}` or `= { loading: true }`) is refused.
    let after = &part[close + 1..];
    if after
        .match_indices('=')
        .any(|(at, _)| !after[at + 1..].starts_with('>'))
    {
        return false;
    }
    let pattern_start = *start + leading + 1;
    // The masked pattern, so a comma inside a default's string
    // (`{ caption = 'x, loading' }`) splits nothing (CodeRabbit on #18310).
    let Some(pattern) = masked.get(pattern_start..*start + leading + close) else {
        return false;
    };
    let mut binds = 0usize;
    for item in split_items(pattern) {
        let item = item.trim();
        if item == prop {
            binds += 1;
        } else if word_count(item, prop) > 0 {
            // A rename, default or nested pattern naming the prop.
            return false;
        }
    }
    binds == 1 && word_count(&masked[ranges.close + 1..], prop) == 1
}

/// Top-level comma-separated items of a destructuring pattern.
fn split_items(pattern: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (at, c) in pattern.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                items.push(&pattern[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    items.push(&pattern[start..]);
    items
}

/// The opening tags of every element of one of `names` in the test text,
/// when each provably leaves `arm` untaken; `None` when any reference cannot
/// be read or any element may select the changed arm.
pub(crate) fn renders_leaving_arm_untaken(
    body: &str,
    names: &[&str],
    arm: &PropArm,
    source_type: SourceType,
) -> Option<Vec<String>> {
    let renders = rendered_prop_values(body, names, &arm.prop, source_type)?;
    renders
        .into_iter()
        .map(|(text, value)| arm.excluded_by(&value).then_some(text))
        .collect()
}

/// Every element of one of `names` in the test text, each read as the value
/// it gives `prop`, or `None` when any reference to a name is not a JSX
/// element tag or an element's `prop` cannot be read. Closing tags
/// (`</Owner>`) are skipped; the element's text is returned for the
/// observed-inputs line.
fn rendered_prop_values(
    body: &str,
    names: &[&str],
    prop: &str,
    source_type: SourceType,
) -> Option<Vec<(String, Lit)>> {
    let masked = ts_mask_literals_and_comments_for_source_type(body, source_type);
    if masked.len() != body.len() {
        return None;
    }
    // A prop can be injected without naming the owner (`cloneElement`), and a
    // loaded module can render it with props this scan does not see.
    if [
        "cloneElement",
        "createElement",
        "React",
        "require",
        "import",
    ]
    .iter()
    .any(|word| word_count(&masked, word) > 0)
    {
        return None;
    }
    // An element read as a value (`(<Owner />).type`, `el['type']`) can
    // render the owner under another tag this scan does not follow
    // (CodeRabbit on #18310), and so can calling that type
    // (`(<Owner />).type({ p: true })`). Only a user-event call
    // (`userEvent.type(...)`, `user.type(...)` with `user = userEvent.setup()`)
    // is read.
    if word_positions(&masked, "type")
        .into_iter()
        .any(|at| !is_user_event_type_call(&masked, at))
        || ["'type'", "\"type\"", "`type`"]
            .iter()
            .any(|quoted| body.contains(quoted))
    {
        return None;
    }
    let mut renders = Vec::new();
    for name in names {
        for at in word_positions(&masked, name) {
            // The JSX mask blanks tag punctuation and keeps the tag name, so
            // a `<` the source holds where the mask has a blank opens a tag;
            // a `<` the mask kept is a comparison.
            let before = body.get(..at)?;
            let blanked = |len: usize| {
                masked
                    .get(at.saturating_sub(len)..at)
                    .is_some_and(|text| text.trim().is_empty())
            };
            if before.ends_with("</") && blanked(2) {
                continue;
            }
            if !(before.ends_with('<') && blanked(1)) {
                return None;
            }
            let attributes_start = at + name.len();
            if !body
                .get(attributes_start..)?
                .starts_with(|c: char| c.is_whitespace() || c == '/' || c == '>')
            {
                return None;
            }
            let (value, end) = element_prop_value(body, &masked, attributes_start, prop)?;
            let text: String = body
                .get(at - 1..end)?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            renders.push((text, value));
        }
    }
    Some(renders)
}

/// Whether the `type` at `at` in `masked` is a user-event call:
/// `userEvent.type(` or `r.type(` where the text's only binding of `r` is
/// `r = userEvent.setup(`, and `userEvent` itself is never assigned.
fn is_user_event_type_call(masked: &str, at: usize) -> bool {
    let is_call = masked
        .get(at + "type".len()..)
        .is_some_and(|rest| rest.trim_start().starts_with('('));
    let Some(before) = masked.get(..at).and_then(|text| text.strip_suffix('.')) else {
        return false;
    };
    let receiver_start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_identifier_char(*c))
        .last()
        .map_or(before.len(), |(index, _)| index);
    let receiver = &before[receiver_start..];
    if !is_call || receiver.is_empty() || assigned(masked, "userEvent") > 0 {
        return false;
    }
    if before[..receiver_start].ends_with('.') {
        return false;
    }
    receiver == "userEvent"
        || (assigned(masked, receiver) == 1
            && word_positions(masked, receiver)
                .into_iter()
                .any(|position| {
                    masked
                        .get(position + receiver.len()..)
                        .and_then(|rest| rest.trim_start().strip_prefix('='))
                        .is_some_and(|rest| rest.trim_start().starts_with("userEvent.setup("))
                }))
}

/// How many times `name` is the target of a plain `=` assignment or a
/// declaration in `masked`.
fn assigned(masked: &str, name: &str) -> usize {
    word_positions(masked, name)
        .into_iter()
        .filter(|position| {
            let after = masked
                .get(position + name.len()..)
                .unwrap_or("")
                .trim_start();
            let before = masked.get(..*position).unwrap_or("").trim_end();
            (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
                || ["const", "let", "var", "function", "class"]
                    .iter()
                    .any(|keyword| {
                        before.ends_with(keyword)
                            && !before[..before.len() - keyword.len()]
                                .chars()
                                .next_back()
                                .is_some_and(is_identifier_char)
                    })
        })
        .count()
}

/// The value an element whose attributes start at `start` gives `prop`, and
/// the byte just after the element's opening tag. `None` for a spread
/// attribute, a repeated `prop`, a non-literal value or an unterminated tag.
/// Attribute names and string values are read from `body`, since the JSX
/// mask blanks them (a JSX string has no escapes, so its first matching
/// quote closes it); a braced value is matched on `masked`, where string
/// and comment text cannot hold a brace.
fn element_prop_value(body: &str, masked: &str, start: usize, prop: &str) -> Option<(Lit, usize)> {
    let bytes = body.as_bytes();
    let mut at = start;
    let mut value: Option<Lit> = None;
    loop {
        while at < bytes.len() && (bytes[at] as char).is_whitespace() {
            at += 1;
        }
        let rest = body.get(at..)?;
        if rest.starts_with("/>") {
            return Some((value.unwrap_or(Lit::Undef), at + 2));
        }
        if rest.starts_with('>') {
            return Some((value.unwrap_or(Lit::Undef), at + 1));
        }
        // `{...props}` or any other braced attribute.
        if rest.starts_with('{') {
            return None;
        }
        let name_len = rest
            .find(|c: char| !(is_identifier_char(c) || c == '-' || c == ':'))
            .unwrap_or(rest.len());
        if name_len == 0 {
            return None;
        }
        let name = &rest[..name_len];
        at += name_len;
        while at < bytes.len() && (bytes[at] as char).is_whitespace() {
            at += 1;
        }
        let attribute = if body.get(at..)?.starts_with('=') {
            at += 1;
            while at < bytes.len() && (bytes[at] as char).is_whitespace() {
                at += 1;
            }
            let open = *bytes.get(at)?;
            let close = match open {
                b'"' | b'\'' => at + 1 + body.get(at + 1..)?.find(open as char)?,
                b'{' => {
                    let mut depth = 0usize;
                    let mut found = None;
                    for (offset, c) in masked.get(at..)?.char_indices() {
                        match c {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    found = Some(at + offset);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    found?
                }
                _ => return None,
            };
            let text = body.get(at..=close)?;
            at = close + 1;
            if open == b'{' {
                parse_literal(&text[1..text.len() - 1])
            } else {
                parse_literal(text)
            }
        } else {
            Some(Lit::Bool(true))
        };
        if name == prop {
            if value.is_some() {
                return None;
            }
            value = Some(attribute?);
        }
    }
}

/// The text compared between old and new: exact apart from outer trivia.
/// Dropping inner whitespace would also drop JSX text spaces
/// (`<span>Go now</span>` vs `<span>Gonow</span>` render differently), so a
/// visible edit to the arm a test renders could read as unchanged (Devin on
/// #18310); any inner difference counts as a change, which only withholds.
fn normalize(text: &str) -> String {
    text.trim().to_string()
}

fn is_plain_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'))
        && text.chars().all(is_identifier_char)
}

/// Byte positions of word-bounded occurrences of `word` in `text`.
fn word_positions(text: &str, word: &str) -> Vec<usize> {
    if word.is_empty() {
        return Vec::new();
    }
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(|at| {
            !text[..*at]
                .chars()
                .next_back()
                .is_some_and(is_identifier_char)
                && !text[at + word.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_identifier_char)
        })
        .collect()
}

fn word_count(text: &str, word: &str) -> usize {
    word_positions(text, word).len()
}

#[cfg(test)]
mod tests;
