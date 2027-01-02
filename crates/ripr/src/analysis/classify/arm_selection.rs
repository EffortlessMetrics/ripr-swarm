//! Which arm of a changed `match` a related test's owner call selects
//! (RIPR-SPEC-0229, #5432).
//!
//! A changed match arm is observed only by a test whose input reaches that
//! arm. The token rule in `reveal` confirms a qualified variant
//! (`Mode::Frozen`) wherever an assertion names it, but a glob-imported
//! variant (`LowerCase =>`), an `Option` arm (`None =>`) or an integer arm
//! (`2 =>`) has no qualified token, so the arm stays unconfirmed whichever
//! arm the test selects.
//!
//! This module reads the arm's pattern and the input a direct owner call
//! passes at the match scrutinee's position, and judges the pair:
//!
//! - `Selects`: the input's constructor or literal equals one of the arm's
//!   alternatives (or falls inside an integer range alternative), and that
//!   alternative binds its payload irrefutably; for an arm whose pattern
//!   the diff changed, the input instead moved between this arm and a
//!   later one whose results are provably unequal (literals, or variants
//!   of literals);
//! - `SelectsOther`: every alternative names a constructor, literal or
//!   integer range, and the input's differs from all of them;
//! - `Unknown`: anything else (a variable input, a wildcard or binding
//!   alternative, a guard, a const-looking name, mixed kinds).
//!
//! The scrutinee must be the owner's `self` receiver or one of its named
//! parameters, read from the enclosing `match <scrutinee> {` with no
//! intervening rebinding. Every other shape is `Unknown`, so the judgment
//! fails closed: it never names an arm that a computed value could select.

use super::super::rust_index::{FunctionSummary, TestSummary};
use super::activation::{function_parameters, signature_parameters};
use super::boundary_pairing::loan_call_literals;
use super::reveal::{
    UsePath, assertion_comparison_operands, find_fat_arrow, flattened_use_paths, lex_strings,
    matching_parenthesis, split_top_level_arguments, string_span_ranges,
};
use crate::analysis::extract::{mask_comments_and_strings, mask_with_char_literals};
use crate::analysis::facts::cfg_predicates::rust_ident_name;
use crate::analysis::syntax::HelperLoan;
use crate::domain::{Probe, ProbeFamily};

/// Opens the id of the probe a repo `match_arm` seam reads as. Only that
/// probe's column places its arm on a shared line: a diff probe's column is
/// not a pattern position, so its arm is read by line as before.
pub(in crate::analysis) const REPO_SEAM_ARM_PROBE_ID_PREFIX: &str = "repo-seam-arm:";

/// The 1-based column, in the owner's line, where a repo seam probe's arm
/// pattern starts; `None` for a probe that names only its line.
fn repo_seam_arm_column(probe: &Probe) -> Option<usize> {
    (probe.id.0.starts_with(REPO_SEAM_ARM_PROBE_ID_PREFIX) && probe.location.column > 0)
        .then_some(probe.location.column)
}

/// Whether other syntax precedes a repo seam probe's arm on its line.
fn repo_seam_arm_is_inline(probe: &Probe, owner: &FunctionSummary) -> bool {
    repo_seam_arm_column(probe).is_some_and(|column| {
        probe
            .location
            .line
            .checked_sub(owner.start_line)
            .and_then(|relative| owner.body.lines().nth(relative))
            .is_some_and(|line| !line.chars().take(column - 1).all(char::is_whitespace))
    })
}

/// Name an unsupported selector without extending `ArmSelector`'s proof rules.
/// Only an unambiguous direct arm/header of a statement-free tail match qualifies.
#[cfg(feature = "lang-rust")]
pub(in crate::analysis) fn unresolved_parameter_field_selector(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<String> {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };
    if probe.owner.as_ref() != Some(&owner.id)
        || !probe.location.file.ends_with(&owner.file)
        || probe.family != crate::domain::ProbeFamily::MatchArm
    {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(&owner.body)?;
    let tree = parse.tree();
    let mut items = tree.syntax().children().filter_map(ast::Item::cast);
    let Some(ast::Item::Fn(function)) = items.next() else {
        return None;
    };
    if items.next().is_some() || function.name()?.text() != owner.name {
        return None;
    }
    let body = function.body()?;
    if body.stmt_list()?.statements().next().is_some() {
        return None;
    }
    let ast::Expr::MatchExpr(matched) = body.tail_expr()? else {
        return None;
    };
    let ast::Expr::FieldExpr(field) = matched.expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(base) = field.expr()? else {
        return None;
    };
    let base_text = base.syntax().text().to_string();
    let identifier = |text: &str| {
        let mut chars = text.chars();
        chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
            && chars.all(|c| c == '_' || crate::analysis::is_name_letter(c))
    };
    let field_text = field.name_ref()?.text().to_string();
    if !identifier(&base_text) || !identifier(&field_text) {
        return None;
    }
    if !function.param_list()?.params().any(|param| {
        matches!(param.pat(), Some(ast::Pat::IdentPat(pat))
            if pat.name().is_some_and(|name| name.text() == base_text)
                && pat.pat().is_none())
    }) {
        return None;
    }
    let line_at = |offset: ra_ap_syntax::TextSize| {
        owner.start_line
            + owner.body[..usize::from(offset)]
                .bytes()
                .filter(|b| *b == b'\n')
                .count()
    };
    let header_line = line_at(matched.syntax().text_range().start());
    let arms = matched.match_arm_list()?.arms().collect::<Vec<_>>();
    if arms.is_empty()
        || arms.iter().any(|arm| {
            arm.guard().is_some()
                || arm.syntax().descendants().any(|node| {
                    ast::MatchExpr::can_cast(node.kind()) || ast::ClosureExpr::can_cast(node.kind())
                })
        })
    {
        return None;
    }
    let arm_lines = arms
        .iter()
        .map(|arm| line_at(arm.syntax().text_range().start()))
        .collect::<Vec<_>>();
    // Same-line arms/headers cannot identify a unique changed syntax subject.
    let hits = usize::from(header_line == probe.location.line)
        + arm_lines
            .iter()
            .filter(|line| **line == probe.location.line)
            .count();
    if hits != 1 {
        return None;
    }
    Some(format!("{base_text}.{field_text}"))
}

#[cfg(not(feature = "lang-rust"))]
pub(in crate::analysis) fn unresolved_parameter_field_selector(
    _probe: &Probe,
    _owner: &FunctionSummary,
) -> Option<String> {
    None
}

/// #15320: the scrutinee of a changed, unguarded `match` arm when that input
/// is computed inside the owner (a parsed tuple, an iterator's `next()`)
/// rather than read from `self` or a parameter, so ripr cannot match a test
/// input against the arm and [`ArmSelector::establish`] has nothing to
/// establish. Only an arm whose value reaches the owner's result and whose
/// scrutinee reads an owner input qualifies. It names only that cause: a plain parameter, field or local
/// scrutinee, a guarded or same-line arm, a removed arm and an owner with no
/// input a test could supply all return `None` and keep their ordinary
/// reading. A scrutinee of bare names (`(a, b)`) holds no call, so it is not
/// computed here either.
pub(in crate::analysis) fn computed_arm_input(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<ComputedArmInput> {
    if probe.family != ProbeFamily::MatchArm
        || probe.after.is_none()
        || probe.owner.as_ref() != Some(&owner.id)
        || !probe.location.file.ends_with(&owner.file)
        || owner.name.is_empty()
        || !(owner.item.has_self_param
            || owner_has_self_parameter(owner)
            || !function_parameters(owner).is_empty())
    {
        return None;
    }
    let pattern_text = arm_pattern_text(&probe.expression)?;
    if top_level_alternatives(&pattern_text)?.is_empty() {
        return None;
    }
    let raw = raw_enclosing_match(owner, probe.location.line, None)?;
    // The line must start an arm of that match, as the selector requires.
    earlier_arm_patterns(&raw.masked, &raw.source, raw.brace + 1, raw.arm_offset)?;
    (!is_readable_scrutinee_shape(&raw.scrutinee, true)
        && contains_value_call(&mask_comments_and_strings(&raw.scrutinee))
        && scrutinee_reads_owner_input(&raw, owner)
        && arm_value_is_returned(&raw))
    .then(|| ComputedArmInput {
        head_end_line: owner.start_line + raw.masked[..raw.brace].matches('\n').count(),
        scrutinee: raw.scrutinee_source,
    })
}

/// The computed scrutinee [`computed_arm_input`] found.
pub(in crate::analysis) struct ComputedArmInput {
    /// The scrutinee's text, comments blanked, for display.
    pub(in crate::analysis) scrutinee: String,
    /// The file line of the `match` head's opening brace. A diff line from the
    /// owner's start through this line changed what the scrutinee computes
    /// (the head itself, or a binding feeding it).
    pub(in crate::analysis) head_end_line: usize,
}

/// #15320: whether an assertion's compared operand is the call of `owner`
/// itself: `owner(..)`, `x.owner(..)` or `Self::owner(..)`, optionally behind
/// `&` and followed only by `?`, `.unwrap()` or `.await`. A value derived from
/// the call (`owner(..).len()`), the call nested in another call
/// (`wrap(owner(..))`) or beside an operator, and an assertion that is not an
/// `assert_eq!`/`assert_ne!` comparison do not pin what the arm returns.
pub(in crate::analysis) fn oracle_pins_owner_result(oracle: &str, owner: &str) -> bool {
    if owner.is_empty() {
        return false;
    }
    let masked = mask_comments_and_strings(oracle);
    assertion_comparison_operands(&masked).is_some_and(|operands| {
        operands
            .iter()
            .any(|operand| operand_is_owner_call(operand, owner))
    })
}

fn operand_is_owner_call(operand: &str, owner: &str) -> bool {
    let operand = operand.trim().trim_start_matches('&').trim();
    whole_word_offsets(operand, owner).into_iter().any(|at| {
        // Everything before the name is a receiver or path at depth 0.
        let mut depth = 0i32;
        for ch in operand[..at].chars() {
            match ch {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ if depth > 0 => {}
                _ if crate::analysis::is_name_letter(ch)
                    || matches!(ch, '_' | ':' | '.' | '<' | '>') => {}
                _ => return false,
            }
            if depth < 0 {
                return false;
            }
        }
        if depth != 0 {
            return false;
        }
        let mut rest = operand[at + owner.len()..].trim_start();
        if let Some(generic) = rest.strip_prefix("::<") {
            let Some(close) = generic.find(">(") else {
                return false;
            };
            rest = &generic[close + 1..];
        }
        if !rest.starts_with('(') {
            return false;
        }
        let mut depth = 0i32;
        let mut close = None;
        for (index, ch) in rest.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return false;
        };
        let mut tail = rest[close + 1..].trim();
        loop {
            let next = tail
                .strip_prefix('?')
                .or_else(|| tail.strip_prefix(".unwrap()"))
                .or_else(|| tail.strip_prefix(".await"));
            match next {
                Some(next) => tail = next.trim(),
                None => break,
            }
        }
        tail.is_empty()
    })
}

/// #15320: the arm line the diff removed for this changed arm, judged against
/// the head arm, so a computed-arm limit never points a repair at inputs that
/// no longer take the arm.
///
/// `removed_arm_lines` counts the removed lines holding `=>` inside the owner.
/// - A replaced arm (`probe.before` is the old arm text) qualifies when its
///   pattern and guard equal the head's apart from binding names
///   ([`normalize_arm_pattern`]) and it is the only removed arm line in the
///   owner, so the pairing is unambiguous. A narrowed or widened pattern
///   (`Ok(0) | Err(_)` -> `Err(_)`) moves which inputs take the arm: the
///   discriminating input is then not the one the arm still selects.
/// - A newly added arm (`before` is `None`) qualifies only when the diff
///   removed no arm line in the owner, so no old arm could have been renamed
///   into it. Inputs that take the new arm are the changed behaviour.
/// - Otherwise, or when the base text is unavailable, it does not qualify.
pub(in crate::analysis) fn arm_pattern_unchanged(
    probe: &Probe,
    removed_arm_lines: Option<usize>,
) -> bool {
    let Some(removed) = removed_arm_lines else {
        return false;
    };
    match (probe.before.as_deref(), probe.after.as_deref()) {
        (None, Some(_)) => removed == 0,
        (Some(before), Some(after)) => {
            removed == 1 && normalize_arm_pattern(before) == normalize_arm_pattern(after)
        }
        _ => false,
    }
}

/// The pattern and guard of an arm line (the text before its `=>`, or the whole
/// text for a head with no arrow), whitespace collapsed, with every plain
/// binding name replaced by `_`. A path segment, a name followed by `(`, `{`,
/// `::` or `!`, a field name before `:`, a member after `.`, a literal and a
/// keyword (`true`, `false`, `ref`, `mut`, `if`) keep their text, so only a
/// rename of a binding compares equal. A guard keeps its own text exactly: its
/// names may be outer values, not bindings.
pub(in crate::analysis) fn normalize_arm_pattern(arm: &str) -> String {
    let head = find_fat_arrow(arm).map_or(arm, |arrow| &arm[..arrow]);
    let (pattern, guard) = split_guard(head);
    let mut out = normalize_bindings(pattern);
    if let Some(guard) = guard {
        out.push_str(" if ");
        out.push_str(&guard.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    out
}

/// Split `pattern if guard` at the first whole-word `if` outside literals.
fn split_guard(head: &str) -> (&str, Option<&str>) {
    let masked = mask_with_char_literals(&mask_comments_and_strings(head)).0;
    match whole_word_offsets(&masked, "if").first() {
        Some(at) => (&head[..*at], Some(&head[*at + 2..])),
        None => (head, None),
    }
}

fn normalize_bindings(pattern: &str) -> String {
    let bytes = pattern.as_bytes();
    let mut out = String::new();
    let mut index = 0usize;
    // Open delimiters around the current position, innermost last.
    let mut open: Vec<u8> = Vec::new();
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'"' || byte == b'\'' {
            // A string or character literal stays verbatim.
            let mut end = index + 1;
            while end < bytes.len() && bytes[end] != byte {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            let end = (end + 1).min(bytes.len());
            if byte == b'\'' && end - index > 4 {
                // A lifetime, not a character literal.
                out.push('\'');
                index += 1;
                continue;
            }
            out.push_str(&pattern[index..end]);
            index = end;
        } else if byte.is_ascii_digit() {
            let end = bytes[index..]
                .iter()
                .position(|b| !((b.is_ascii_alphanumeric() || !b.is_ascii()) || *b == b'_'))
                .map_or(bytes.len(), |len| index + len);
            out.push_str(&pattern[index..end]);
            index = end;
        } else if (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_' {
            let end = bytes[index..]
                .iter()
                .position(|b| !((b.is_ascii_alphanumeric() || !b.is_ascii()) || *b == b'_'))
                .map_or(bytes.len(), |len| index + len);
            let word = &pattern[index..end];
            let before = pattern[..index].trim_end();
            let after = pattern[end..].trim_start();
            let member = before.ends_with('.') || before.ends_with("::");
            let lowercase =
                word.starts_with(|c: char| crate::analysis::starts_value_name(c) || c == '_');
            let binding = lowercase
                && !member
                && !matches!(
                    word,
                    "true" | "false" | "ref" | "mut" | "if" | "box" | "in" | "as"
                )
                && !after.starts_with(['(', '{', '!'])
                && !after.starts_with("::")
                && !(after.starts_with(':') && !after.starts_with("::"));
            // A shorthand field (`P { x, .. }`) names the field it reads, so
            // renaming it reads another field: it is not a free binding name.
            let field_position = before
                .trim_end_matches(|c: char| {
                    crate::analysis::is_name_letter(c) || c == '_' || c.is_whitespace()
                })
                .ends_with(['{', ',']);
            let shorthand_field = open.last() == Some(&b'{')
                && field_position
                && (after.starts_with(',') || after.starts_with('}'));
            if binding && !shorthand_field {
                out.push('_');
            } else {
                out.push_str(word);
            }
            index = end;
        } else if byte.is_ascii_whitespace() {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            index += 1;
        } else {
            match byte {
                b'(' | b'[' | b'{' => open.push(byte),
                b')' | b']' | b'}' => {
                    open.pop();
                }
                _ => {}
            }
            let ch = pattern[index..].chars().next().unwrap_or(' ');
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out.trim().to_string()
}

/// Identifiers a masked scrutinee reads as values: not a method or path
/// segment (`.parse`, `std::env`), a macro, a turbofish type or a keyword.
fn scrutinee_value_words(masked: &str) -> Vec<String> {
    // Drop turbofish generics (`::<u64>`) so a type name never reads as a value.
    let mut plain = String::new();
    let mut depth = 0usize;
    let mut chars = masked.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if depth == 0 && masked[index..].starts_with("::<") {
            depth = 1;
            chars.next();
            chars.next();
            continue;
        }
        match ch {
            '<' if depth > 0 => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            _ => plain.push(ch),
        }
    }
    let bytes = plain.as_bytes();
    let mut words = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if !((bytes[index].is_ascii_alphabetic() || !bytes[index].is_ascii())
            || bytes[index] == b'_')
        {
            index += if bytes[index].is_ascii_alphanumeric() {
                // A numeric literal and its suffix (`5u64`) is not a word.
                bytes[index..]
                    .iter()
                    .take_while(|b| (b.is_ascii_alphanumeric() || !b.is_ascii()) || **b == b'_')
                    .count()
            } else {
                1
            };
            continue;
        }
        let end = bytes[index..]
            .iter()
            .position(|b| !((b.is_ascii_alphanumeric() || !b.is_ascii()) || *b == b'_'))
            .map_or(bytes.len(), |len| index + len);
        let word = &plain[index..end];
        let before = plain[..index].trim_end();
        let after = plain[end..].trim_start();
        let member = before.ends_with('.') || before.ends_with("::");
        if !member
            && !after.starts_with("::")
            && !after.starts_with('!')
            && !matches!(word, "as" | "in" | "if" | "match" | "mut" | "ref" | "move")
            && word.starts_with(|c: char| crate::analysis::starts_value_name(c) || c == '_')
        {
            words.push(word.to_string());
        }
        index = end;
    }
    words
}

/// Names in the owner's text that hold a value derived from the owner's
/// inputs: `inputs` (the parameters and `self`) plus, transitively, every
/// name bound by a `let` whose initializer, a `for` whose iterated expression
/// or an arm whose `match` input reads such a name. A local bound only from
/// literals and constants (`let k = 3;`) is the same on every call, so it is
/// not an input a test can vary.
///
/// Names are tracked for the whole owner, not per scope, so the reading fails
/// closed on reuse: a name any site binds from something that is not an input
/// (`for i in 0..3` beside `for i in items`, a `let x = 3;` that shadows a
/// parameter, a `let` with no initializer, a closure parameter) is not an
/// input anywhere in the owner.
fn owner_input_bindings(masked_body: &str, inputs: Vec<String>) -> Vec<String> {
    // (pattern, source expression) per binding site; `None` is a source this
    // reading does not follow.
    let mut sites: Vec<(&str, Option<&str>)> = Vec::new();
    for offset in whole_word_offsets(masked_body, "let") {
        let rest = &masked_body[offset + 3..];
        let end = rest.find(['=', ';']).unwrap_or(rest.len());
        if !rest[end..].starts_with('=') {
            sites.push((&rest[..end], None));
            continue;
        }
        let pattern = &rest[..end];
        let pattern = match pattern.find(':') {
            // Drop a type annotation; a struct pattern keeps its field colons.
            Some(colon) if !pattern.contains('{') && !pattern[colon..].starts_with("::") => {
                &pattern[..colon]
            }
            _ => pattern,
        };
        let conditional = {
            let before = masked_body[..offset].trim_end();
            before.ends_with("if") || before.ends_with("while")
        };
        let init = &rest[end + 1..];
        let mut depth = 0i32;
        let mut stop = init.len();
        for (index, ch) in init.char_indices() {
            match ch {
                '{' if depth == 0 && conditional => {
                    stop = index;
                    break;
                }
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth < 0 {
                        stop = index;
                        break;
                    }
                }
                ';' if depth == 0 => {
                    stop = index;
                    break;
                }
                _ => {}
            }
        }
        sites.push((pattern, Some(&init[..stop])));
    }
    for offset in whole_word_offsets(masked_body, "for") {
        let rest = &masked_body[offset + 3..];
        if let Some(end) = whole_word_offsets(rest, "in").first() {
            let source = &rest[*end + 2..];
            let source = &source[..source.find('{').unwrap_or(source.len())];
            sites.push((&rest[..*end], Some(source)));
        }
    }
    let mut line_start = 0usize;
    for line in masked_body.split_inclusive('\n') {
        if let Some(arrow) = line.find("=>")
            && let Some(source) = enclosing_match_input(&masked_body[..line_start])
        {
            sites.push((&line[..arrow], Some(source)));
        }
        line_start += line.len();
    }
    let bytes = masked_body.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'|' || bytes.get(index + 1) == Some(&b'|') {
            continue;
        }
        let before = masked_body[..index].trim_end();
        if (before.ends_with(['(', ',', '=']) || before.ends_with("move"))
            && let Some(len) = masked_body[index + 1..].find('|')
        {
            sites.push((&masked_body[index + 1..index + 1 + len], None));
        }
    }
    let bound = |pattern: &str| -> Vec<String> {
        pattern
            .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
            .filter(|word| {
                word.starts_with(|c: char| crate::analysis::starts_value_name(c) || c == '_')
                    && !matches!(*word, "_" | "ref" | "mut" | "if" | "true" | "false")
            })
            .map(str::to_string)
            .collect()
    };
    // Names some site binds from a source that reads no input. Each round
    // derives the input names without them, then blocks every name a
    // non-input site binds; the blocked set only grows, so this ends.
    let mut blocked: Vec<String> = Vec::new();
    loop {
        let mut names: Vec<String> = inputs
            .iter()
            .filter(|name| !blocked.contains(name))
            .cloned()
            .collect();
        let reads_input = |source: &Option<&str>, names: &[String]| {
            source.is_some_and(|source| {
                scrutinee_value_words(source)
                    .iter()
                    .any(|word| names.contains(word))
            })
        };
        loop {
            let known = names.len();
            for (pattern, source) in &sites {
                if !reads_input(source, &names) {
                    continue;
                }
                for word in bound(pattern) {
                    if !names.contains(&word) && !blocked.contains(&word) {
                        names.push(word);
                    }
                }
            }
            if names.len() == known {
                break;
            }
        }
        let blocked_before = blocked.len();
        for (pattern, source) in &sites {
            if reads_input(source, &names) {
                continue;
            }
            for word in bound(pattern) {
                if !blocked.contains(&word) {
                    blocked.push(word);
                }
            }
        }
        if blocked.len() == blocked_before {
            return names;
        }
    }
}

/// The input text of the `match` whose block is open at the end of `before`
/// (masked text), or `None` when the innermost open block is not a `match`.
fn enclosing_match_input(before: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut open = None;
    for (index, byte) in before.bytes().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' if depth == 0 => {
                open = Some(index);
                break;
            }
            b'{' => depth -= 1,
            _ => {}
        }
    }
    let head = &before[..open?];
    let start = head.rfind([';', '{', '}']).map_or(0, |at| at + 1);
    let head = &head[start..];
    let keyword = *whole_word_offsets(head, "match").last()?;
    Some(&head[keyword + "match".len()..])
}

/// Whether the scrutinee reads at least one value the owner receives or
/// derives from them (a parameter, `self`, or a local bound from one), so a
/// test's input can reach it. A scrutinee built only from literals, constants,
/// paths and locals bound from those is the same on every call.
fn scrutinee_reads_owner_input(raw: &RawMatch, owner: &FunctionSummary) -> bool {
    let words = scrutinee_value_words(&raw.scrutinee);
    if words.is_empty() {
        return false;
    }
    let mut inputs = signature_parameters(owner);
    if owner.item.has_self_param || owner_has_self_parameter(owner) {
        inputs.push("self".to_string());
    }
    let derived = owner_input_bindings(&mask_comments_and_strings(&owner.body), inputs);
    words.iter().any(|word| derived.contains(word))
}

/// Whether the changed arm's value reaches the owner's result: the arm body
/// is `return <expr>`, or its `match` is the owner's tail expression, the
/// operand of a `return`, or bound by `let NAME = match ..` where `NAME` is
/// later the owner's tail or a `return` operand. A value only logged,
/// pushed or otherwise consumed elsewhere is not one a test's assertion on
/// the owner's result observes, so that gap stays an ordinary test-side gap.
fn arm_value_is_returned(raw: &RawMatch) -> bool {
    // Inside a closure, `return` and the tail are the closure's, not the
    // owner's. A `|` in the head of any block open at the match (a closure
    // head; an or-pattern arm reads the same and is refused with it) or
    // directly before the `match` keyword keeps the ordinary gap.
    if inside_closure(&raw.masked[..raw.keyword]) {
        return false;
    }
    // The probe's expression stops at the arrow, so read the arm's line itself.
    let arm_line = raw.masked[raw.arm_offset..]
        .lines()
        .next()
        .unwrap_or_default();
    if let Some(arrow) = find_fat_arrow(arm_line) {
        // An arm that produces no value (it panics, or leaves a loop) is not
        // observed by an assertion on the owner's result: an ordinary gap. A
        // body is refused when a diverging form appears anywhere in it.
        let produced = raw.masked[raw.arm_offset + arrow + 2..].trim_start();
        let body = if produced.starts_with('{') {
            matching_close_brace(produced, 0).map_or(produced, |close| &produced[..=close])
        } else {
            produced.lines().next().unwrap_or_default()
        };
        let diverges = ["panic", "unreachable", "todo", "unimplemented"]
            .iter()
            .any(|name| {
                whole_word_offsets(body, name)
                    .into_iter()
                    .any(|at| body[at + name.len()..].trim_start().starts_with('!'))
            })
            || !whole_word_offsets(body, "exit").is_empty()
            || !whole_word_offsets(body, "abort").is_empty();
        // `continue`/`break` anywhere in the body, as with the macros above:
        // one inside a loop nested in the arm is refused with it.
        let leaves = ["continue", "break"]
            .iter()
            .any(|word| !whole_word_offsets(body, word).is_empty());
        if diverges || leaves {
            return false;
        }
        let body = &arm_line[arrow + 2..];
        let body = body.trim();
        if let Some(operand) = body.strip_prefix("return")
            && operand.starts_with(|c: char| c.is_whitespace() || c == '(')
            && !operand
                .trim()
                .trim_end_matches([',', ';'])
                .trim()
                .is_empty()
        {
            return true;
        }
    }
    let masked = &raw.masked;
    let Some(close) = matching_close_brace(masked, raw.brace) else {
        return false;
    };
    let Some(rest) = masked.get(close + 1..) else {
        return false;
    };
    let before = masked[..raw.keyword].trim_end();
    if rest.trim() == "}" && (before.is_empty() || before.ends_with(['{', '}', ';'])) {
        return true;
    }
    if before.strip_suffix("return").is_some_and(|head| {
        !head.ends_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
    }) && rest.trim_start().starts_with(';')
    {
        return true;
    }
    let Some(name) = let_binding_before(&masked[..raw.keyword]) else {
        return false;
    };
    let rest = rest.trim_start();
    if !rest.starts_with(';') || rebinds_name(rest, &name) {
        return false;
    }
    binding_returned_bare(rest, &name) || binding_returned_by_return(rest, &name)
}

/// Whether masked text ends inside a closure: directly after a closure head
/// (`|x| `, `|| `), or inside a block whose head holds a `|`.
fn inside_closure(before: &str) -> bool {
    if before.trim_end().ends_with('|') {
        return true;
    }
    let mut depth = 0usize;
    for (index, byte) in before.bytes().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' if depth > 0 => depth -= 1,
            b'{' => {
                let head = &before[..index];
                let start = head.rfind([';', '{', '}']).map_or(0, |at| at + 1);
                if head[start..].contains('|') {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether `rest` declares another `let [mut] name`, which would make a later
/// `name` a different value.
fn rebinds_name(rest: &str, name: &str) -> bool {
    whole_word_offsets(rest, name).into_iter().any(|offset| {
        let before = rest[..offset].trim_end();
        let before = before.strip_suffix("mut").map_or(before, str::trim_end);
        before.strip_suffix("let").is_some_and(|head| {
            !head.ends_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
        })
    })
}

/// Whether `rest` has `return name;` (or `return name }`).
fn binding_returned_by_return(rest: &str, name: &str) -> bool {
    whole_word_offsets(rest, "return")
        .into_iter()
        .any(|offset| {
            rest[offset + "return".len()..]
                .trim_start()
                .strip_prefix(name)
                .is_some_and(|after| {
                    !after.starts_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
                        && after.trim_start().starts_with([';', '}'])
                })
        })
}

/// Whether masked expression text calls a function or method, not a tuple
/// or a constructor (`Ok(..)`, `Some(..)`): an identifier or turbofish
/// closing `>` directly followed by `(`, whose name is not capitalised.
fn contains_value_call(masked: &str) -> bool {
    let bytes = masked.as_bytes();
    bytes.iter().enumerate().any(|(index, byte)| {
        if *byte != b'(' {
            return false;
        }
        let before = masked[..index].trim_end();
        if before.ends_with('>') && before.contains("::<") {
            return true;
        }
        let name_start = before
            .trim_end_matches(|c: char| c == '_' || crate::analysis::is_name_letter(c))
            .len();
        let name = &before[name_start..];
        let method = before[..name_start].ends_with('.');
        !name.is_empty()
            && (method || name.chars().next().is_some_and(|c| !c.is_uppercase()))
            && !matches!(name, "if" | "match" | "while" | "for" | "in" | "return")
    })
}

mod field_selector;
use field_selector::FieldSelector;

mod enclosing_arm;
pub(in crate::analysis) use enclosing_arm::{enclosing_arms, owner_local_roots};

mod witness;
pub(in crate::analysis) use witness::{
    match_arm_selection_witness_linkage, match_arm_selection_witness_schema_version,
};

mod tuple_scrutinee;

mod reference_scrutinee;
use reference_scrutinee::ReferenceForm;

mod agreeing_body;
use agreeing_body::ArmBodyChange;
mod conditional_body;
use conditional_body::arm_body_change_is_conditional;
mod guard_entry;

mod constant_name;
mod let_bound_input;
mod parent_scope;
pub(in crate::analysis::classify) use parent_scope::cfg_value;
use parent_scope::{ParentModule, ParentQuery, TestFileScopes};
mod workspace_names;
pub(super) use workspace_names::WorkspaceNameMemos;
mod literal_payload;
pub(in crate::analysis) mod match_layout;
mod shared_result;
mod tuple_return;
pub(in crate::analysis) use guard_entry::{GuardEntry, GuardEntryEvidence, named_integer_bound};
pub(in crate::analysis) use shared_result::shared_result_variants;

/// #18663: the guard a test's input must enter to run the owner's changed
/// unconditional `return Err(..)` line, for a free or inherent owner whose
/// name no other indexed function shares. `old_line` is the whole removed
/// line of the owner's sole change. `None` is "not established".
pub(in crate::analysis) fn removed_exit_guard(
    probe: &Probe,
    owner: &FunctionSummary,
    old_line: &str,
    index: &crate::analysis::rust_index::RustIndex,
) -> Option<GuardEntry> {
    if !matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Free
            | crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) || !super::helper_transfer::callee_is_unique(&owner.name, index)
    {
        return None;
    }
    // A function named `Err` or `Ok` anywhere in the workspace may shadow the
    // prelude constructor the pin spells, so the pin is not read.
    if index
        .functions()
        .iter()
        .any(|function| matches!(function.name.as_str(), "Err" | "Ok" | "r#Err" | "r#Ok"))
    {
        return None;
    }
    if !removed_exit_variants_declared(probe, owner, old_line, index) {
        return None;
    }
    GuardEntry::establish_exit(probe, owner, old_line, |name| {
        named_integer_bound(index, owner, name)
    })
}

/// #18663: whether the removed and the new variant names are both declared
/// variants of the one enum `<qualifier>` that the owner's own file declares
/// (`declared_enum_variants`: no second item, import, glob or item macro
/// that may rebind the name), and no `const` of either name exists in the
/// file (an associated const `E::Legacy` aliasing `E::Other` is not a
/// different variant). An enum declared in another file earns no credit.
fn removed_exit_variants_declared(
    probe: &Probe,
    owner: &FunctionSummary,
    old_line: &str,
    index: &crate::analysis::rust_index::RustIndex,
) -> bool {
    let split = |text: &str| {
        let path = super::text::changed_error_variant(text)?;
        let mut segments = path.rsplit("::");
        let variant = segments.next()?.to_string();
        let qualifier = segments.next()?.to_string();
        Some((qualifier, variant))
    };
    let (Some((qualifier, new)), Some((old_qualifier, removed))) =
        (split(&probe.expression), split(old_line))
    else {
        return false;
    };
    if qualifier != old_qualifier || new == removed {
        return false;
    }
    let Some(source) = index
        .files()
        .get(&owner.file)
        .filter(|facts| !facts.used_lexical_fallback)
        .map(|facts| facts.source.clone())
    else {
        return false;
    };
    let Some(variants) = declared_enum_variants(&source, &qualifier, &owner.name) else {
        return false;
    };
    let masked = mask_comments_and_strings(&source);
    let aliased = |name: &str| {
        whole_word_offsets(&masked, name)
            .into_iter()
            .any(|offset| masked[..offset].trim_end().ends_with("const"))
    };
    variants.contains(&new) && variants.contains(&removed) && !aliased(&new) && !aliased(&removed)
}

/// RIPR-SPEC-0229 decision 6: an integer scrutinee computed from its
/// parameter by one division or remainder by a positive integer literal
/// (`match status / 100`). An integer input is evaluated as Rust does, so
/// `301` reads as `3`; any other input is not provable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrutineeArithmetic {
    Div(i128),
    Rem(i128),
}

impl ScrutineeArithmetic {
    fn apply(self, value: i128) -> Option<i128> {
        match self {
            Self::Div(divisor) => value.checked_div(divisor),
            Self::Rem(divisor) => value.checked_rem(divisor),
        }
    }
}

/// Where the owner's `match` reads its scrutinee from.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ScrutineeBinding {
    /// `match self { .. }` in a method: the call's receiver.
    Receiver,
    /// `match <param> { .. }`: the call's argument at this index (the
    /// `self` receiver, if any, is not counted).
    Parameter(usize),
    /// `match <param> { .. }` with `param: &T`: the call's argument at this
    /// index, without its leading `&` when it is exactly `&<expr>`.
    SharedParameter(usize),
    /// `match *<param> { .. }` with `param: &T` (#19663): the call's
    /// argument at this index, read only when it is exactly `&<expr>`.
    DerefParameter(usize),
    /// `match (a, b) { .. }` on plain parameters: the call's arguments at
    /// these indexes, in the scrutinee's order (#17419).
    /// A projected component reads entry `N` of a tuple-literal argument;
    /// a deref component reads only an argument that is exactly `&<expr>`
    /// (#19663).
    Tuple(Vec<(usize, Option<usize>, Option<ReferenceForm>)>),
}

/// The changed arm, the scrutinee binding, and the owner call shape that
/// supplies the scrutinee. Built once per probe.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct ArmSelector {
    alternatives: Vec<PatternHead>,
    /// The alternatives of each arm before the changed one, in source
    /// order. `None` for an arm that cannot be read: such an arm may take
    /// any input first.
    earlier: Vec<Option<Vec<PatternHead>>>,
    /// A repo seam arm that starts after other syntax on its line. An earlier
    /// arm that may take an input does not then name this arm as missing it
    /// unless this arm's own pattern rules that input out (#15629).
    inline_arm: bool,
    /// Whether each arm of `earlier` carries a guard: it may let an input its
    /// pattern matches fall through, and never takes one it does not (#22773).
    earlier_guarded: Vec<bool>,
    pattern_text: String,
    scrutinee: String,
    /// The scrutinee's type name (`Mode` for `mode: Mode`, the impl's self
    /// type for `self`), when the signature or impl names one. A qualified
    /// input must be qualified by it.
    scrutinee_type: Option<String>,
    /// The scrutinee type when it is written as a bare name (`k: Kind`, not
    /// `k: other::Kind`), so an enum the owner's file declares under that
    /// name is the scrutinee's type. `in_workspace` reads that enum's
    /// variants for uncased names (#7543).
    bare_scrutinee_type: Option<String>,
    /// Whether the owner's impl type is `bare_scrutinee_type`, so `Self::A`
    /// names the scrutinee's type. In `impl Router`, a match on `m: Method`
    /// may compare `Self::GET`, a `Router` constant, by value.
    self_is_scrutinee_type: bool,
    binding: ScrutineeBinding,
    /// A direct record literal supplies this field; no alias resolution.
    field_selector: Option<FieldSelector>,
    /// The arithmetic a computed integer scrutinee applies to the bound
    /// parameter (decision 6), or `None` for the parameter itself.
    arithmetic: Option<ScrutineeArithmetic>,
    owner: String,
    method: bool,
    /// #18029: the owner's impl type when the caller (the repo seam arm gate)
    /// verifies receiver identity itself and so also admits the UFCS call
    /// `Type::owner(&value, ..)` and a call-expression receiver
    /// (`Type::new(..).owner(..)`) to the call reading. `None` reads only
    /// `<path>.owner(..)`, as every other consumer needs.
    method_forms: Option<String>,
    /// Whether every call of the owner runs the enclosing `match`: it is
    /// the first thing the body does, after `let` statements with no
    /// control flow. A match nested in another arm, an `if`, a loop, or
    /// after a possible early `return`/`?` may be skipped, so an input
    /// that fits the arm does not show the arm ran.
    reached: bool,
    /// The arm's original alternatives when the diff changed its pattern
    /// (`Some(None)` when the original pattern cannot be read). An input
    /// inside both patterns runs the same arm either way, so a changed
    /// pattern earns credit only from an input that moved to an unequal
    /// result (`moved_to_unequal_result`), and the arm is named unselected
    /// only when neither pattern selects any observed input.
    changed_from: Option<Option<Vec<PatternHead>>>,
    /// The changed arm's result as it stands, when it is a literal or a
    /// constructor of literals (RIPR-SPEC-0229 "provably unequal").
    result: Option<ResultValue>,
    /// Raw changed-arm body text when `result` is unreadable (#22314).
    changed_body: Option<String>,
    /// The arms after the changed one, in source order: alternatives
    /// (`None` for a guarded arm) and result. `None` when the arms after the
    /// changed one cannot be delimited.
    later: Option<Vec<LaterArm>>,
    /// Whether the diff's old text for this line is the same arm with only
    /// its pattern different: a head cut anchored on the unchanged body, or
    /// a whole old line whose body equals the current one. Moved-input
    /// credit reads the original `match` as the current one with this arm's
    /// pattern restored, so it needs the body to be the one that stood.
    original_same_body: bool,
    /// When a file diff is attached, whether the enclosing `match` saw only
    /// one added and one removed line. Broader hunks keep the shared-fallback
    /// reading off so merged-arm edits stay `exposed` (#22314).
    pattern_only_sole_match_diff: bool,
    /// Whether the enclosing `match` is the owner body's tail expression,
    /// so the arm's result is the owner's return value. Moved-input credit
    /// compares arm results as return values; a `let t = match ..;` read
    /// later may map unequal results to one value.
    match_is_tail: bool,
    /// Whether the arm's value is consumed before it can be the owner's
    /// return value (see `EnclosingMatch::result_remapped`): a selected arm
    /// then confirms nothing, because the consumer can make the changed and
    /// original results equal (#12143).
    result_remapped: bool,
    /// #17871: whether the diff changed only this arm's body, on the arm's
    /// own line, in a part the selected arm does not evaluate on every run
    /// (the untaken branch of `A => if strict { 10 } else { 21 }`). Selecting
    /// the arm then shows the arm ran, not that the changed part did, so a
    /// selection confirms nothing, exactly as for a remapped result.
    body_change_conditional: bool,
    /// #21959: both versions of a changed one-line arithmetic body. A call
    /// for which they give one number does not select the arm.
    body_change: Option<ArmBodyChange>,
    /// First path segments that name this workspace: `crate`, `self`,
    /// `super`, `Self`, the owner's impl type, and (once
    /// `with_workspace_packages` runs) each workspace package. A free
    /// owner called through any other path (`other_crate::reason(..)`) may
    /// be a same-named function outside the index, so it is not read as an
    /// owner call.
    local_roots: Vec<String>,
    owner_file: std::path::PathBuf,
    /// The flattened `use` paths of each related test's file, once
    /// `in_workspace` attaches them. A bare variant input (`LowerCase`)
    /// names the scrutinee's variant only when no import in the test's
    /// file binds that name from another enum.
    test_imports: Option<std::collections::BTreeMap<std::path::PathBuf, Vec<UsePath>>>,
    /// #19659: each related test file's scoped imports and the `use` items of
    /// the module its `use super::*` provably names.
    test_scopes: std::collections::BTreeMap<std::path::PathBuf, TestFileScopes>,
    /// #20056: every CamelCase name the workspace gives a module, so that
    /// `use Consts::*` is not read as a glob of an enum's variants.
    module_names: std::sync::Arc<std::collections::BTreeSet<String>>,
    /// The source of each test file, for the skip list a table loop opens
    /// with (`syntax::skipping_table_column`).
    test_sources: std::collections::BTreeMap<std::path::PathBuf, std::sync::Arc<str>>,
    /// #17419: for a tuple scrutinee, the related test files whose bare
    /// assertion macros `in_workspace` found in a namespace their own parse
    /// can see (`classifier::assertion_namespace_verified`, the rule the
    /// tuple witness already applies). A call in any other file selects
    /// nothing: its `assert_eq!` may be a parent module's macro. Empty until
    /// `in_workspace` runs, so an unread workspace credits no tuple call.
    tuple_namespace_verified: std::collections::BTreeSet<std::path::PathBuf>,
    /// #19663: for a tuple scrutinee, the declared type name of each
    /// component's parameter (`Kind` for `k: Kind`), or `None` for a
    /// projected, deref/borrow, or qualified-type component. Empty for a
    /// non-tuple scrutinee.
    tuple_types: Vec<Option<String>>,
    /// The variants of each tuple component's type, once `in_workspace`
    /// finds its enum declaration, parallel to `tuple_types`.
    tuple_variants: Vec<Option<std::collections::BTreeSet<String>>>,
    /// Whether a qualified or uncased input at each tuple position may be
    /// read against the component's type, parallel to `tuple_types`.
    /// `in_workspace` clears a position when a related test file may bind
    /// that type name itself (a test-side `struct Kind` with a constant),
    /// the rebinding distrust a plain scrutinee applies (#7620).
    tuple_inputs_trusted: Vec<bool>,
    /// Each related test file (and the owner's file) that declares a
    /// `const`/`static` item, keyed by file: a bare input of such a name
    /// is that constant, not the variant it is named like (#19656).
    constant_sources: std::collections::BTreeMap<std::path::PathBuf, std::sync::Arc<str>>,
    /// The variants of the scrutinee's enum, once `in_workspace` finds its
    /// declaration in the owner's file (`declared_enum_variants`) or in the
    /// one workspace file the owner's import of it names
    /// (`imported_enum_variants`, #7675). `None` leaves every uncased name
    /// unreadable.
    declared_variants: Option<std::collections::BTreeSet<String>>,
    /// Whether a test's uncased input (`Kind::A`) names the owner's
    /// `Kind`. `in_workspace` clears it when a related test file declares
    /// its own item of that name or glob-imports a module, since that
    /// `Kind::A` may be a test-side constant (#7620 review).
    uncased_inputs_trusted: bool,
    /// Whether a test's input qualified by the scrutinee's bare type name
    /// (`Kind::Beta`) names the owner's `Kind`. `in_workspace` clears it when
    /// a related test file declares its own item of that name or renames an
    /// import to it (`type Kind = Other;`, `struct Kind;`): an associated
    /// `const Beta` there makes `Kind::Beta` a constant, whatever its case
    /// (#20056).
    qualified_inputs_trusted: bool,
    /// RIPR-SPEC-0229 (#6616): the value operand of each related test's admitted
    /// exact pattern pin, keyed by test file, test start line, test name,
    /// assertion line and assertion text.
    pattern_pins: std::collections::BTreeMap<PatternPinKey, String>,
    /// RIPR-SPEC-0229 decisions 5 and 7: the assertions whose owner call
    /// takes an input lent from outside it that selects this arm. Either
    /// the assertion is borrowed from a check helper (#6482) and an eager
    /// call to the helper fills the scrutinee parameter with a selecting
    /// literal, or the call is fed by a constant-row table (#5328) one of
    /// whose cells selects. Same key as `pattern_pins`.
    lent_selections: std::collections::BTreeSet<PatternPinKey>,
}

type PatternPinKey = (std::path::PathBuf, usize, String, usize, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum ArmSelection {
    Selects,
    SelectsOther,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LiteralValue {
    Int(i128),
    Str(String),
    Char(String),
    Bool(bool),
}

/// An arm result that is provably one value: a literal, or a variant path
/// or constructor whose payload is all literals (`None`, `Some(1)`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum ResultValue {
    Literal(LiteralValue),
    Variant {
        /// The path before the variant (`Kind` in `Kind::Alpha`), empty
        /// when bare.
        qualifier: String,
        name: String,
        payload: Vec<LiteralValue>,
    },
}

/// One arm after the changed one: its alternatives (`None` when guarded)
/// and its result, when that is provably one value.
#[derive(Clone, Debug)]
struct LaterArm {
    alternatives: Option<Vec<PatternHead>>,
    result: Option<ResultValue>,
    body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PatternHead {
    Literal(LiteralValue),
    /// An integer range with literal bounds, both inclusive (`a..b` is
    /// stored as `a..=b-1`); an open side is `None`.
    IntRange {
        start: Option<i128>,
        end: Option<i128>,
    },
    /// #20460: a char range with literal bounds (`'a'..='f'`), as scalar
    /// values, both inclusive (`'a'..'g'` is stored as `'a'..='f'`); an open
    /// side is `None`.
    CharRange {
        start: Option<u32>,
        end: Option<u32>,
    },
    /// A tuple/struct/unit variant. `irrefutable` is true when the payload
    /// (if any) is made only of `_`, `..` and plain bindings, so the
    /// variant name alone decides selection. `bare` is true for one name
    /// with no path and no payload (`Zero`), the one variant shape a
    /// constant pattern shares; `in_workspace` reads such a name as
    /// unreadable when it may resolve to a constant (#18857). `literals`
    /// holds a refutable tuple payload of literals and bindings (`Some(0)`),
    /// or an input's all-literal payload, read by `literal_payload` (#17419).
    /// `path` is the path of a payload-free pattern (`ns::Consts` in
    /// `ns::Consts::Zed`), which `in_workspace` reads as unreadable when the
    /// path may lead to a constant (#20056).
    Variant {
        name: String,
        irrefutable: bool,
        bare: bool,
        path: Option<String>,
        literals: Option<literal_payload::LiteralPayload>,
    },
    /// A tuple pattern or input of two or more components (#17419).
    Tuple(Vec<PatternHead>),
    /// `_`: matches every input.
    CatchAll,
    /// A bare lowercase name (`other`, `ref v`): a binding that matches
    /// every input, unless the name resolves to a constant, which
    /// `in_workspace` checks against the owner's file.
    Binding(String),
    /// A qualified name with no lowercase letter (`Kind::A`, `Method::GET`),
    /// optionally with a payload. Rust allows such a variant, but the same
    /// path can name an associated constant, which a pattern compares by
    /// value. It reads as a `Variant` only once the owner's file declares
    /// it as a variant of the scrutinee's enum, and as `Opaque` otherwise
    /// (#7543).
    UncasedVariant {
        qualifier: String,
        name: String,
        irrefutable: bool,
    },
    Opaque,
}

/// One related test's owner-call inputs at the scrutinee position, judged
/// against the changed arm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct ObservedArmInputs {
    /// The input text of every direct owner call, in source order.
    pub(in crate::analysis) inputs: Vec<String>,
    pub(in crate::analysis) selection: ArmSelection,
}

/// #12110: the `MatchArm` view of an `error_path` probe whose changed line
/// is a whole match arm (`_ => Err(E::New),`), so the arm selector can say
/// which owner-call input reaches it. The old text is the same line with the
/// removed error expression restored, so the arm's pattern reads as
/// unchanged. `None` when the owner's line is not one readable arm holding
/// the changed expression, the enclosing `match` is not the owner's tail
/// expression, or the probe has no paired old text.
/// #22314: the selector probe for an `error_path` seam on a match arm,
/// including a pattern-only edit that leaves the arm's `Err(..)` text alone.
/// The source line span of every arm in the enclosing `match` on `arm_line`.
fn match_arm_line_span(owner: &FunctionSummary, arm_line: usize) -> Option<(usize, usize)> {
    let layout_cache = match_layout::owner_match_layout(owner);
    let layout = layout_cache.as_ref().as_ref()?;
    if layout.arm_index_for_line(arm_line).is_none()
        && !layout.arms.iter().any(|arm| arm.line == arm_line)
    {
        return None;
    }
    let start = layout.arms.iter().map(|arm| arm.line).min()?;
    let end = layout.arms.iter().map(|arm| arm.line).max()?;
    Some((start, end))
}

pub(in crate::analysis) fn sole_match_arm_line_diff(
    changed: &crate::analysis::diff::ChangedFile,
    owner: &FunctionSummary,
    arm_line: usize,
) -> bool {
    match_arm_line_span(owner, arm_line)
        .is_some_and(|(start, end)| changed.sole_line_replacement_in_new_side_range(start, end))
}

fn pattern_only_error_path_allowed(
    changed: Option<&crate::analysis::diff::ChangedFile>,
    owner: &FunctionSummary,
    arm_line: usize,
) -> bool {
    changed.is_none_or(|changed| sole_match_arm_line_diff(changed, owner, arm_line))
}

fn later_arm_is_fallback_catch_all(alternatives: &Option<Vec<PatternHead>>) -> bool {
    alternatives.as_ref().is_some_and(|alternatives| {
        alternatives
            .iter()
            .any(|head| matches!(head, PatternHead::CatchAll | PatternHead::Binding(_)))
    })
}

pub(in crate::analysis) fn error_path_selector_probe(
    probe: &Probe,
    owner: &FunctionSummary,
    removed_line: Option<&crate::analysis::diff::ChangedLine>,
    changed: Option<&crate::analysis::diff::ChangedFile>,
) -> Option<Probe> {
    let pattern_only_allowed = pattern_only_error_path_allowed(changed, owner, probe.location.line);
    if pattern_only_allowed
        && probe
            .before
            .as_deref()
            .is_some_and(|before| before.contains("=>"))
    {
        return pattern_only_error_path_arm_probe(probe, owner, removed_line);
    }
    error_path_arm_probe(probe, owner)
        .and_then(|arm| (arm.before.as_deref() != Some(arm.expression.as_str())).then_some(arm))
        .or_else(|| {
            pattern_only_allowed
                .then(|| pattern_only_error_path_arm_probe(probe, owner, removed_line))
                .flatten()
        })
}

/// When the diff only changes a match arm's pattern and the `error_path`
/// probe still names the unchanged `Err(..)` result, build the `MatchArm`
/// selector from the diff's removed-line counterpart.
pub(in crate::analysis) fn pattern_only_error_path_arm_probe(
    probe: &Probe,
    owner: &FunctionSummary,
    removed_line: Option<&crate::analysis::diff::ChangedLine>,
) -> Option<Probe> {
    if probe.family != ProbeFamily::ErrorPath {
        return None;
    }
    let expression = probe.expression.trim();
    if !expression.starts_with("Err(") {
        return None;
    }
    let whole_arm_before = probe
        .before
        .as_deref()
        .is_some_and(|before| before.contains("=>"));
    if !whole_arm_before {
        let before = probe.before.as_deref()?.trim();
        if before != expression {
            return None;
        }
    }
    let line = owner
        .body
        .lines()
        .nth(probe.location.line.checked_sub(owner.start_line)?)?
        .trim();
    let pattern = arm_pattern_text(line)?;
    if line.matches(expression).count() != 1 {
        return None;
    }
    if !enclosing_match(owner, probe.location.line, true)?.match_is_tail {
        return None;
    }
    let old_line = removed_line
        .map(|line| line.text.as_str())
        .or(probe.before.as_deref())
        .map(str::trim)
        .filter(|line| line.contains("=>"))?;
    let old_pattern = arm_pattern_text(old_line)?;
    if same_pattern(&pattern, &old_pattern) {
        return None;
    }
    if !arm_bodies_share_error(arm_line_result_body(line)?, arm_line_result_body(old_line)?) {
        return None;
    }
    let mut arm = probe.clone();
    arm.family = ProbeFamily::MatchArm;
    arm.expression = format!("{pattern} =>");
    arm.before = Some(format!("{old_pattern} =>"));
    Some(arm)
}

pub(in crate::analysis) fn error_path_arm_probe(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<Probe> {
    let before = probe.before.as_deref()?.trim();
    let expression = probe.expression.trim();
    if before.is_empty() || expression.is_empty() || before.contains("=>") {
        return None;
    }
    let line = owner
        .body
        .lines()
        .nth(probe.location.line.checked_sub(owner.start_line)?)?
        .trim();
    arm_pattern_text(line)?;
    if line.matches(expression).count() != 1 {
        return None;
    }
    // The arm's result must be the owner's return value: a `let r = match ..;`
    // read later may remap the error (`r.map_err(..)`), and then a pin of the
    // removed variant passes before and after the change.
    if !enclosing_match(owner, probe.location.line, true)?.match_is_tail {
        return None;
    }
    let mut arm = probe.clone();
    arm.family = ProbeFamily::MatchArm;
    arm.expression = line.to_string();
    arm.before = Some(line.replacen(expression, before, 1));
    Some(arm)
}

impl ArmSelector {
    /// The selector for a `MatchArm` probe whose owner reads the arm's
    /// scrutinee from `self` or a named parameter. `None` when the arm has
    /// a guard, the enclosing `match` is not found, or its scrutinee is
    /// computed or rebound.
    pub(in crate::analysis) fn establish(probe: &Probe, owner: &FunctionSummary) -> Option<Self> {
        Self::establish_with_diff(probe, owner, None)
    }

    pub(in crate::analysis) fn establish_with_diff(
        probe: &Probe,
        owner: &FunctionSummary,
        changed: Option<&crate::analysis::diff::ChangedFile>,
    ) -> Option<Self> {
        if owner.name.is_empty() {
            return None;
        }
        let pattern_only_sole_match_diff = changed
            .is_none_or(|changed| sole_match_arm_line_diff(changed, owner, probe.location.line));
        let pattern_text = arm_pattern_text(&probe.expression)?;
        let alternatives = top_level_alternatives(&pattern_text)?
            .into_iter()
            .map(pattern_head)
            .collect::<Vec<_>>();
        if alternatives.is_empty() {
            return None;
        }
        // A removed-line probe names the arm as it was; the arm must still
        // stand on that line with the same pattern (only its body changed).
        if probe.after.is_none() {
            let current = owner
                .body
                .lines()
                .nth(probe.location.line.checked_sub(owner.start_line)?)?;
            if !arm_pattern_text(current)
                .is_some_and(|current| same_pattern(&current, &pattern_text))
            {
                return None;
            }
        }
        // The diff cuts `before` to the old head (`1..=8 =>`) only when the
        // unchanged text around the head, the arm body included, anchors
        // both ends (#7020), so a head cut is this arm with only its
        // pattern changed.
        // The cut needs unchanged text at the head's start, so an old head
        // sharing no leading text with the current pattern is not one; an
        // uncut old head with its body on the next removed line arrives
        // joined to that body and reads as a whole line.
        let before_head_cut = probe.before.as_deref().is_some_and(|before| {
            let before = before.trim();
            before.ends_with("=>")
                && before.matches("=>").count() == 1
                && before
                    .chars()
                    .zip(pattern_text.chars())
                    .next()
                    .is_some_and(|(old, new)| old == new)
        });
        let changed_from = match (&probe.before, &probe.after) {
            (Some(before), Some(_)) => match arm_pattern_text(before) {
                Some(original) if same_pattern(&original, &pattern_text) => None,
                // Reordered alternatives (`"CA" | "MX"` to `"MX" | "CA"`)
                // take exactly the same inputs, so the arm reads as one whose
                // pattern did not change. Alternatives compare as text, not
                // heads: `Some(1)` and `Some(2)` share a head (#5638 review).
                Some(original) if same_alternatives(&original, &pattern_text) => None,
                // The diff pairs an added line with the first adjacent
                // removed line that shares any token, and a qualified enum
                // name is shared by every arm in a multi-line hunk. The
                // pairing is trusted only when the two patterns share an
                // alternative, or the old text is a head cut anchored on
                // this line's unchanged body; otherwise the original is
                // unreadable.
                Some(original) => Some(
                    top_level_alternatives(&original)
                        .map(|original| original.into_iter().map(pattern_head).collect::<Vec<_>>())
                        .filter(|original| {
                            before_head_cut
                                || original.iter().any(|head| {
                                    *head != PatternHead::Opaque && alternatives.contains(head)
                                })
                        }),
                ),
                None => Some(None),
            },
            _ => None,
        };
        let body_change_conditional = changed_from.is_none()
            && probe.after.is_some()
            && probe.before.as_deref().is_some_and(|before| {
                owner
                    .body
                    .lines()
                    .nth(probe.location.line.saturating_sub(owner.start_line))
                    .is_some_and(|current| arm_body_change_is_conditional(current, before))
            });
        // The finding on the removed line holds the old arm in `expression`.
        let old_arm = if probe.after.is_some() {
            probe.before.as_deref()
        } else {
            Some(probe.expression.as_str())
        };
        let body_change = old_arm
            .filter(|_| changed_from.is_none())
            .zip(
                owner
                    .body
                    .lines()
                    .nth(probe.location.line.saturating_sub(owner.start_line)),
            )
            .and_then(|(before, current)| ArmBodyChange::read(owner, current, before));
        let method = owner.item.has_self_param || owner_has_self_parameter(owner);
        let mut local_roots = ["crate", "self", "super", "Self"]
            .map(str::to_string)
            .to_vec();
        let EnclosingMatch {
            scrutinee,
            earlier_patterns,
            reached,
            arms_from_changed,
            match_is_tail,
            result_remapped,
            borrow_ignored,
        } = enclosing_match_reading(
            owner,
            probe.location.line,
            repo_seam_arm_column(probe),
            matches!(changed_from, Some(Some(_))),
            true,
        )?;
        let (scrutinee, arithmetic) = match integer_scrutinee(&scrutinee) {
            Some((name, arithmetic)) => (name.to_string(), Some(arithmetic)),
            None => (scrutinee, None),
        };
        // The first arm from the changed line on is the changed arm itself;
        // the rest are the arms an input that misses it falls through to.
        let (result, changed_body, later) = match arms_from_changed.as_deref() {
            Some([(changed_pattern, changed_body), rest @ ..])
                if same_pattern(changed_pattern, &pattern_text) =>
            {
                (
                    result_value(changed_body),
                    Some(changed_body.to_string()),
                    Some(
                        rest.iter()
                            .map(|(pattern, body)| LaterArm {
                                alternatives: earlier_arm(pattern),
                                result: result_value(body),
                                body: (*body).to_string(),
                            })
                            .collect::<Vec<_>>(),
                    ),
                )
            }
            _ => (None, None, None),
        };
        // Only a head cut says the old text is this arm with its body
        // unchanged and nothing else in the hunk: the diff keeps the whole
        // old line when another arm of the owner changed too, so a whole
        // old line, even with an equal body, never reads as one.
        let original_same_body = before_head_cut;
        let (earlier, earlier_guarded): (Vec<_>, Vec<_>) = earlier_patterns
            .iter()
            .map(|arm| {
                let (pattern, guard) = split_guard(arm);
                (earlier_arm(pattern.trim()), guard.is_some())
            })
            .unzip();
        let field = tuple_scrutinee::scrutinee_parameters(&scrutinee)
            .is_none()
            .then(|| scrutinee.split_once('.'))
            .flatten()
            .map(|(parameter, field)| (parameter.to_string(), field.to_string()));
        if field.is_some()
            && unresolved_parameter_field_selector(probe, owner).as_deref() != Some(&scrutinee)
        {
            return None;
        }
        let mut field_selector = None;
        let mut tuple_types: Vec<Option<String>> = Vec::new();
        let (binding, scrutinee_type, bare_scrutinee_type) = if method
            && matches!(scrutinee.as_str(), "self" | "*self")
        {
            if receiver_may_change(owner) {
                return None;
            }
            let self_type = match &owner.impl_context {
                crate::analysis::facts::FunctionImplContext::Impl { self_type } => {
                    Some(self_type.clone())
                }
                _ => None,
            };
            let bare = self_type
                .as_deref()
                .map(|self_type| self_type.split('<').next().unwrap_or(self_type).trim())
                .filter(|name| is_identifier(name))
                .map(str::to_string);
            (ScrutineeBinding::Receiver, self_type, bare)
        } else if let Some(components) = tuple_scrutinee::scrutinee_parameters(&scrutinee) {
            let parameters = function_parameters(owner);
            let signature = owner.body.lines().next().unwrap_or_default();
            let mut positions = Vec::with_capacity(components.len());
            let mut declared = Vec::with_capacity(components.len());
            for component in &components {
                let name = component.name;
                positions.push((
                    parameters
                        .iter()
                        .position(|candidate| parameter_name(candidate) == name)?,
                    component.projection,
                    component.reference,
                ));
                if component.projection.is_some()
                    && !tuple_scrutinee::parameter_is_tuple(signature, name)
                {
                    return None;
                }
                // #19663: only a plain component records its
                // parameter's declared type; a projected component, a
                // deref/borrow component (whose input #20070 judges
                // without a scrutinee type), and a type written
                // qualified (`remote::Kind`, whose variants a plain
                // scrutinee likewise does not resolve) keep the
                // untyped reading.
                tuple_types.push(
                    if component.projection.is_some() || component.reference.is_some() {
                        None
                    } else {
                        parameter_declaration(owner, name)
                            .and_then(|decl| if decl.qualified { None } else { decl.type_name })
                    },
                );
                // #19663: a deref or borrow component reads its
                // parameter under the same closed forms as a plain
                // `match *p` / `match &p`: never `mut`, a shared
                // reference for a deref, and a by-value parameter whose
                // arms do not see through the borrow for a borrow.
                if let Some(form) = component.reference {
                    let declared = parameter_declaration(owner, name)?;
                    if declared.mutable
                        || !match form {
                            ReferenceForm::Deref => declared.shared_reference,
                            ReferenceForm::Borrow => declared.by_value && borrow_ignored,
                        }
                    {
                        return None;
                    }
                }
                let mutable = parameter_declaration(owner, name)?.mutable;
                if !declared.contains(&(name, mutable)) {
                    declared.push((name, mutable));
                }
            }
            if tuple_scrutinee::parameters_may_change(
                &owner_body_after_signature(owner),
                &scrutinee,
                &declared,
            ) {
                return None;
            }
            (ScrutineeBinding::Tuple(positions), None, None)
        } else {
            let reference = reference_scrutinee::scrutinee_reference(&scrutinee);
            let parameter = reference.map_or_else(
                || {
                    field
                        .as_ref()
                        .map_or(scrutinee.as_str(), |(parameter, _)| parameter.as_str())
                },
                |(_, name)| name,
            );
            let parameters = function_parameters(owner);
            let index = parameters
                .iter()
                .position(|candidate| parameter_name(candidate) == parameter)?;
            let declared = parameter_declaration(owner, parameter)?;
            let may_change = match reference {
                Some((ReferenceForm::Borrow, _)) => parameter_may_change_in(
                    &reference_scrutinee::blank_borrow_scrutinee(
                        &owner_body_after_signature(owner),
                        parameter,
                    ),
                    parameter,
                    declared.mutable,
                ),
                _ => parameter_may_change(owner, parameter, declared.mutable),
            };
            if may_change {
                return None;
            }
            // #19663: `*p` reads a `&T` parameter and `&p` a by-value one
            // whose arms do not see through the borrow; any other
            // declaration leaves the scrutinee unread.
            if let Some((form, _)) = reference
                && (declared.mutable
                    || arithmetic.is_some()
                    || !match form {
                        ReferenceForm::Deref => declared.shared_reference,
                        ReferenceForm::Borrow => declared.by_value && borrow_ignored,
                    })
            {
                return None;
            }
            // Arithmetic is evaluated only on a primitive integer
            // parameter, whose `/` and `%` are the built-in ones.
            if arithmetic.is_some()
                && (declared.qualified
                    || !declared
                        .type_name
                        .as_deref()
                        .is_some_and(|name| INTEGER_TYPES.contains(&name)))
            {
                return None;
            }
            if let Some((_, field)) = &field {
                if declared.mutable || declared.qualified || arithmetic.is_some() {
                    return None;
                }
                let mut selector =
                    FieldSelector::new(field, declared.type_name.as_deref()?, &owner.body)?;
                if let Some(original) = probe.before.as_deref().and_then(arm_pattern_text) {
                    selector.require_original_pattern(&original);
                }
                field_selector = Some(selector);
                (
                    ScrutineeBinding::Parameter(index),
                    Some("Option".to_string()),
                    None,
                )
            } else {
                let bare = declared.type_name.clone().filter(|_| !declared.qualified);
                let binding = match reference {
                    Some((ReferenceForm::Deref, _)) => ScrutineeBinding::DerefParameter(index),
                    None if declared.shared_reference => ScrutineeBinding::SharedParameter(index),
                    _ => ScrutineeBinding::Parameter(index),
                };
                (binding, declared.type_name, bare)
            }
        };
        let self_is_scrutinee_type = match &owner.impl_context {
            crate::analysis::facts::FunctionImplContext::Impl { self_type } => {
                let impl_type = self_type.split('<').next().unwrap_or(self_type).trim();
                is_identifier(impl_type) && bare_scrutinee_type.as_deref() == Some(impl_type)
            }
            _ => false,
        };
        if let crate::analysis::facts::FunctionImplContext::Impl { self_type } = &owner.impl_context
            && let Some(type_name) = self_type
                .split('<')
                .next()
                .and_then(|path| path.rsplit("::").next())
                .map(str::trim)
                .filter(|name| !name.is_empty())
        {
            local_roots.push(type_name.to_string());
        }
        Some(Self {
            alternatives,
            earlier,
            inline_arm: repo_seam_arm_is_inline(probe, owner),
            earlier_guarded,
            pattern_text,
            scrutinee,
            scrutinee_type,
            bare_scrutinee_type,
            self_is_scrutinee_type,
            declared_variants: None,
            uncased_inputs_trusted: true,
            qualified_inputs_trusted: true,
            binding,
            field_selector,
            arithmetic,
            owner: owner.name.clone(),
            method,
            method_forms: None,
            reached,
            changed_from,
            result,
            changed_body,
            later,
            original_same_body,
            pattern_only_sole_match_diff,
            match_is_tail,
            result_remapped,
            body_change_conditional,
            body_change,
            local_roots,
            owner_file: owner.file.clone(),
            test_imports: None,
            test_scopes: std::collections::BTreeMap::new(),
            module_names: std::sync::Arc::default(),
            test_sources: std::collections::BTreeMap::new(),
            tuple_namespace_verified: std::collections::BTreeSet::new(),
            tuple_variants: vec![None; tuple_types.len()],
            tuple_inputs_trusted: vec![true; tuple_types.len()],
            tuple_types,
            constant_sources: std::collections::BTreeMap::new(),
            pattern_pins: std::collections::BTreeMap::new(),
            lent_selections: std::collections::BTreeSet::new(),
        })
    }

    /// #18029: also read the UFCS call `Type::owner(&value, ..)` and a
    /// call-expression receiver (`Type::new(..).owner(..)`) of a method
    /// owner whose impl type is `entry_type`. The caller must establish the
    /// receiver's identity itself (`receivers_are_entry_type`); the reading
    /// alone ties neither form to the type.
    pub(in crate::analysis) fn with_method_call_forms(mut self, entry_type: &str) -> Self {
        if self.method {
            self.method_forms = Some(entry_type.to_string());
        }
        self
    }

    /// Reads the workspace around the owner and its related tests:
    /// - each workspace package, in manifest and crate-identifier form,
    ///   becomes a path root of a free owner call;
    /// - a binding pattern whose name the owner's file may resolve to a
    ///   constant (a `const`/`static` of that name, an import binding it,
    ///   or a glob import of a module) becomes unreadable, since Rust
    ///   compares such a pattern by value;
    /// - each related test file's imports are kept for bare variant inputs.
    pub(in crate::analysis) fn in_workspace<'a>(
        mut self,
        index: &crate::analysis::rust_index::RustIndex,
        test_files: impl IntoIterator<Item = &'a std::path::Path>,
    ) -> Self {
        self = self.with_workspace_packages(&index.package_names);
        self.module_names = workspace_names::uppercase_modules(index);
        let owner_source = index
            .files()
            .get(&self.owner_file)
            .map(|facts| facts.source.clone());
        if let Some(field) = &mut self.field_selector {
            let source = owner_source.as_deref().filter(|_| {
                index
                    .files()
                    .get(&self.owner_file)
                    .is_some_and(|facts| !facts.used_lexical_fallback)
            });
            // Rebinding into absent or fallback facts must clear prior admission.
            field.admit_source(source.unwrap_or_default());
        }
        self.demote_constant_bindings(owner_source.as_deref());
        let declared = self.bare_scrutinee_type.as_deref().and_then(|type_name| {
            owner_source
                .as_deref()
                .and_then(|source| declared_enum_variants(source, type_name, &self.owner))
                .or_else(|| imported_enum_variants(index, &self.owner_file, type_name, &self.owner))
        });
        // #19663: resolve each tuple component's enum the same way, so a
        // qualified component input (`Kind::Beta`) can be read against the
        // type of the parameter at that position.
        self.tuple_variants = self
            .tuple_types
            .iter()
            .map(|type_name| {
                type_name.as_deref().and_then(|type_name| {
                    owner_source
                        .as_deref()
                        .and_then(|source| declared_enum_variants(source, type_name, &self.owner))
                        .or_else(|| {
                            imported_enum_variants(index, &self.owner_file, type_name, &self.owner)
                        })
                })
            })
            .collect();
        self.resolve_uncased_variants(declared);
        let mut imports = std::collections::BTreeMap::new();
        let mut parent_cache = ParentCache::default();
        for file in test_files {
            if file != self.owner_file
                && let Some(field) = &mut self.field_selector
            {
                // Imported record/type identity is outside this bounded slice.
                field.admit_source("");
            }
            if let Some(facts) = index.files().get(file) {
                if file != self.owner_file
                    && let Some(type_name) = &self.bare_scrutinee_type
                    && test_file_may_rebind(&facts.source, type_name, &self.local_roots)
                {
                    self.uncased_inputs_trusted = false;
                    if test_file_names_type(&facts.source, type_name) {
                        self.qualified_inputs_trusted = false;
                    }
                }
                // #19663: the same rebinding distrust per tuple component
                // type: a test file that may bind `Kind` itself (a struct
                // with an associated constant) leaves a qualified or
                // uncased input at that position unreadable.
                if file != self.owner_file {
                    for (index, type_name) in self.tuple_types.iter().enumerate() {
                        if let Some(type_name) = type_name
                            && test_file_may_rebind(&facts.source, type_name, &self.local_roots)
                        {
                            self.tuple_inputs_trusted[index] = false;
                        }
                    }
                }
                imports
                    .entry(file.to_path_buf())
                    .or_insert_with(|| parent_scope::plain_use_paths(&facts.source));
                if self.bare_scrutinee_type.is_some() && !self.test_scopes.contains_key(file) {
                    let is_owner_file = file == self.owner_file;
                    let macro_binds =
                        |name: &str| workspace_names::macro_may_bind_constant(index, name);
                    let scopes =
                        TestFileScopes::read(&facts.source, is_owner_file, &macro_binds, |depth| {
                            mounted_modules(index, file, depth, &mut parent_cache)
                        });
                    self.test_scopes.insert(file.to_path_buf(), scopes);
                }
                if facts.source.contains("const") || facts.source.contains("static") {
                    self.constant_sources
                        .entry(file.to_path_buf())
                        .or_insert_with(|| std::sync::Arc::clone(&facts.source));
                }
                if facts.source.contains("contains(&") {
                    self.test_sources
                        .entry(file.to_path_buf())
                        .or_insert_with(|| std::sync::Arc::clone(&facts.source));
                }
            }
            if matches!(self.binding, ScrutineeBinding::Tuple(_))
                && crate::analysis::classifier::assertion_namespace_verified(
                    index,
                    &self.owner_file,
                    file,
                )
            {
                self.tuple_namespace_verified.insert(file.to_path_buf());
            }
        }
        self.test_imports = Some(imports);
        self
    }

    fn with_workspace_packages(
        mut self,
        package_names: &std::collections::BTreeSet<String>,
    ) -> Self {
        for name in package_names {
            self.local_roots.push(name.clone());
            self.local_roots.push(name.replace('-', "_"));
        }
        self
    }

    fn demote_constant_bindings(&mut self, owner_source: Option<&str>) {
        // An item macro (`def_const!(p);`) may declare a constant the
        // pattern name then resolves to (#7863), so a file with one reads
        // every bare binding as unreadable.
        let macro_may_declare = owner_source
            .is_some_and(|source| may_declare_items_in_owner_scope(source, &self.owner));
        let module_names = std::sync::Arc::clone(&self.module_names);
        let resolves = |name: &str| {
            macro_may_declare
                || owner_source
                    .is_none_or(|source| may_name_constant_among(source, name, &module_names))
        };
        // #18857: a bare CamelCase name (`Zero =>`) is a constant pattern,
        // compared by value, when a constant of that name is in scope.
        let bare_resolves = |name: &str| {
            constant_name::bare_name_may_be_constant(
                owner_source,
                name,
                macro_may_declare,
                &module_names,
            )
        };
        let demote = |heads: &mut Vec<PatternHead>| {
            for head in heads.iter_mut() {
                tuple_scrutinee::for_each_head(head, &mut |head| {
                    let constant = match head {
                        PatternHead::Binding(name) => resolves(name),
                        PatternHead::Variant {
                            name, bare: true, ..
                        } => bare_resolves(name),
                        _ => false,
                    };
                    if constant {
                        *head = PatternHead::Opaque;
                    }
                });
            }
        };
        demote(&mut self.alternatives);
        self.earlier.iter_mut().flatten().for_each(demote);
        if let Some(Some(original)) = &mut self.changed_from {
            demote(original);
        }
        for arm in self.later.iter_mut().flatten() {
            if let Some(alternatives) = &mut arm.alternatives {
                demote(alternatives);
            }
        }
    }

    /// Reads each uncased name (`Kind::A`) as a variant or as unreadable,
    /// from the enum the owner's file declares (#7543).
    fn resolve_uncased_variants(&mut self, declared: Option<std::collections::BTreeSet<String>>) {
        self.declared_variants = declared;
        let resolve = |heads: &mut Vec<PatternHead>, selector: &Self| {
            for head in heads.iter_mut() {
                if let PatternHead::Tuple(components) = head {
                    for (index, component) in components.iter_mut().enumerate() {
                        let taken = std::mem::replace(component, PatternHead::Opaque);
                        *component = selector.resolve_tuple_component(taken, index);
                    }
                } else {
                    tuple_scrutinee::for_each_head(head, &mut |head| {
                        *head = selector.resolve_head(std::mem::replace(head, PatternHead::Opaque));
                    });
                }
            }
        };
        let mut alternatives = std::mem::take(&mut self.alternatives);
        resolve(&mut alternatives, self);
        self.alternatives = alternatives;
        let mut earlier = std::mem::take(&mut self.earlier);
        earlier
            .iter_mut()
            .flatten()
            .for_each(|arm| resolve(arm, self));
        self.earlier = earlier;
        let mut changed_from = self.changed_from.take();
        if let Some(Some(original)) = &mut changed_from {
            resolve(original, self);
        }
        self.changed_from = changed_from;
        // Later arms decide where a moved input lands (#7670).
        let mut later = self.later.take();
        later
            .iter_mut()
            .flatten()
            .filter_map(|arm| arm.alternatives.as_mut())
            .for_each(|arm| resolve(arm, self));
        self.later = later;
    }

    /// An uncased pattern name becomes a `Variant` when its qualifier names
    /// the scrutinee's type (by name, or `Self` in that type's own impl) and
    /// the owner's file declares that enum with the name, and `Opaque`
    /// otherwise. A CamelCase pattern whose path may lead to a constant is
    /// `Opaque` too. Every other head passes through unchanged.
    fn resolve_head(&self, head: PatternHead) -> PatternHead {
        let head = self.without_constant_path(
            head,
            self.bare_scrutinee_type.as_deref(),
            self.declared_variants.as_ref(),
        );
        let PatternHead::UncasedVariant {
            qualifier,
            name,
            irrefutable,
        } = head
        else {
            return head;
        };
        let names_scrutinee_type = if qualifier == "Self" {
            self.self_is_scrutinee_type
        } else {
            self.bare_scrutinee_type.as_deref() == Some(qualifier.as_str())
        };
        if names_scrutinee_type
            && self
                .declared_variants
                .as_ref()
                .is_some_and(|variants| variants.contains(&name))
        {
            PatternHead::Variant {
                name,
                irrefutable,
                bare: false,
                path: None,
                literals: None,
            }
        } else {
            PatternHead::Opaque
        }
    }

    /// `Opaque` for a payload-free pattern that may name a constant, which
    /// Rust compares by value (#20056): the scrutinee's enum is known to have
    /// no such variant (`ns::Consts::Zed`, or an associated `Kind::Zed`), or
    /// the path goes through a module (`consts::Beta`). Any other head is
    /// returned as it is.
    fn without_constant_path(
        &self,
        head: PatternHead,
        scrutinee_type: Option<&str>,
        declared: Option<&std::collections::BTreeSet<String>>,
    ) -> PatternHead {
        let PatternHead::Variant {
            name,
            path: Some(path),
            ..
        } = &head
        else {
            return head;
        };
        let owner = path.rsplit("::").next().unwrap_or(path);
        let through_module = self.names_module(owner)
            || owner.starts_with(|ch: char| ch.is_ascii_lowercase())
                && Some(owner) != scrutinee_type;
        if through_module
            || Self::bare_is_variant_for(scrutinee_type, declared, name) == Some(false)
        {
            PatternHead::Opaque
        } else {
            head
        }
    }

    /// #19663: an uncased tuple component (`Kind::A` at a `Kind` position)
    /// resolves like a plain scrutinee of that component's type.
    fn resolve_tuple_component(&self, head: PatternHead, index: usize) -> PatternHead {
        if let PatternHead::Tuple(components) = head {
            return PatternHead::Tuple(
                components
                    .into_iter()
                    .map(|component| self.resolve_head(component))
                    .collect(),
            );
        }
        let head = self.without_constant_path(
            head,
            self.tuple_types.get(index).and_then(|ty| ty.as_deref()),
            self.tuple_variants
                .get(index)
                .and_then(|variants| variants.as_ref()),
        );
        let PatternHead::UncasedVariant {
            qualifier,
            name,
            irrefutable,
        } = head
        else {
            return head;
        };
        let type_matches =
            self.tuple_types.get(index).and_then(|ty| ty.as_deref()) == Some(qualifier.as_str());
        if type_matches
            && self
                .tuple_variants
                .get(index)
                .and_then(|variants| variants.as_ref())
                .is_some_and(|variants| variants.contains(&name))
        {
            PatternHead::Variant {
                name,
                irrefutable,
                bare: false,
                path: None,
                literals: None,
            }
        } else {
            PatternHead::Opaque
        }
    }

    /// Whether a bare name is a variant of a type given its declared
    /// variants, or of a prelude `Option`/`Result` type.
    fn bare_is_variant_for(
        type_name: Option<&str>,
        declared: Option<&std::collections::BTreeSet<String>>,
        name: &str,
    ) -> Option<bool> {
        if let Some(variants) = declared {
            return Some(variants.contains(name));
        }
        match type_name {
            Some("Option") => Some(matches!(name, "Some" | "None")),
            Some("Result") => Some(matches!(name, "Ok" | "Err")),
            _ => None,
        }
    }

    /// #19663: a tuple input judged component by component against each
    /// component parameter's declared type. A qualified variant
    /// (`Kind::Beta`, `demo::Kind::Beta` from a workspace root) or a bare
    /// variant of that type reads as a variant; a qualified name of any
    /// other type, or a bare name that is no variant of the type, stays
    /// unreadable, as do non-prelude components without a known type.
    fn tuple_input_typed(&self, input: &str) -> PatternHead {
        let Some(entries) = tuple_scrutinee::components_of(input) else {
            return PatternHead::Opaque;
        };
        // Prelude and literal components keep the untyped tuple reading;
        // only a component it leaves unreadable is tried against the
        // component parameter's declared type.
        let PatternHead::Tuple(base) = tuple_scrutinee::tuple_input(input) else {
            return PatternHead::Opaque;
        };
        PatternHead::Tuple(
            entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| {
                    if base
                        .get(index)
                        .is_some_and(|head| *head != PatternHead::Opaque)
                    {
                        return base[index].clone();
                    }
                    let head = input_head(entry);
                    let type_name = self.tuple_types.get(index).and_then(|ty| ty.as_deref());
                    let declared = self
                        .tuple_variants
                        .get(index)
                        .and_then(|variants| variants.as_ref());
                    // A test file that may bind the component's type name
                    // itself leaves a qualified or uncased input at this
                    // position unreadable (#7620 distrust, as for a plain
                    // scrutinee).
                    let trusted = self
                        .tuple_inputs_trusted
                        .get(index)
                        .copied()
                        .unwrap_or(false);
                    let readable = match &head {
                        PatternHead::Literal(_) => true,
                        PatternHead::Variant { name, bare, .. } if *bare => {
                            tuple_scrutinee::is_prelude_variant(name)
                                || Self::bare_is_variant_for(type_name, declared, name)
                                    == Some(true)
                        }
                        PatternHead::Variant { name, .. } => {
                            trusted
                                && type_name.is_some()
                                && input_qualifier(entry) == type_name
                                && declared.is_some_and(|variants| variants.contains(name))
                                && input_path_root(entry).is_none_or(|root| {
                                    self.local_roots.iter().any(|local| local == root)
                                })
                        }
                        PatternHead::UncasedVariant {
                            qualifier, name, ..
                        } => {
                            trusted
                                && type_name == Some(qualifier.as_str())
                                && declared.is_some_and(|variants| variants.contains(name.as_str()))
                                && input_path_root(entry).is_none_or(|root| {
                                    self.local_roots.iter().any(|local| local == root)
                                })
                        }
                        _ => false,
                    };
                    if readable {
                        match head {
                            PatternHead::UncasedVariant {
                                name, irrefutable, ..
                            } => PatternHead::Variant {
                                name,
                                irrefutable,
                                bare: false,
                                path: None,
                                literals: None,
                            },
                            head => head,
                        }
                    } else {
                        PatternHead::Opaque
                    }
                })
                .collect(),
        )
    }

    /// Whether an input's leading name may resolve outside the scrutinee's
    /// type in this test's file. For a bare variant (`LowerCase`) or a
    /// type-qualified one (`RenameRule::LowerCase`), an import that binds
    /// that name is ambiguous when it renames an item to it, roots outside
    /// the workspace (`use other_crate::RenameRule;`), or, for a bare
    /// variant, comes through another type; so is a glob of another type's
    /// variants, or of the scrutinee type's name from outside the
    /// workspace. A file whose imports were not read is ambiguous.
    fn input_import_ambiguous(&self, test: &TestSummary, input: &str) -> bool {
        if self.test_imports.is_none() {
            return false;
        }
        if matches!(self.binding, ScrutineeBinding::Tuple(_)) {
            return tuple_scrutinee::components_of(input).is_none_or(|components| {
                components.iter().enumerate().any(|(index, component)| {
                    self.input_import_ambiguous_one(test, component, Some(index))
                })
            });
        }
        self.input_import_ambiguous_one(test, input, None)
    }

    /// Whether the workspace gives this path segment to a module, whatever
    /// its spelling suggests (#20056).
    fn names_module(&self, segment: &str) -> bool {
        self.module_names
            .contains(segment.strip_prefix("r#").unwrap_or(segment))
    }

    fn input_import_ambiguous_one(
        &self,
        test: &TestSummary,
        input: &str,
        tuple_index: Option<usize>,
    ) -> bool {
        let Some(test_imports) = &self.test_imports else {
            return false;
        };
        let (PatternHead::Variant { name, .. } | PatternHead::UncasedVariant { name, .. }) =
            input_head(input)
        else {
            return false;
        };
        // `Kind::Beta` where the workspace has a module named `Kind` may be
        // that module's constant (#20056).
        if input_qualifier(input).is_some_and(|segment| self.names_module(segment)) {
            return true;
        }
        // #19656: a bare input named by a `const`/`static` in the test's
        // file (or the owner's, which a `use super::*` brings in) is that
        // constant, compared by value, even when a variant shares its name:
        // the item shadows a glob-imported variant.
        if input_qualifier(input).is_none()
            && [&test.file, &self.owner_file].into_iter().any(|file| {
                self.constant_sources
                    .get(file)
                    .is_some_and(|source| declares_constant(source, &name))
            })
        {
            return true;
        }
        let bare = input_qualifier(input).is_none();
        let mut imported_as_variant = false;
        if bare && let Some(paths) = test_imports.get(&test.file) {
            // The file imports the name as a variant of the scrutinee's type
            // (`use demo::Kind::*`, `use demo::Kind::Beta`): a module glob
            // bringing a same-named constant too would not compile.
            let scrutinee_type = tuple_index.map_or(self.bare_scrutinee_type.as_deref(), |index| {
                self.tuple_types.get(index).and_then(|ty| ty.as_deref())
            });
            let imports_as_variant = |import: &UsePath| {
                let mut segments = import.path.rsplit("::");
                let last = segments.next().unwrap_or("");
                import.alias.is_none()
                    && (last == "*" || last == name)
                    && scrutinee_type.is_some()
                    && segments
                        .next()
                        .filter(|segment| !self.names_module(segment))
                        == scrutinee_type
            };
            // #19659: only an import whose scope holds the test counts.
            let scopes = self.test_scopes.get(&test.file);
            let as_variant = match scopes
                .and_then(|scopes| scopes.imports_in_scope(test.start_line, test.end_line))
            {
                Some(mut scoped) => scoped.any(imports_as_variant),
                None => paths.iter().any(imports_as_variant),
            };
            imported_as_variant = as_variant;
            let module_glob = |with_super: bool| {
                paths.iter().any(|import| {
                    let mut segments = import.path.rsplit("::");
                    segments.next() == Some("*")
                        && import.alias.is_none()
                        && (with_super || import.path != "super::*")
                        && !segments.next().is_some_and(|segment| {
                            is_variant_name(segment) && !self.names_module(segment)
                        })
                })
            };
            let bare_is_variant = tuple_index.map_or_else(
                || self.bare_input_is_variant(&name),
                |index| {
                    Self::bare_is_variant_for(
                        self.tuple_types.get(index).and_then(|ty| ty.as_deref()),
                        self.tuple_variants
                            .get(index)
                            .and_then(|variants| variants.as_ref()),
                        &name,
                    )
                },
            );
            let declared_is_some = tuple_index.map_or(self.declared_variants.is_some(), |index| {
                self.tuple_variants
                    .get(index)
                    .is_some_and(|variants| variants.is_some())
            });
            let refused = match bare_is_variant {
                // Unknown variants (an alias such as `type Opt =
                // Option<u32>`): a module glob may bring a constant of the
                // input's name from any file (#19656 review). A tuple
                // scrutinee records no component type, so a prelude
                // variant there (`Some(0)`, `None`) keeps the reading a
                // plain `Option`/`Result` scrutinee gives it.
                None => {
                    !(matches!(self.binding, ScrutineeBinding::Tuple(_))
                        && matches!(name.as_str(), "Some" | "None" | "Ok" | "Err"))
                        && module_glob(true)
                }
                // A known variant name reaching the test through a module
                // glob may be a constant instead (`use demo::consts::*` with
                // `pub const Beta: Kind = Kind::Alpha`). The owner's own
                // module (`use super::*`) is read above.
                Some(true) => {
                    (declared_is_some && module_glob(false))
                        || scopes.is_some_and(|scopes| {
                            scopes.parent_binds_outside_enum(
                                test.start_line,
                                test.end_line,
                                &ParentQuery {
                                    name: &name,
                                    scrutinee_type,
                                    module_glob_counts: declared_is_some && PARENT_MODULE_GLOB,
                                    module_names: &self.module_names,
                                },
                            )
                        })
                }
                Some(false) => false,
            };
            if refused && !as_variant {
                return true;
            }
        }
        let lead = match input_qualifier(input) {
            Some(_) if input_path_root(input).is_some() => return false,
            Some(qualifier) => qualifier.to_string(),
            None => name,
        };
        let Some(paths) = test_imports.get(&test.file) else {
            return true;
        };
        let scrutinee_type = tuple_index.map_or(self.scrutinee_type.as_deref(), |index| {
            self.tuple_types.get(index).and_then(|ty| ty.as_deref())
        });
        let local_root = |path: &str| {
            let root = path.split("::").next().unwrap_or("");
            Some(root) == scrutinee_type || self.local_roots.iter().any(|local| local == root)
        };
        paths.iter().any(|import| {
            let mut segments = import.path.rsplit("::");
            let last = segments.next().unwrap_or("");
            let parent = segments.next();
            // `use demo::ns::Kind::Beta` through a module named like the enum
            // imports whatever that module calls `Beta` (#20056). A glob of
            // the module does not override the enum's own import.
            if bare
                && import.alias.is_none()
                && parent.is_some_and(|segment| self.names_module(segment))
            {
                return if last == "*" {
                    !imported_as_variant
                } else {
                    last == lead
                };
            }
            match &import.alias {
                Some(alias) => *alias == lead,
                None if last == "*" => {
                    bare && parent.is_some_and(is_variant_name)
                        && (parent != scrutinee_type || !local_root(&import.path))
                }
                None if last != lead => false,
                None if !local_root(&import.path) => true,
                None => bare && (scrutinee_type.is_none() || parent != scrutinee_type),
            }
        })
    }

    /// Whether the arm's value is consumed before it is the owner's return
    /// value (#12143): no assertion about the owner's result confirms it.
    ///
    /// Also when the diff changed a part of the arm's one-line body that the
    /// selected arm may not evaluate (#17871): the input shows the arm ran,
    /// not that the changed branch did.
    pub(in crate::analysis) fn result_remapped(&self) -> bool {
        self.result_remapped || self.body_change_conditional
    }

    /// Whether the enclosing `match` is the owner body's tail expression, so
    /// the arm's result is the owner's return value.
    pub(in crate::analysis) fn match_is_tail(&self) -> bool {
        self.match_is_tail
    }

    /// Whether the test binds an owner call's result (`let expected =
    /// reason(None);`): that value may stand on the expected side of an
    /// assertion and move with the arm, so no assertion in the test
    /// confirms a selection.
    pub(in crate::analysis) fn binds_owner_result(&self, test: &TestSummary) -> bool {
        let masked = mask_comments_and_strings(&test.body);
        masked.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("let ")
                && line
                    .find('=')
                    .is_some_and(|eq| !whole_word_offsets(&line[eq..], &self.owner).is_empty())
        })
    }

    /// The scrutinee as the owner's `match` names it (`x`, `self`).
    pub(in crate::analysis) fn scrutinee(&self) -> &str {
        &self.scrutinee
    }

    /// The direct-record extension must use shared execution admission before
    /// pairing an assertion with a selected field input. Unsupported legacy
    /// field inputs retain their existing limitation evidence.
    pub(in crate::analysis) fn field_oracle_needs_admission(&self) -> bool {
        self.field_selector
            .as_ref()
            .is_some_and(FieldSelector::source_is_admitted)
    }

    /// The arm pattern as written, without the `=>`.
    pub(in crate::analysis) fn pattern_text(&self) -> &str {
        &self.pattern_text
    }

    /// #22314: the diff only extended this arm's pattern, the body is
    /// unchanged, and a later catch-all arm still returns the same error
    /// value as this arm, so routing newly covered inputs through this arm
    /// does not change the error result.
    pub(in crate::analysis) fn pattern_only_edit_shares_fallback_error(&self) -> bool {
        let Some(Some(_)) = self.changed_from.as_ref() else {
            return false;
        };
        if !self.pattern_only_sole_match_diff || !self.original_same_body || !self.match_is_tail {
            return false;
        }
        let Some(later_arms) = self.later.as_ref() else {
            return false;
        };
        let Some(changed_body) = self.changed_body.as_deref() else {
            return false;
        };
        for arm in later_arms {
            if later_arm_is_fallback_catch_all(&arm.alternatives) {
                return arm_bodies_share_error(changed_body, &arm.body);
            }
            if arm.alternatives.is_none() || !arm_bodies_share_error(changed_body, &arm.body) {
                return false;
            }
        }
        false
    }

    /// Whether either compared operand of an `assert_eq!` is exactly a
    /// direct owner call whose scrutinee input selects this arm.
    /// Diagnostic arguments and every other assertion shape never select.
    /// An `assert_ne!` never does: `assert_ne!(reason(None), 2)` passes
    /// whether the arm yields 0 or 1, so selecting the arm shows nothing.
    pub(in crate::analysis) fn assertion_selects(&self, assertion_text: &str) -> bool {
        // Any `*assert_ne` (`debug_assert_ne!`, `prop_assert_ne!`) too.
        if mask_comments_and_strings(assertion_text).contains("assert_ne") {
            return false;
        }
        let Some(operands) = assertion_comparison_operands(assertion_text) else {
            return false;
        };
        // An expected side that names the owner (`assert_eq!(reason(None),
        // (reason(None)))`) moves with the arm, so the comparison may hold
        // whatever the arm yields.
        if operands.iter().all(|operand| {
            !whole_word_offsets(&mask_comments_and_strings(operand), &self.owner).is_empty()
        }) {
            return false;
        }
        operands.iter().any(|operand| self.operand_selects(operand))
    }

    /// Whether `operand` is exactly a direct owner call whose scrutinee
    /// input selects this arm.
    fn operand_selects(&self, operand: &str) -> bool {
        let operand = operand.trim();
        owner_calls_in(operand, &self.owner, self.method, &self.local_roots, None)
            .into_iter()
            .any(|call| {
                call.span == (0, operand.len())
                    && self.call_input_text(&call).is_some_and(|input| {
                        self.judge(&input) == ArmSelection::Selects
                            && !self
                                .body_change
                                .as_ref()
                                .is_some_and(|change| change.agrees(&input, &call.arguments))
                    })
            })
    }

    /// RIPR-SPEC-0229 (#6616): keeps each related test's admitted exact pattern
    /// pins (`assert_matches!(owner("q"), Err(E::Unknown))` through a
    /// verified local macro), as `admitted` reads them.
    pub(in crate::analysis) fn with_pattern_pins<'a>(
        mut self,
        tests: impl IntoIterator<Item = &'a TestSummary>,
        admitted: impl Fn(&TestSummary, &crate::analysis::facts::OracleFact) -> Option<String>,
    ) -> Self {
        for test in tests {
            for assertion in &test.assertions {
                if let Some(value) = admitted(test, assertion) {
                    self.pattern_pins.insert(
                        (
                            test.file.clone(),
                            test.start_line,
                            test.name.clone(),
                            assertion.line,
                            assertion.text.clone(),
                        ),
                        value,
                    );
                }
            }
        }
        self
    }

    /// Whether `assertion` is an admitted exact pattern pin whose value
    /// operand is exactly a direct owner call selecting this arm. A pattern
    /// names no call, so its expected side cannot move with the arm.
    pub(in crate::analysis) fn pattern_pin_selects(
        &self,
        test: &TestSummary,
        assertion: &crate::analysis::facts::OracleFact,
    ) -> bool {
        // Most selectors carry no pins; skip building the owned key.
        if self.pattern_pins.is_empty() {
            return false;
        }
        self.pattern_pins
            .get(&(
                test.file.clone(),
                test.start_line,
                test.name.clone(),
                assertion.line,
                assertion.text.clone(),
            ))
            .is_some_and(|value| self.operand_selects(value))
    }

    /// RIPR-SPEC-0229 decision 5: keeps each related test's admitted
    /// assertion borrowed from a check helper (#6482) that selects this arm
    /// through the helper's parameters, as `loan` lends them.
    pub(in crate::analysis) fn with_helper_loans<'a>(
        mut self,
        tests: impl IntoIterator<Item = &'a TestSummary>,
        syntax: &super::OwnerPinSyntax,
        index: &super::super::rust_index::RustIndex,
    ) -> Self {
        for test in tests {
            for assertion in &test.assertions {
                if let Some(loan) = syntax.helper_loan(test, assertion, index)
                    && super::helper_pins_owner_call(
                        &loan.helper,
                        &mask_comments_and_strings(&test.body),
                        &self.owner,
                    )
                    && self.loan_selects(test, &assertion.text, &loan)
                {
                    self.lent_selections.insert((
                        test.file.clone(),
                        test.start_line,
                        test.name.clone(),
                        assertion.line,
                        assertion.text.clone(),
                    ));
                }
            }
        }
        self
    }

    /// RIPR-SPEC-0229 decision 7: keeps each related test's `assert_eq!`
    /// whose compared operand is exactly a direct owner call fed by a
    /// column of a constant-row `for` table (#5328), when some row's cell
    /// selects this arm. The loop runs the assertion once per row, so that
    /// row's call is a selecting call with an exact oracle on its result.
    pub(in crate::analysis) fn with_table_rows<'a>(
        mut self,
        tests: impl IntoIterator<Item = &'a TestSummary>,
    ) -> Self {
        for test in tests {
            for assertion in &test.assertions {
                if self.table_row_selects(test, &assertion.text, assertion.line) {
                    self.lent_selections.insert((
                        test.file.clone(),
                        test.start_line,
                        test.name.clone(),
                        assertion.line,
                        assertion.text.clone(),
                    ));
                }
            }
        }
        self
    }

    fn table_row_selects(&self, test: &TestSummary, assertion_text: &str, line: usize) -> bool {
        let Some(operands) = self.exact_operands(assertion_text) else {
            return false;
        };
        operands.iter().any(|operand| {
            let operand = operand.trim();
            owner_calls_in(operand, &self.owner, self.method, &self.local_roots, None)
                .into_iter()
                .filter(|call| call.span == (0, operand.len()))
                .filter_map(|call| self.call_input(&call))
                .map(str::trim)
                .filter(|input| is_identifier(input) && runs_in_table_loop(test, line, input))
                .filter_map(|input| {
                    crate::analysis::syntax::constant_table_column(&test.body, input).or_else(
                        || {
                            self.test_sources.get(&test.file).and_then(|source| {
                                crate::analysis::syntax::skipping_table_column(
                                    &test.body, input, source,
                                )
                            })
                        },
                    )
                })
                .any(|cells| {
                    cells.iter().any(|cell| {
                        !self.input_import_ambiguous(test, cell)
                            && self.judge(cell) == ArmSelection::Selects
                    })
                })
        })
    }

    /// The compared operands of an `assert_eq!` that may confirm a
    /// selection: never an `assert_ne!` form, and never one whose every
    /// operand names the owner, since that expected side moves with the arm.
    fn exact_operands<'t>(&self, assertion_text: &'t str) -> Option<[&'t str; 2]> {
        if mask_comments_and_strings(assertion_text).contains("assert_ne") {
            return None;
        }
        let operands = assertion_comparison_operands(assertion_text)?;
        if operands.iter().all(|operand| {
            !whole_word_offsets(&mask_comments_and_strings(operand), &self.owner).is_empty()
        }) {
            return None;
        }
        Some(operands)
    }

    /// Whether `assertion` selects this arm through inputs lent from
    /// outside the owner call: a check helper's literals
    /// (`with_helper_loans`) or a constant-row table's cells
    /// (`with_table_rows`).
    pub(in crate::analysis) fn lent_selects(
        &self,
        test: &TestSummary,
        assertion: &crate::analysis::facts::OracleFact,
    ) -> bool {
        !self.lent_selections.is_empty()
            && self.lent_selections.contains(&(
                test.file.clone(),
                test.start_line,
                test.name.clone(),
                assertion.line,
                assertion.text.clone(),
            ))
    }

    /// `fn check(suit: char, want: &str) { assert_eq!(suit_color(suit),
    /// want); }` called as `check('S', "black")` compares
    /// `suit_color('S')`: the helper's compared operand is exactly a direct
    /// owner call whose scrutinee argument is one of the helper's plain,
    /// never-rebound parameters, the expected side does not name the owner,
    /// and some eager call to the helper, on a line holding only calls of
    /// that same text, passes only
    /// scalar literals and fills that parameter with an input selecting
    /// this arm. That call runs the helper's assertion on its own owner
    /// call, so it is a selecting call with an exact oracle on its result.
    fn loan_selects(&self, test: &TestSummary, assertion_text: &str, loan: &HelperLoan) -> bool {
        if loan.parameters.is_empty() {
            return false;
        }
        let Some(operands) = self.exact_operands(assertion_text) else {
            return false;
        };
        let Some(position) = operands.iter().find_map(|operand| {
            let operand = operand.trim();
            owner_calls_in(operand, &self.owner, self.method, &self.local_roots, None)
                .into_iter()
                .find(|call| call.span == (0, operand.len()))
                .and_then(|call| self.call_input(&call))
                .and_then(|input| loan.parameters.iter().position(|name| name == input.trim()))
        }) else {
            return false;
        };
        loan.call_lines.iter().any(|line| {
            if crate::analysis::extract::line_at_call_budget(test.calls.iter(), *line) {
                return false;
            }
            let mut on_line = test.calls.iter().filter(|call| call.line == *line);
            let Some(helper_call) = on_line.next() else {
                return false;
            };
            if helper_call.name != loan.name
                || on_line.any(|call| call.name != loan.name || call.text != helper_call.text)
            {
                return false;
            }
            loan_call_literals(&helper_call.text, &loan.name).is_some_and(|literals| {
                literals.len() == loan.parameters.len()
                    && literals.get(position).is_some_and(|input| {
                        !self.input_import_ambiguous(test, input)
                            && self.judge(input) == ArmSelection::Selects
                    })
            })
        })
    }

    /// Whether the test names the owner at all. A test that reaches the
    /// owner only through other functions passes no input this selector
    /// reads, so selection has nothing to outrank there (#6297). An alias
    /// the test's file imports the owner under (`use m::flip as f;`) is a
    /// mention, and so is anything in a file whose imports were not read.
    pub(in crate::analysis) fn mentioned_by(&self, test: &TestSummary) -> bool {
        let body = body_without_own_name(test, &self.owner);
        if !whole_word_offsets(&mask_comments_and_strings(&body), &self.owner).is_empty() {
            return true;
        }
        let Some(test_imports) = &self.test_imports else {
            return false;
        };
        test_imports.get(&test.file).is_none_or(|paths| {
            paths.iter().any(|import| {
                import.alias.is_some() && import.path.rsplit("::").next() == Some(&self.owner)
            })
        })
    }

    /// #17419: whether `test` sits in a file whose bare assertion macros
    /// were not verified for a tuple scrutinee (`tuple_namespace_verified`).
    /// Its calls are then unreadable: an inherited `assert_eq!` may observe
    /// nothing, so selection must not certify the arm through it.
    fn tuple_namespace_unverified(&self, test: &TestSummary) -> bool {
        matches!(self.binding, ScrutineeBinding::Tuple(_))
            && !self.tuple_namespace_verified.contains(&test.file)
    }

    /// Every direct owner call in a test body, judged against this arm.
    /// `None` when the body names the owner anywhere other than a call
    /// this module can read (a function pointer, a multi-line call, a
    /// differently shaped call), since such a use may select any arm.
    pub(in crate::analysis) fn observed_inputs(
        &self,
        test: &TestSummary,
    ) -> Option<ObservedArmInputs> {
        if self.tuple_namespace_unverified(test) {
            return None;
        }
        let body = body_without_own_name(test, &self.owner);
        let masked = mask_comments_and_strings(&body);
        let mentions = whole_word_offsets(&masked, &self.owner);
        if mentions.is_empty() {
            return None;
        }
        // A nested `fn` of the owner's name is what a bare call runs. The
        // tokens of a `stringify!` define nothing.
        if mentions.iter().any(|offset| {
            masked[..*offset].trim_end().ends_with("fn") && !inside_stringify(&masked, *offset)
        }) {
            return None;
        }
        let mut inputs = Vec::new();
        let mut selection = ArmSelection::SelectsOther;
        for line_start in line_starts_of(&body, &mentions) {
            let line_end = body[line_start..]
                .find('\n')
                .map_or(body.len(), |offset| line_start + offset);
            let line = &body[line_start..line_end];
            let calls = owner_calls_in(
                line,
                &self.owner,
                self.method,
                &self.local_roots,
                self.method_forms.as_deref(),
            );
            let line_mentions = mentions
                .iter()
                .filter(|offset| (line_start..line_end).contains(*offset))
                .count();
            if calls.len() != line_mentions {
                return None;
            }
            for call in calls {
                let input = self.call_input_text(&call)?;
                if self.input_import_ambiguous(test, &input) {
                    return None;
                }
                inputs.push(input.to_string());
                selection = combine(selection, self.judge(&input));
            }
        }
        Some(ObservedArmInputs { inputs, selection })
    }

    /// Whether some direct owner call this module can read in a test body
    /// selects this arm. Unlike `observed_inputs`, a mention it cannot read
    /// on another line does not cancel the answer: such a use may select any
    /// arm, so it never proves an arm unselected, but it cannot undo a call
    /// whose input does select it (#15359 review). A mention that is neither
    /// a call nor a plain value use may rebind the name
    /// (`let price_cents = |s| 450;`), so then no call is credited.
    pub(in crate::analysis) fn some_call_selects(&self, test: &TestSummary) -> bool {
        if self.tuple_namespace_unverified(test) {
            return false;
        }
        let body = body_without_own_name(test, &self.owner);
        let masked = mask_comments_and_strings(&body);
        let mentions = whole_word_offsets(&masked, &self.owner);
        if !mentions
            .iter()
            .all(|offset| is_call_or_plain_value_use(&masked, *offset, &self.owner))
        {
            return false;
        }
        line_starts_of(&body, &mentions)
            .into_iter()
            .any(|line_start| {
                let line_end = body[line_start..]
                    .find('\n')
                    .map_or(body.len(), |offset| line_start + offset);
                let line = &body[line_start..line_end];
                let calls = owner_calls_in(
                    line,
                    &self.owner,
                    self.method,
                    &self.local_roots,
                    self.method_forms.as_deref(),
                );
                let line_mentions = mentions
                    .iter()
                    .filter(|offset| (line_start..line_end).contains(*offset))
                    .count();
                calls.len() == line_mentions
                    && calls.iter().any(|call| {
                        self.call_input_text(call).is_some_and(|input| {
                            !self.input_import_ambiguous(test, &input)
                                && self.judge(&input) == ArmSelection::Selects
                        })
                    })
            })
    }

    /// The scrutinee input a call passes, as one text: the argument (or
    /// receiver, or projected field) itself, or for a tuple scrutinee the
    /// arguments at its positions written as one tuple.
    fn call_input_text<'a>(&self, call: &OwnerCall<'a>) -> Option<std::borrow::Cow<'a, str>> {
        if let ScrutineeBinding::Tuple(positions) = &self.binding {
            return tuple_scrutinee::call_tuple_input(&call.arguments, positions)
                .map(std::borrow::Cow::Owned);
        }
        self.call_input(call).map(std::borrow::Cow::Borrowed)
    }

    /// The one argument text a single scrutinee reads; `None` for a tuple
    /// scrutinee, whose input spans several arguments.
    fn call_input<'a>(&self, call: &OwnerCall<'a>) -> Option<&'a str> {
        let input = match &self.binding {
            ScrutineeBinding::Receiver => call.receiver,
            ScrutineeBinding::Parameter(index) => call.arguments.get(*index).copied(),
            // A `match` sees through one shared borrow, so `&Kind::Beta` runs
            // the `Kind::Beta` arm. Text and names (`"us"`) carry no `&`.
            ScrutineeBinding::SharedParameter(index) => {
                call.arguments.get(*index).map(|argument| {
                    reference_scrutinee::borrowed_argument(argument).unwrap_or(argument)
                })
            }
            ScrutineeBinding::DerefParameter(index) => call
                .arguments
                .get(*index)
                .and_then(|argument| reference_scrutinee::borrowed_argument(argument)),
            ScrutineeBinding::Tuple(_) => None,
        }?;
        match &self.field_selector {
            Some(field) => field.project(input),
            None => Some(input),
        }
    }

    /// RIPR-SPEC-0229 first-match selection. When the diff changed the
    /// arm's pattern, "selects another arm under both patterns" stays
    /// `SelectsOther`, an input that moved between this arm and a later one
    /// with a provably unequal result is `Selects` (it discriminates the
    /// change), and everything else is `Unknown`.
    fn judge(&self, input: &str) -> ArmSelection {
        if matches!(self.binding, ScrutineeBinding::Tuple(_)) {
            return self.judge_head(self.tuple_input_typed(input));
        }
        // `Priority::Low` is not `Level::Low`: a qualifier other than the
        // scrutinee's type (or `Self`) names another enum's variant.
        if let Some(qualifier) = input_qualifier(input)
            && qualifier != "Self"
            && self.scrutinee_type.as_deref() != Some(qualifier)
        {
            return ArmSelection::Unknown;
        }
        // #20056: a test file that declares its own `Kind` (or renames an
        // import to it) may give it a `const Beta`, so `Kind::Beta` there is
        // a constant compared by value, not the owner's variant.
        if !self.qualified_inputs_trusted
            && input_qualifier(input)
                .is_some_and(|qualifier| self.bare_scrutinee_type.as_deref() == Some(qualifier))
        {
            return ArmSelection::Unknown;
        }
        // `other_crate::RenameRule::LowerCase` names a same-named type
        // outside the workspace: a path above the type must start at a
        // workspace root, like a qualified free owner call.
        if input_path_root(input)
            .is_some_and(|root| !self.local_roots.iter().any(|local| local == root))
        {
            return ArmSelection::Unknown;
        }
        let input = match input_head(input) {
            PatternHead::UncasedVariant { .. } if !self.uncased_inputs_trusted => {
                PatternHead::Opaque
            }
            // A test's `Self` is the test-side impl's type, not the owner's,
            // so the owner's impl context cannot resolve it.
            PatternHead::UncasedVariant { qualifier, .. } if qualifier == "Self" => {
                PatternHead::Opaque
            }
            // #19656: a bare name that is no variant of the scrutinee's type
            // (`Zero` for an `Option<u32>`) can only be a constant, compared
            // by value, so it does not rule an arm in or out.
            PatternHead::Variant {
                ref name,
                bare: true,
                ..
            } if self.bare_input_is_variant(name) == Some(false) => PatternHead::Opaque,
            head => self.resolve_head(head),
        };
        let input = match (self.arithmetic, input) {
            (None, input) => input,
            (Some(arithmetic), PatternHead::Literal(LiteralValue::Int(value))) => arithmetic
                .apply(value)
                .map_or(PatternHead::Opaque, |value| {
                    PatternHead::Literal(LiteralValue::Int(value))
                }),
            (Some(_), _) => PatternHead::Opaque,
        };
        self.judge_head(input)
    }

    fn judge_head(&self, input: PatternHead) -> ArmSelection {
        if input == PatternHead::Opaque {
            return ArmSelection::Unknown;
        }
        let current = self.first_match(&self.alternatives, &input);
        match &self.changed_from {
            None => current,
            Some(Some(original)) => {
                let before = self.first_match(original, &input);
                if current == ArmSelection::SelectsOther && before == ArmSelection::SelectsOther {
                    ArmSelection::SelectsOther
                } else if self.moved_to_unequal_result(current, before, &input) {
                    ArmSelection::Selects
                } else {
                    ArmSelection::Unknown
                }
            }
            Some(None) => ArmSelection::Unknown,
        }
    }

    /// Whether a bare input name (`Zero`, `None`) is a variant of the
    /// scrutinee's type (#19656): one of the enum the owner's file declares
    /// for it, or a prelude variant of an `Option`/`Result` scrutinee
    /// (`&Option<u32>` and `std::option::Option<u32>` too). `None` when the
    /// scrutinee's variants are not known (another type, an alias).
    fn bare_input_is_variant(&self, name: &str) -> Option<bool> {
        if let Some(variants) = &self.declared_variants {
            return Some(variants.contains(name));
        }
        let scrutinee = self.scrutinee_type.as_deref()?;
        let mut head = scrutinee.split('<').next().unwrap_or(scrutinee).trim();
        loop {
            let rest = head.trim_start_matches('&').trim_start();
            let rest = match rest.strip_prefix('\'') {
                Some(lifetime) => lifetime
                    .trim_start_matches(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
                    .trim_start(),
                None => rest,
            };
            let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
            if rest == head {
                break;
            }
            head = rest;
        }
        match head.rsplit("::").next().unwrap_or(head) {
            "Option" => Some(matches!(name, "Some" | "None")),
            "Result" => Some(matches!(name, "Ok" | "Err")),
            _ => None,
        }
    }

    /// RIPR-SPEC-0229 "Crediting the selected arm" for a changed pattern:
    /// the input runs this arm under exactly one of the two patterns, the
    /// first later arm that takes it under the other is provably found, and
    /// the two arms' results are provably unequal values. The original
    /// `match` is read as the current one with this arm's old pattern
    /// restored, so the credit says the test notices this line reverting;
    /// it needs the old text to be this arm with the same body.
    fn moved_to_unequal_result(
        &self,
        current: ArmSelection,
        before: ArmSelection,
        input: &PatternHead,
    ) -> bool {
        let moved = matches!(
            (current, before),
            (ArmSelection::Selects, ArmSelection::SelectsOther)
                | (ArmSelection::SelectsOther, ArmSelection::Selects)
        );
        if !moved || !self.original_same_body || !self.match_is_tail {
            return false;
        }
        let (Some(result), Some(later)) = (&self.result, self.later_result(input)) else {
            return false;
        };
        provably_unequal(result, &later)
    }

    /// The result of the first arm after the changed one that provably
    /// takes the input, when every arm between provably does not.
    fn later_result(&self, input: &PatternHead) -> Option<ResultValue> {
        for arm in self.later.as_ref()? {
            match judge_alternatives(arm.alternatives.as_ref()?, input) {
                ArmSelection::Selects => return arm.result.clone(),
                ArmSelection::SelectsOther => {}
                ArmSelection::Unknown => return None,
            }
        }
        None
    }

    /// Whether `alternatives`, standing at the changed arm's position, take
    /// the input. An earlier arm that provably matches runs first, whatever
    /// the arms between do. Otherwise the arm is selected only when its own
    /// alternatives match, every earlier arm provably does not, and the call
    /// always runs the enclosing `match`.
    fn first_match(&self, alternatives: &[PatternHead], input: &PatternHead) -> ArmSelection {
        if self
            .earlier
            .iter()
            .zip(&self.earlier_guarded)
            .filter(|(_, guarded)| !**guarded)
            .filter_map(|(arm, _)| arm.as_ref())
            .any(|arm| judge_alternatives(arm, input) == ArmSelection::Selects)
        {
            // The earlier arm can take this input. Do not name an inline
            // arm as a missing discriminator unless its own pattern also
            // rules the input out (for example, a different variant).
            return if self.inline_arm
                && judge_alternatives(alternatives, input) != ArmSelection::SelectsOther
            {
                ArmSelection::Unknown
            } else {
                ArmSelection::SelectsOther
            };
        }
        match judge_alternatives(alternatives, input) {
            ArmSelection::Selects => {}
            other => return other,
        }
        for arm in &self.earlier {
            let Some(alternatives) = arm else {
                return ArmSelection::Unknown;
            };
            if judge_alternatives(alternatives, input) != ArmSelection::SelectsOther {
                return ArmSelection::Unknown;
            }
        }
        if self.reached {
            ArmSelection::Selects
        } else {
            ArmSelection::Unknown
        }
    }
}

fn judge_alternatives(alternatives: &[PatternHead], input: &PatternHead) -> ArmSelection {
    let mut selection = ArmSelection::SelectsOther;
    for alternative in alternatives {
        match judge_alternative(alternative, input) {
            ArmSelection::Selects => return ArmSelection::Selects,
            ArmSelection::Unknown => selection = ArmSelection::Unknown,
            ArmSelection::SelectsOther => {}
        }
    }
    selection
}

/// An earlier arm's alternatives, or `None` when it carries a guard.
fn earlier_arm(pattern: &str) -> Option<Vec<PatternHead>> {
    let masked = mask_comments_and_strings(pattern);
    if !whole_word_offsets(&masked, "if").is_empty() {
        return None;
    }
    Some(
        top_level_alternatives(pattern)?
            .into_iter()
            .map(pattern_head)
            .collect(),
    )
}

/// Across calls: any `Selects` wins, then any `Unknown`.
fn combine(left: ArmSelection, right: ArmSelection) -> ArmSelection {
    match (left, right) {
        (ArmSelection::Selects, _) | (_, ArmSelection::Selects) => ArmSelection::Selects,
        (ArmSelection::Unknown, _) | (_, ArmSelection::Unknown) => ArmSelection::Unknown,
        _ => ArmSelection::SelectsOther,
    }
}

fn judge_alternative(alternative: &PatternHead, input: &PatternHead) -> ArmSelection {
    match (alternative, input) {
        (PatternHead::Literal(pattern), PatternHead::Literal(value)) => {
            if std::mem::discriminant(pattern) != std::mem::discriminant(value) {
                ArmSelection::Unknown
            } else if pattern == value {
                ArmSelection::Selects
            } else {
                ArmSelection::SelectsOther
            }
        }
        (
            PatternHead::Variant {
                name,
                irrefutable,
                literals,
                ..
            },
            PatternHead::Variant {
                name: input_name,
                literals: input_literals,
                ..
            },
        ) => {
            if name != input_name {
                ArmSelection::SelectsOther
            } else if *irrefutable {
                ArmSelection::Selects
            } else if let (Some(pattern), Some(input)) = (literals, input_literals) {
                literal_payload::judge_literal_payload(pattern, input)
            } else {
                ArmSelection::Unknown
            }
        }
        (PatternHead::IntRange { start, end }, PatternHead::Literal(LiteralValue::Int(value))) => {
            if start.is_none_or(|start| *value >= start) && end.is_none_or(|end| *value <= end) {
                ArmSelection::Selects
            } else {
                ArmSelection::SelectsOther
            }
        }
        (
            PatternHead::CharRange { start, end },
            PatternHead::Literal(LiteralValue::Char(value)),
        ) => {
            let mut chars = value.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => {
                    let value = u32::from(ch);
                    if start.is_none_or(|start| value >= start)
                        && end.is_none_or(|end| value <= end)
                    {
                        ArmSelection::Selects
                    } else {
                        ArmSelection::SelectsOther
                    }
                }
                _ => ArmSelection::Unknown,
            }
        }
        (PatternHead::Tuple(patterns), PatternHead::Tuple(inputs)) => {
            tuple_scrutinee::judge_tuple(patterns, inputs)
        }
        (
            PatternHead::CatchAll | PatternHead::Binding(_),
            PatternHead::Literal(_) | PatternHead::Variant { .. } | PatternHead::Tuple(_),
        ) => ArmSelection::Selects,
        _ => ArmSelection::Unknown,
    }
}

/// Two pattern texts that differ only in whitespace.
fn same_pattern(left: &str, right: &str) -> bool {
    left.split_whitespace().eq(right.split_whitespace())
}

/// The same top-level alternatives in any order, each compared ignoring
/// whitespace.
fn same_alternatives(left: &str, right: &str) -> bool {
    let normalized = |pattern: &str| {
        top_level_alternatives(pattern).map(|alternatives| {
            alternatives
                .into_iter()
                .map(|alternative| alternative.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect::<std::collections::BTreeSet<_>>()
        })
    };
    normalized(left).is_some_and(|left| normalized(right).is_some_and(|right| left == right))
        || same_literal_values(left, right)
}

/// RIPR-SPEC-0229 decision 6: alternatives that are all literals or
/// literal-bounded integer or `char` ranges, equal as sets of values in any spelling
/// (`3` and `0x3`), take exactly the same inputs.
fn same_literal_values(left: &str, right: &str) -> bool {
    let heads = |pattern: &str| {
        top_level_alternatives(pattern).and_then(|alternatives| {
            let heads = alternatives
                .into_iter()
                .map(pattern_head)
                .collect::<Vec<_>>();
            heads
                .iter()
                .all(|head| {
                    matches!(
                        head,
                        PatternHead::Literal(_)
                            | PatternHead::IntRange { .. }
                            | PatternHead::CharRange { .. }
                    )
                })
                .then_some(heads)
        })
    };
    match (heads(left), heads(right)) {
        (Some(left), Some(right)) => {
            left.iter().all(|head| right.contains(head))
                && right.iter().all(|head| left.contains(head))
        }
        _ => false,
    }
}

/// The pattern before `=>`, without comments, trimmed, with no guard.
/// `None` without a fat arrow or with an `if` guard: a guard's truth is
/// never established here.
fn arm_pattern_text(expression: &str) -> Option<String> {
    let arrow = find_fat_arrow(expression)?;
    // Two arms on one line: which one changed is not known.
    if find_fat_arrow(&expression[arrow + 2..]).is_some() {
        return None;
    }
    let pattern = without_comments(&expression[..arrow])?;
    let pattern = pattern.trim();
    let masked = mask_comments_and_strings(pattern);
    if pattern.is_empty() || !whole_word_offsets(&masked, "if").is_empty() {
        return None;
    }
    Some(pattern.to_string())
}

/// `text` with every comment byte blanked and string and character
/// literals kept, so a `/* "x" */` beside a pattern never reads as part of
/// it while `'S' | 'C'` keeps its characters.
pub(super) fn without_comments(text: &str) -> Option<String> {
    let (masked, chars) = mask_with_char_literals(text);
    let strings = string_span_ranges(text);
    let bytes = text
        .bytes()
        .zip(masked.bytes())
        .enumerate()
        .map(|(index, (original, masked))| {
            let in_string = strings
                .iter()
                .any(|(start, end)| index >= *start && index < *end)
                // A char span's end is its closing quote's offset, so it
                // is inclusive where a string span's end is exclusive.
                || chars
                    .iter()
                    .any(|(start, end)| index >= *start && index <= *end);
            if original != masked && !in_string {
                b' '
            } else {
                original
            }
        })
        .collect::<Vec<_>>();
    String::from_utf8(bytes).ok()
}

/// Split a pattern at top-level `|`, dropping a leading `|`.
fn top_level_alternatives(pattern: &str) -> Option<Vec<&str>> {
    let masked = mask_comments_and_strings(pattern);
    let mut alternatives = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'|' if depth == 0 => {
                alternatives.push(pattern[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    if depth != 0 {
        return None;
    }
    alternatives.push(pattern[start..].trim());
    if alternatives.first().is_some_and(|first| first.is_empty()) {
        alternatives.remove(0);
    }
    if alternatives
        .iter()
        .any(|alternative| alternative.is_empty())
    {
        return None;
    }
    Some(alternatives)
}

fn pattern_head(alternative: &str) -> PatternHead {
    if let Some(tuple) = tuple_scrutinee::tuple_pattern(alternative, pattern_head) {
        return tuple;
    }
    if let Some(literal) = literal_value(alternative) {
        return PatternHead::Literal(literal);
    }
    if let Some(range) = integer_range(alternative) {
        return range;
    }
    if let Some(range) = char_range(alternative) {
        return range;
    }
    if let Some(binding) = catch_all_binding(alternative) {
        return if binding == "_" {
            PatternHead::CatchAll
        } else {
            PatternHead::Binding(binding.to_string())
        };
    }
    match variant_parts(alternative) {
        Some(VariantParts {
            qualifier,
            name,
            payload,
        }) => {
            let irrefutable = payload.is_none_or(payload_is_irrefutable);
            let literals = payload
                .filter(|_| !irrefutable)
                .and_then(|payload| literal_payload::pattern_literal_payload(alternative, payload));
            let mut head = variant_head(
                qualifier,
                name,
                irrefutable,
                qualifier.is_none() && payload.is_none(),
                literals,
            );
            if payload.is_none()
                && let PatternHead::Variant { path, .. } = &mut head
            {
                *path = qualifier.map(str::to_string);
            }
            head
        }
        None => PatternHead::Opaque,
    }
}

/// A CamelCase name is a variant by its case alone; an uncased one waits
/// for `ArmSelector::resolve_head`. "CamelCase" is `is_variant_name`.
fn variant_head(
    qualifier: Option<&str>,
    name: &str,
    irrefutable: bool,
    bare: bool,
    literals: Option<literal_payload::LiteralPayload>,
) -> PatternHead {
    match qualifier {
        Some(qualifier) if !is_variant_name(name) => PatternHead::UncasedVariant {
            qualifier: qualifier.to_string(),
            name: name.to_string(),
            irrefutable,
        },
        _ => PatternHead::Variant {
            name: name.to_string(),
            irrefutable,
            bare,
            path: None,
            literals,
        },
    }
}

/// #20460: a char range pattern with char-literal bounds (`'a'..='f'`,
/// `'a'..'g'`, `..='f'`, `'a'..`). Any other bound is not one.
fn char_range(alternative: &str) -> Option<PatternHead> {
    let text = alternative.trim();
    let (start, end, inclusive) = match text.split_once("..=") {
        Some((start, end)) => (start, end, true),
        None => {
            let (start, end) = text.split_once("..")?;
            (start, end, false)
        }
    };
    let bound = |text: &str| -> Option<u32> {
        let inner = text.strip_prefix('\'')?.strip_suffix('\'')?;
        decoded_char_literal_inner(inner).map(u32::from)
    };
    let (start, end) = (start.trim(), end.trim());
    let start = match start {
        "" => None,
        start => Some(bound(start)?),
    };
    let end = match end {
        "" if inclusive => return None,
        "" => None,
        end => {
            let end = bound(end)?;
            Some(if inclusive { end } else { end.checked_sub(1)? })
        }
    };
    (start.is_some() || end.is_some()).then_some(PatternHead::CharRange { start, end })
}

/// An integer range pattern with literal bounds (`1..=9`, `0..10`,
/// `..=9`, `10..`, or byte bounds `b'a'..=b'z'`). A char range, a path
/// bound (`MIN..=MAX`) or a bare `..` is not one.
fn integer_range(alternative: &str) -> Option<PatternHead> {
    let text = alternative.trim();
    let (start, end, inclusive) = match text.split_once("..=") {
        Some((start, end)) => (start, end, true),
        None => {
            let (start, end) = text.split_once("..")?;
            (start, end, false)
        }
    };
    let (start, end) = (start.trim(), end.trim());
    let start = match start {
        "" => None,
        start => Some(integer_value(start).or_else(|| byte_literal_value(start))?),
    };
    let end = match end {
        "" if inclusive => return None,
        "" => None,
        end => {
            let end = integer_value(end).or_else(|| byte_literal_value(end))?;
            Some(if inclusive { end } else { end.checked_sub(1)? })
        }
    };
    (start.is_some() || end.is_some()).then_some(PatternHead::IntRange { start, end })
}

/// An arm result that is provably one value: a literal, or a variant path
/// or constructor whose every payload entry is a literal. Any other
/// expression (`1 + 1`, a call, a binding, a block) may compute any value.
fn result_value(body: &str) -> Option<ResultValue> {
    let body = arm_body_text(body);
    if let Some(literal) = literal_value(body) {
        return Some(ResultValue::Literal(literal));
    }
    let VariantParts { name, payload, .. } = variant_parts(body)?;
    // An uncased name (`Kind::A`) may be an associated constant, and two
    // constants may hold one value, so only a CamelCase name is a variant
    // here.
    if !is_variant_name(name) {
        return None;
    }
    let qualifier = input_qualifier(body).unwrap_or_default().to_string();
    let payload = match payload {
        None => Vec::new(),
        // A CamelCase path with arguments may be a function call (`Make(1)`)
        // whose value need not keep its arguments, so only the prelude's
        // `Some`, `Ok` and `Err` constructors read as payload variants.
        Some(_)
            if !(matches!(name, "Some" | "Ok" | "Err")
                && matches!(
                    qualifier.rsplit("::").next().unwrap_or_default(),
                    "" | "Option" | "Result"
                )) =>
        {
            return None;
        }
        Some(inner) => split_top_level_arguments(inner)?
            .into_iter()
            .map(literal_value)
            .collect::<Option<Vec<_>>>()?,
    };
    Some(ResultValue::Variant {
        qualifier,
        name: name.to_string(),
        payload,
    })
}

/// An arm body without surrounding whitespace or its trailing `,`.
fn arm_body_text(body: &str) -> &str {
    let body = body.trim();
    body.strip_suffix(',').unwrap_or(body).trim_end()
}

/// The result expression on one match-arm line (after `=>`).
fn arm_line_result_body(arm_line: &str) -> Option<&str> {
    let arrow = find_fat_arrow(arm_line)?;
    if find_fat_arrow(&arm_line[arrow + 2..]).is_some() {
        return None;
    }
    let body = arm_body_text(arm_line[arrow + 2..].trim());
    (!body.is_empty()).then_some(body)
}

/// Whether two arm bodies return the same error construction for #22314.
fn arm_bodies_share_error(left: &str, right: &str) -> bool {
    let left = arm_body_text(left);
    let right = arm_body_text(right);
    if left == right {
        return true;
    }
    match (result_value(left), result_value(right)) {
        (Some(left), Some(right)) => result_values_equal(&left, &right),
        _ => false,
    }
}

fn result_values_equal(left: &ResultValue, right: &ResultValue) -> bool {
    match (left, right) {
        (ResultValue::Literal(left), ResultValue::Literal(right)) => left == right,
        (
            ResultValue::Variant {
                qualifier: left_qualifier,
                name: left_name,
                payload: left_payload,
            },
            ResultValue::Variant {
                qualifier: right_qualifier,
                name: right_name,
                payload: right_payload,
            },
        ) => {
            left_qualifier == right_qualifier
                && left_name == right_name
                && left_payload == right_payload
        }
        _ => false,
    }
}

/// Whether two results are different values: literals of one kind with
/// different values, or variants under the same qualifier with different
/// names, or the same variant with a payload entry of one kind and a
/// different value. Differently qualified variants (`Kind::Alpha` and an
/// imported `Alpha`, or a renamed import) are never read as unequal.
fn provably_unequal(left: &ResultValue, right: &ResultValue) -> bool {
    let unequal_literals = |left: &LiteralValue, right: &LiteralValue| {
        std::mem::discriminant(left) == std::mem::discriminant(right) && left != right
    };
    match (left, right) {
        (ResultValue::Literal(left), ResultValue::Literal(right)) => unequal_literals(left, right),
        (
            ResultValue::Variant {
                qualifier: left_qualifier,
                name: left_name,
                payload: left_payload,
            },
            ResultValue::Variant {
                qualifier: right_qualifier,
                name: right_name,
                payload: right_payload,
            },
        ) => {
            if left_qualifier != right_qualifier {
                return false;
            }
            if left_name != right_name {
                return true;
            }
            left_payload.len() == right_payload.len()
                && left_payload.iter().zip(right_payload).all(|(left, right)| {
                    std::mem::discriminant(left) == std::mem::discriminant(right)
                })
                && left_payload
                    .iter()
                    .zip(right_payload)
                    .any(|(left, right)| unequal_literals(left, right))
        }
        _ => false,
    }
}

/// `_`, or a bare lowercase binding with an optional `ref`/`mut`, as its
/// name. A binding with an `@` subpattern, a path or a literal is not one.
fn catch_all_binding(alternative: &str) -> Option<&str> {
    let binding = alternative.trim();
    let binding = binding
        .strip_prefix("ref ")
        .or_else(|| binding.strip_prefix("mut "))
        .unwrap_or(binding)
        .trim();
    (binding == "_"
        || is_identifier(binding)
            && binding.starts_with(|ch: char| crate::analysis::starts_value_name(ch) || ch == '_')
            && !matches!(binding, "true" | "false" | "self"))
    .then_some(binding)
}

/// Whether a lowercase pattern name may resolve to a constant in the
/// owner's file: a `const`/`static` item of that name, an import that
/// binds it, or a glob import of a module (`use consts::*`), which may
/// bring in any name. A glob of an enum's variants (`use Rule::*`) does
/// not count: Rust variants are CamelCase.
pub(in crate::analysis) fn may_name_constant(source: &str, name: &str) -> bool {
    may_name_constant_among(source, name, &std::collections::BTreeSet::new())
}

/// [`may_name_constant`], with the CamelCase names the workspace gives a
/// module: a glob of one is a module glob (#20056).
fn may_name_constant_among(
    source: &str,
    name: &str,
    module_names: &std::collections::BTreeSet<String>,
) -> bool {
    if declares_constant(source, name) {
        return true;
    }
    let may_rebind = flattened_use_paths(source).iter().any(|import| {
        let mut segments = import.path.rsplit("::");
        let last = segments.next().unwrap_or("");
        match &import.alias {
            Some(alias) => alias == name,
            // `super::*` is judged on the parse below.
            None if last == "*" => {
                import.path != "super::*"
                    && !segments.next().is_some_and(|segment| {
                        is_variant_name(segment) && !module_names.contains(segment)
                    })
            }
            None => last == name,
        }
    });
    may_rebind || parent_glob_may_rebind(source)
}

/// Whether the file declares a `const`/`static` item named `name`, spelled
/// plainly or as a raw identifier (`const r#Beta`, #20056).
fn declares_constant(source: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(source);
    whole_word_offsets(&masked, name).into_iter().any(|offset| {
        let before = &masked[..offset];
        let before = before.strip_suffix("r#").unwrap_or(before).trim_end();
        let before = before.strip_suffix("mut").map_or(before, str::trim_end);
        before.ends_with("const") || before.ends_with("static")
    })
}

/// Whether a file-root `use super::*` may bring another file's items into
/// scope (an unparsable file counts).
fn parent_glob_may_rebind(source: &str) -> bool {
    use ra_ap_syntax::AstNode;
    if !flattened_use_paths(source)
        .iter()
        .any(|import| import.path == "super::*")
    {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .any(|node| parent_glob_outside_this_file(&node))
}

/// The variant names of the one enum named `type_name` that `source`
/// declares (#7543). `None` when the file may bind that name to anything
/// else: it declares no such enum or more than one, declares another item
/// of that name, imports the name, glob-imports a module (which may bring
/// a same-named struct with constants), calls an item macro (whose
/// output is not read), or the owner function or an item in its body
/// carries a non-builtin attribute or derive (whose expansion may declare
/// a local `Kind`, #7692). So an uncased `Kind::A` stays unreadable unless
/// the file itself shows `A` is a variant of `Kind`.
fn declared_enum_variants(
    source: &str,
    type_name: &str,
    owner: &str,
) -> Option<std::collections::BTreeSet<String>> {
    declared_enum_variants_scoped(source, type_name, owner, true)
}

/// [`declared_enum_variants`], with the owner-attribute check (#7692) optional:
/// an imported enum's module is not the owner's file, so a same-named
/// attributed function there cannot expand at the owner's match.
fn declared_enum_variants_scoped(
    source: &str,
    type_name: &str,
    owner: &str,
    owner_in_file: bool,
) -> Option<std::collections::BTreeSet<String>> {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    // Cheap text test before the parse: most owner files declare no enum
    // of the scrutinee's type at all.
    let masked = mask_comments_and_strings(source);
    let declares_enum = whole_word_offsets(&masked, type_name)
        .into_iter()
        .any(|offset| masked[..offset].trim_end().ends_with("enum"));
    if !declares_enum {
        return None;
    }
    let may_rebind = flattened_use_paths(source).iter().any(|import| {
        let mut segments = import.path.rsplit("::");
        let mut last = segments.next().unwrap_or("");
        if last == "self" {
            last = segments.next().unwrap_or("");
        }
        match &import.alias {
            Some(alias) => alias == type_name,
            // `super::*` is judged on the parse below.
            None if last == "*" => {
                import.path != "super::*" && !segments.next().is_some_and(is_variant_name)
            }
            None => last == type_name,
        }
    });
    if may_rebind {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    let named = |item: &dyn HasName| item.name().is_some_and(|name| name.text() == type_name);
    let mut found = None;
    for node in parse.tree().syntax().descendants() {
        if let Some(item) = ast::Enum::cast(node.clone()) {
            if !named(&item) {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(
                item.variant_list()
                    .into_iter()
                    .flat_map(|list| list.variants())
                    .filter_map(|variant| variant.name().map(|name| name.text().to_string()))
                    .collect(),
            );
        } else if ast::Struct::cast(node.clone()).is_some_and(|item| named(&item))
            || ast::Union::cast(node.clone()).is_some_and(|item| named(&item))
            || ast::TypeAlias::cast(node.clone()).is_some_and(|item| named(&item))
            || ast::Trait::cast(node.clone()).is_some_and(|item| named(&item))
            || parent_glob_outside_this_file(&node)
            || may_shadow_in_owner_scope(&node, owner)
            || (owner_in_file && owner_attr_may_emit_items(&node, owner, source))
        {
            return None;
        }
    }
    found
}

/// Whether a macro's unread expansion may declare an item the function
/// `owner` sees, such as a `const p` that a bare guard binding `p` then
/// names (#7922 review): a `macro_rules!` or `include!` anywhere in the
/// file, any node [`may_shadow_in_owner_scope`] flags (an item-level macro
/// call in any module, a statement macro inside `owner`), or a file that
/// does not parse cleanly.
pub(in crate::analysis) fn may_declare_items_in_owner_scope(source: &str, owner: &str) -> bool {
    use ra_ap_syntax::AstNode;
    let masked = mask_comments_and_strings(source);
    if masked.contains("macro_rules!") || masked.contains("include!") {
        return true;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .any(|node| may_shadow_in_owner_scope(&node, owner))
}

/// Whether `node` may bring an unread local item into the owner's scope:
/// a macro call at file or module item level (its expansion is not read),
/// a macro call in statement position inside a function named `owner`
/// (`shadow!();` may expand to a `struct Kind;` scoped to the match), or a
/// function named `owner` nested in a block, which sees that block's items
/// (#7686 review). Statement macros in other functions cannot reach the
/// owner's match, so they are not read. A macro in expression position
/// expands to an expression.
fn may_shadow_in_owner_scope(node: &ra_ap_syntax::SyntaxNode, owner: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let named_owner = |function: &ast::Fn| may_be_owner(function, owner);
    if let Some(function) = ast::Fn::cast(node.clone()) {
        return named_owner(&function)
            && function
                .syntax()
                .ancestors()
                .skip(1)
                .any(|ancestor| ast::StmtList::can_cast(ancestor.kind()));
    }
    if !ast::MacroCall::can_cast(node.kind()) {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    if ast::SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind()) {
        return true;
    }
    let statement = ast::MacroExpr::can_cast(parent.kind())
        && parent.parent().is_some_and(|holder| {
            ast::ExprStmt::can_cast(holder.kind()) || ast::StmtList::can_cast(holder.kind())
        })
        || ast::MacroStmts::can_cast(parent.kind());
    statement
        && node
            .ancestors()
            .filter_map(ast::Fn::cast)
            .any(|function| named_owner(&function))
}

/// #7675: the variants of the enum `type_name` when the owner's file binds
/// that name through exactly one import, a top-level non-renamed `use` whose
/// module path the recorded `mod` edges place in exactly one workspace file
/// (`use kinds::Kind;` after `mod kinds;`, `use crate::a::b::Kind;`,
/// `use self::..`/`use super::..`), and that file declares the enum
/// (`declared_enum_variants`). An owner item, item macro, or non-builtin
/// attribute or derive on the owner function or an item in its body that
/// may define `Kind` (#7692), an inline or `cfg`-duplicated module step, a
/// `cfg`-gated import or step, a chain that does not start at a `src/` or
/// `crates/<name>/src/` crate root, any workspace `#[path]`, a
/// re-export, an external or package-named root, an `include!` edge, or any
/// unresolved edge reads nothing, so `Kind::A` stays unreadable.
fn imported_enum_variants(
    index: &crate::analysis::rust_index::RustIndex,
    owner_file: &std::path::Path,
    type_name: &str,
    owner_name: &str,
) -> Option<std::collections::BTreeSet<String>> {
    use crate::analysis::facts::SourceRoleProvenanceEdgeKind;
    use ra_ap_syntax::{AstNode, ast, ast::HasAttrs, ast::HasName};
    // A `cfg` or `cfg_attr` on the import or a module step may compile it
    // out, leaving `Kind` to a glob or another item (#7686 review).
    // The attribute's leading name is read from its text, so a parse that
    // leaves the path off still counts.
    let cfg_gated = |item: &dyn HasAttrs| {
        item.attrs().any(|attr| {
            let text = attr.syntax().text().to_string();
            let inner = text.trim_start_matches(|ch: char| {
                ch == '#' || ch == '!' || ch == '[' || ch.is_whitespace()
            });
            let name = inner
                .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                .next()
                .unwrap_or_default();
            matches!(name, "cfg" | "cfg_attr")
        })
    };
    let files = index.files();
    let owner = files.get(owner_file)?;
    let parse = crate::analysis::syntax::parse_clean_source_file(&owner.source)?;
    let named = |item: &dyn HasName| item.name().is_some_and(|name| name.text() == type_name);
    let mut bindings = Vec::new();
    for node in parse.tree().syntax().descendants() {
        // The owner's own item of that name (in an inline module or behind
        // a `cfg` alternative to the import) or an item macro's unread
        // output may be what `Kind` means at the match (#7686 review).
        if ast::Struct::cast(node.clone()).is_some_and(|item| named(&item))
            || ast::Union::cast(node.clone()).is_some_and(|item| named(&item))
            || ast::Enum::cast(node.clone()).is_some_and(|item| named(&item))
            || ast::TypeAlias::cast(node.clone()).is_some_and(|item| named(&item))
            || ast::Trait::cast(node.clone()).is_some_and(|item| named(&item))
            || may_shadow_in_owner_scope(&node, owner_name)
            || owner_attr_may_emit_items(&node, owner_name, &owner.source)
        {
            return None;
        }
        let Some(item) = ast::Use::cast(node) else {
            continue;
        };
        let top_level = item
            .syntax()
            .parent()
            .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()));
        for import in flattened_use_paths(&item.syntax().text().to_string()) {
            let last = import.path.rsplit("::").next().unwrap_or_default();
            // A glob in an inline module may bring another `Kind` into the
            // module holding the match; `super::*` there brings this file's
            // items, read above. At the file root the explicit import
            // shadows any glob.
            if !top_level && import.alias.is_none() && last == "*" && import.path != "super::*" {
                return None;
            }
            if import.alias.as_deref() == Some(type_name)
                || (import.alias.is_none() && last == type_name)
            {
                bindings.push((
                    top_level && import.alias.is_none() && !cfg_gated(&item),
                    import.path,
                ));
            }
        }
    }
    let [(true, path)] = bindings.as_slice() else {
        return None;
    };
    let segments = path.split("::").collect::<Vec<_>>();
    let (_, modules) = segments.split_last()?;
    // Whether a file's chain of `mod` edges is all resolved `mod` edges; a
    // file with an unresolved or `include!` edge is not placed.
    let placed = |file: &std::path::Path| {
        files.get(file).is_some_and(|facts| {
            let provenance = &facts.role_provenance;
            provenance.earliest_unresolved_reason.is_none()
                && provenance
                    .edges
                    .iter()
                    .all(|edge| edge.kind == SourceRoleProvenanceEdgeKind::Module)
        })
    };
    if !placed(owner_file) {
        return None;
    }
    let owner_chain = &owner.role_provenance.edges;
    // An out-of-line `mod` inside an inline module records no edge, so a
    // chain can start below the crate root; `crate::` and `super::` are
    // read only when it starts at `src/lib.rs` or `src/main.rs`. A file
    // shared by several crates (`tests/common/mod.rs`) never does. A module
    // file can carry such a path below inline modules (`mod outer { mod src
    // { mod main; } }` places `src/outer/src/main.rs`), so the root must be
    // the workspace's `src/` or a `crates/<name>/src/` root, and the
    // package manifest must not move a target root (`[lib] path =
    // "src/real.rs"` makes `src/lib.rs` a module). Default module
    // resolution reaches those paths from another crate only through a
    // `mod` of the root's stem (a `lib.rs` at the package root with `mod src
    // { mod lib; }`, a macro's `mod $name;`, or `m!(mod, lib)`) from another
    // root, and `#[path]` or `include!` reaches anywhere, so none of these
    // may appear (#7686 review).
    let root = owner_chain
        .first()
        .map_or(owner_file, |edge| edge.parent.as_path());
    let components = root
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    // The package directory holding that root: "" or `crates/<name>`.
    let package = components
        .len()
        .checked_sub(2)
        .map(|len| &components[..len]);
    let stem = components
        .last()
        .map(|file| file.trim_end_matches(".rs"))
        .unwrap_or_default();
    // The root's sibling target root (`src/main.rs` beside `src/lib.rs`)
    // reaches it with a plain `mod lib;`, which an external macro can
    // spell from an argument; any mention of the stem there refuses, and so
    // does any item macro or non-builtin attribute there, whose expansion
    // the index never reads (#7686 review).
    let sibling = root.with_file_name(if stem == "lib" { "main.rs" } else { "lib.rs" });
    let crate_root = matches!(
        components.as_slice(),
        ["src", "lib.rs" | "main.rs"] | ["crates", _, "src", "lib.rs" | "main.rs"]
    ) && index.member_crates.is_default_target_root(root)
        && !files.iter().any(|(path, facts)| {
            // A package file outside Cargo's standard target directories may be
            // a declared crate root (`[lib] path = "lib.rs"`) whose modules
            // reach `src/lib.rs`; another member's files are its own package.
            let parts = path
                .components()
                .map(|component| component.as_os_str().to_str().unwrap_or_default())
                .collect::<Vec<_>>();
            let nonstandard = package.is_some_and(|package| {
                parts.starts_with(package)
                    && !(package.is_empty() && parts.first() == Some(&"crates"))
                    && !matches!(
                        parts.get(package.len()).copied(),
                        Some("src" | "tests" | "benches" | "examples" | "build.rs")
                    )
            });
            let masked = mask_comments_and_strings(&facts.source);
            nonstandard
            || super::call_identity::has_path_attribute(&facts.source)
            // `include!` splices unindexed text, which may declare modules.
            || !whole_word_offsets(&masked, "include").is_empty()
            // A `mod` keyword that does not start a plain `mod name;` or
            // `mod name {` is macro input (`mod $name;`, `m!(mod, lib)`) and
            // may declare a module of any name.
            || whole_word_offsets(&masked, "mod")
                .into_iter()
                .any(|offset| !declares_named_module(&masked[offset + 3..]))
            || (path.as_path() == sibling.as_path()
                && (!whole_word_offsets(&facts.source, stem).is_empty()
                    || may_expand_items(&facts.source)))
            || whole_word_offsets(&masked, stem).into_iter().any(|offset| {
                let before = masked[..offset].trim_end();
                let before = before.strip_suffix("r#").unwrap_or(before).trim_end();
                before.ends_with("mod")
            })
        });
    if !crate_root {
        return None;
    }
    let (mut file, steps) = match modules.split_first()? {
        (&"crate", rest) => (root.to_path_buf(), rest),
        (&"self", rest) => (owner_file.to_path_buf(), rest),
        (&"super", rest) => (owner_chain.last()?.parent.clone(), rest),
        _ => (owner_file.to_path_buf(), modules),
    };
    for step in steps {
        if matches!(*step, "crate" | "self" | "super") {
            return None;
        }
        // The step's one `mod` in this file must be out of line and at the
        // file's top level: an inline module of that name, a `cfg`
        // alternative to it, or a nested `mod outer { mod kinds; }` beside a
        // top-level `use constants as kinds;` names a different module
        // (#7686 review).
        let parent = crate::analysis::syntax::parse_clean_source_file(&files.get(&file)?.source)?;
        let mut modules = parent
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Module::cast)
            .filter(|module| {
                module.name().is_some_and(|name| {
                    let text = name.text();
                    text.strip_prefix("r#").unwrap_or(text) == *step
                })
            });
        let only = modules.next()?;
        let top_level = only
            .syntax()
            .parent()
            .is_some_and(|holder| ast::SourceFile::can_cast(holder.kind()));
        if only.item_list().is_some() || !top_level || cfg_gated(&only) || modules.next().is_some()
        {
            return None;
        }
        let mut children = files.iter().filter_map(|(child, facts)| {
            let edge = facts.role_provenance.edges.last()?;
            (edge.parent == file
                && edge
                    .declaration
                    .split_whitespace()
                    .skip_while(|word| *word != "mod")
                    .nth(1)
                    .map(|name| name.trim_end_matches(';'))
                    == Some(*step)
                && placed(child))
            .then(|| child.clone())
        });
        let child = children.next()?;
        if children.next().is_some() {
            return None;
        }
        // An inner `#![cfg]` compiles the module file out as surely as one
        // on its `mod` item (#7686 review).
        let tree = crate::analysis::syntax::parse_clean_source_file(&files.get(&child)?.source)?;
        if cfg_gated(&tree.tree()) {
            return None;
        }
        file = child;
    }
    if file == owner_file {
        return None;
    }
    declared_enum_variants_scoped(&files.get(&file)?.source, type_name, owner_name, false)
}

/// Compiler attributes that expand to no new items, matching the sibling-root
/// check in [`may_expand_items`]. A derive is listed so its arguments can be
/// judged separately.
const BUILTIN_ATTRIBUTES: &[&str] = &[
    "allow",
    "cfg",
    "cold",
    "deny",
    "deprecated",
    "derive",
    "doc",
    "expect",
    "forbid",
    "ignore",
    "inline",
    "must_use",
    "no_mangle",
    "non_exhaustive",
    "repr",
    "should_panic",
    "test",
    "track_caller",
    "warn",
];

/// Standard derivable traits. A custom derive may emit any item, including a
/// local `struct Kind` with associated constants (#7692).
const BUILTIN_DERIVES: &[&str] = &[
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Eq",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
];

/// Whether `source` imports a glob or a name that may shadow a builtin
/// attribute or derive (`use pm::Clone; #[derive(Clone)]`).
fn imports_shadow_builtin_macros(source: &str) -> bool {
    imports_may_shadow_builtins(source, false)
}

/// With `variant_globs_inert`, a glob of an enum's variants (`use Kind::*`)
/// does not count: variants cannot name an attribute or derive macro.
fn imports_may_shadow_builtins(source: &str, variant_globs_inert: bool) -> bool {
    flattened_use_paths(source).iter().any(|import| {
        let mut segments = import.path.rsplit("::");
        let last = segments.next().unwrap_or_default();
        let name = import.alias.as_deref().unwrap_or(last);
        let name = name.strip_prefix("r#").unwrap_or(name);
        if name == "*" && import.alias.is_none() {
            return !(variant_globs_inert && segments.next().is_some_and(is_variant_name));
        }
        name == "*" || BUILTIN_ATTRIBUTES.contains(&name) || BUILTIN_DERIVES.contains(&name)
    })
}

/// Whether `attr` is a proc-macro attribute or a custom derive: those may
/// emit any item. `cfg_attr` is not a builtin here, because it may apply
/// one. A path `name::rest` is never a compiler builtin.
fn attribute_may_emit_items(attr: &ra_ap_syntax::ast::Attr) -> bool {
    use ra_ap_syntax::AstNode;
    let text = attr.syntax().text().to_string();
    let inner = text
        .trim_start_matches(|ch: char| ch == '#' || ch == '!' || ch == '[' || ch.is_whitespace());
    let name_end = inner
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .unwrap_or(inner.len());
    let (name, rest) = inner.split_at(name_end);
    if !BUILTIN_ATTRIBUTES.contains(&name) || rest.trim_start().starts_with("::") {
        return true;
    }
    name == "derive"
        && rest
            .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':'))
            .filter(|word| !word.is_empty())
            .any(|word| !BUILTIN_DERIVES.contains(&word))
}

/// Whether `node` is a non-builtin attribute or derive on the function
/// `owner` or on an item in its body (#7692). An unread expansion may
/// declare a local `struct Kind` with `const A`, which a pattern compares
/// by value. Builtin attributes on a sibling function cannot reach the
/// match, so they are not read. An import that shadows a builtin makes
/// every such attribute unread.
fn owner_attr_may_emit_items(node: &ra_ap_syntax::SyntaxNode, owner: &str, source: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    let Some(attr) = ast::Attr::cast(node.clone()) else {
        return false;
    };
    if !attribute_may_emit_items(&attr) && !imports_may_shadow_builtins(source, true) {
        return false;
    }
    node.ancestors()
        .filter_map(ast::Fn::cast)
        .any(|function| may_be_owner(&function, owner))
}

/// Whether `function` is spelled like the production function `owner` and may
/// be it. A `#[test]` function without parameters is a test of that name
/// (`fn sign()` for `Cmp::sign`): what its body expands to stays in the test
/// (#20458).
fn may_be_owner(function: &ra_ap_syntax::ast::Fn, owner: &str) -> bool {
    use ra_ap_syntax::{ast::HasAttrs, ast::HasName};
    let owner = owner.strip_prefix("r#").unwrap_or(owner);
    let named = function.name().is_some_and(|name| {
        let text = name.text();
        text.strip_prefix("r#").unwrap_or(text) == owner
    });
    named
        && !(function
            .attrs()
            .any(|attr| attr.simple_name().as_deref() == Some("test"))
            && function
                .param_list()
                .is_some_and(|list| list.self_param().is_none() && list.params().next().is_none()))
}

/// Whether a file may hold items the index never reads: an item-level
/// macro call, an attribute other than a compiler builtin (a proc-macro
/// attribute or custom derive may emit any item, and `cfg_attr` may apply
/// one), or an import that may shadow a builtin. An unparsable file may.
fn may_expand_items(source: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    // A glob, or an import named like a builtin, may shadow the prelude's
    // attribute or derive (`use pm::Clone; #[derive(Clone)]`), and a
    // `cfg_attr` may apply any attribute, so neither is read as builtin.
    if imports_shadow_builtin_macros(source) {
        return true;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse.tree().syntax().descendants().any(|node| {
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            return call.syntax().parent().is_some_and(|parent| {
                ast::SourceFile::can_cast(parent.kind()) || ast::ItemList::can_cast(parent.kind())
            });
        }
        ast::Attr::cast(node).is_some_and(|attr| attribute_may_emit_items(&attr))
    })
}

/// Whether `rest`, the text after a `mod` keyword, starts a plain module
/// declaration: a (raw) identifier followed by `;` or `{`.
fn declares_named_module(rest: &str) -> bool {
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("r#").unwrap_or(rest);
    let end = rest
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .unwrap_or(rest.len());
    end > 0 && rest[end..].trim_start().starts_with([';', '{'])
}

/// Whether a related test file outside the owner's file may bind
/// `type_name` to something other than the owner's enum: it declares an
/// item of that name, renames an import to it, or glob-imports a module
/// other than `super`, a workspace root (`my_crate::*`) or the type's own
/// variants. A test-side `struct Kind` with `const A` makes `Kind::A` a
/// constant, which a pattern compares by value.
fn test_file_may_rebind(source: &str, type_name: &str, local_roots: &[String]) -> bool {
    test_file_names_type(source, type_name)
        || flattened_use_paths(source).iter().any(|import| {
            let segments = import.path.split("::").collect::<Vec<_>>();
            match (&import.alias, segments.as_slice()) {
                (None, [.., parent, "*"]) => {
                    *parent != type_name
                        && !(segments.len() == 2 && local_roots.iter().any(|root| root == parent))
                }
                _ => false,
            }
        })
}

/// Whether a test file declares an item named `type_name` or renames an
/// import to it: the two ways it certainly has its own `Kind`, unlike a glob
/// that only may bring one in.
fn test_file_names_type(source: &str, type_name: &str) -> bool {
    let masked = mask_comments_and_strings(source);
    let declares = whole_word_offsets(&masked, type_name)
        .into_iter()
        .any(|offset| {
            let before = masked[..offset].trim_end();
            [
                "struct", "enum", "union", "trait", "type", "mod", "const", "static", "fn",
            ]
            .iter()
            .any(|keyword| {
                before.ends_with(keyword)
                    && !before[..before.len() - keyword.len()]
                        .ends_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
            })
        });
    declares
        || flattened_use_paths(source)
            .iter()
            .any(|import| import.alias.as_deref() == Some(type_name))
}

/// Whether `node` is a file-root `use super::*`, which brings in another
/// file's items. In an inline module (`mod tests { use super::*; }`) it
/// brings in only this file's items and imports, which are read already.
fn parent_glob_outside_this_file(node: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    ast::Use::cast(node.clone()).is_some_and(|item| {
        !item
            .syntax()
            .ancestors()
            .any(|ancestor| ast::Module::can_cast(ancestor.kind()))
            && flattened_use_paths(&item.syntax().text().to_string())
                .iter()
                .any(|import| import.path == "super::*")
    })
}

/// The same reading applied to a call's input expression. A variant input
/// selects by name whatever its payload is.
fn input_head(input: &str) -> PatternHead {
    let input = input.trim();
    if let Some(literal) = literal_value(input) {
        return PatternHead::Literal(literal);
    }
    match variant_parts(input) {
        Some(VariantParts {
            qualifier,
            name,
            payload,
        }) => variant_head(
            qualifier,
            name,
            true,
            qualifier.is_none() && payload.is_none(),
            payload.and_then(|payload| literal_payload::input_literal_payload(input, payload)),
        ),
        None => PatternHead::Opaque,
    }
}

struct VariantParts<'a> {
    /// The whole path before the name (`a::Kind` in `a::Kind::A`), if
    /// any, so only a one-segment qualifier can equal the scrutinee's bare
    /// type: `presets::Kind` may be another type than the owner's `Kind`.
    qualifier: Option<&'a str>,
    name: &'a str,
    /// The payload text without its delimiters.
    payload: Option<&'a str>,
}

/// A path whose last segment reads as a variant (`Some`, `LowerCase`,
/// `Mode::Frozen`), optionally followed by one `(..)` or `{..}` payload.
/// A qualified uncased name (`Kind::A`) is returned too; `variant_head`
/// keeps it apart until the owner's file shows it is a variant.
fn variant_parts(text: &str) -> Option<VariantParts<'_>> {
    let text = text.trim();
    let path_end = text
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':'))
        .unwrap_or(text.len());
    let path = &text[..path_end];
    let rest = text[path_end..].trim_start();
    let segments = path.split("::").collect::<Vec<_>>();
    if segments.iter().any(|segment| !is_identifier(segment)) {
        return None;
    }
    let (name, qualifier) = match segments.as_slice() {
        [.., _, name] => (*name, path.rsplit_once("::").map(|(prefix, _)| prefix)),
        [name] => (*name, None),
        [] => return None,
    };
    let uncased = qualifier.is_some()
        && name.starts_with(|ch: char| ch.is_ascii_uppercase())
        && !name.chars().any(|ch| ch.is_ascii_lowercase());
    if !is_variant_name(name) && !uncased {
        return None;
    }
    if rest.is_empty() {
        return Some(VariantParts {
            qualifier,
            name,
            payload: None,
        });
    }
    let (open, close) = match rest.as_bytes().first() {
        Some(b'(') => ('(', ')'),
        Some(b'{') => ('{', '}'),
        _ => return None,
    };
    let inner = rest.strip_prefix(open)?.strip_suffix(close)?;
    // The delimiters must enclose the whole payload: `Some(a)(b)` is not
    // one variant.
    let masked = mask_comments_and_strings(inner);
    let mut depth = 0i32;
    for byte in masked.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    (depth == 0).then_some(VariantParts {
        qualifier,
        name,
        payload: Some(inner),
    })
}

/// `_`, `..`, plain bindings (`v`, `ref v`, `mut v`) and struct shorthand
/// or `field: binding` entries. Anything that could refute (a literal, a
/// nested variant, a range) is not irrefutable.
fn payload_is_irrefutable(payload: &str) -> bool {
    let Some(entries) = split_top_level_arguments(payload) else {
        return false;
    };
    entries.into_iter().all(|entry| {
        let entry = entry.trim();
        let binding = entry
            .rsplit_once(':')
            .map_or(entry, |(_, value)| value)
            .trim();
        let binding = binding
            .strip_prefix("ref ")
            .or_else(|| binding.strip_prefix("mut "))
            .unwrap_or(binding)
            .trim();
        // `true`/`false` are literals, and a path (`limits::MAX`) is a
        // constant, not a binding: both refute.
        let is_binding = is_identifier(binding)
            && binding.starts_with(crate::analysis::starts_value_name)
            && !matches!(binding, "true" | "false");
        !entry.contains("::")
            && (binding.is_empty() || binding == "_" || binding == ".." || is_binding)
    })
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

/// CamelCase only: an uppercase first letter and at least one lowercase
/// letter. `SCREAMING` names and single letters may be constants (which a
/// pattern compares by value, not by name), so a qualified one is a
/// variant only when the owner's file declares it (`UncasedVariant`), and
/// lowercase names are bindings or functions. `variant_parts`,
/// `variant_head` and `result_value` all branch on this rule, so a change
/// to it moves them together.
/// #19659: whether a module glob (`use consts::*;`) in the module `super`
/// names makes a known variant name ambiguous.
const PARENT_MODULE_GLOB: bool = true;

/// An established parent module: the file that holds it, its own binding items,
/// and the scopes above it in that same file (immediate parent first).
#[derive(Clone)]
struct MountedModule {
    file: std::path::PathBuf,
    module: ParentModule,
    ancestors: Vec<ParentModule>,
}

/// Per-selector parent facts: the parent found for each mounted file, and
/// each declaring file's root module and `mod name;` items, parsed once
/// however many test files it mounts (#20074).
#[derive(Default)]
struct ParentCache {
    parents: std::collections::BTreeMap<
        std::path::PathBuf,
        Option<(std::path::PathBuf, Vec<ParentModule>)>,
    >,
    declarations: std::collections::BTreeMap<std::path::PathBuf, FileDeclarations>,
}

/// A declaring file's root module and `mod name;` items; `None` inside when
/// the file does not parse cleanly.
type FileDeclarations = std::rc::Rc<Option<(ParentModule, Vec<parent_scope::MountedDeclaration>)>>;

impl ParentCache {
    fn declarations(
        &mut self,
        index: &crate::analysis::rust_index::RustIndex,
        path: &std::path::Path,
        source: &str,
    ) -> FileDeclarations {
        std::rc::Rc::clone(
            self.declarations
                .entry(path.to_path_buf())
                .or_insert_with(|| {
                    std::rc::Rc::new(ParentModule::file_declarations(source, &|name| {
                        workspace_names::macro_may_bind_constant(index, name)
                    }))
                }),
        )
    }
}

fn normalize_path(path: &std::path::Path) -> std::path::PathBuf {
    let mut normalized = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// The parent of a file whose declaring `mod` sits inside an inline module:
/// provenance records no edge for such declarations, so the unique indexed
/// declaration whose default (or `#[path]`) layout names `file` proves it.
/// Ambiguous or missing layouts leave the reading as it was.
fn mounted_parent_by_search(
    index: &crate::analysis::rust_index::RustIndex,
    file: &std::path::Path,
    cache: &mut ParentCache,
) -> Option<MountedModule> {
    if let Some(cached) = cache.parents.get(file) {
        let (parent_file, mut scopes) = cached.clone()?;
        if scopes.is_empty() {
            return None;
        }
        let module = scopes.remove(0);
        return Some(MountedModule {
            file: parent_file,
            module,
            ancestors: scopes,
        });
    }
    let target = normalize_path(file);
    let own_name = {
        let stem = file.file_stem().and_then(|stem| stem.to_str());
        match stem {
            Some("mod") => file
                .parent()
                .and_then(|parent| parent.file_name())
                .and_then(|name| name.to_str())
                .map(str::to_string),
            Some(stem) => Some(stem.to_string()),
            None => None,
        }
    };
    let mut own_matches: Vec<(std::path::PathBuf, Vec<ParentModule>)> = Vec::new();
    let mut other_matches: Vec<(std::path::PathBuf, Vec<ParentModule>)> = Vec::new();
    let mut absent_matches = Vec::new();
    for (candidate_path, facts) in index.files().iter() {
        // Cheap prefilter only: the declaration name comes from the parsed
        // declaration below, not the test file's stem, so a
        // `#[path = "tz.rs"] mod tests;` or `mod r#tests;` is not missed.
        if candidate_path == file || !facts.source.contains("mod ") {
            continue;
        }
        let declarations = cache.declarations(index, candidate_path, &facts.source);
        let Some((_, declarations)) = declarations.as_ref() else {
            continue;
        };
        for declaration in declarations {
            let name = declaration.name.as_str();
            if declaration.inline_names.is_empty() || !declaration.in_module_scope() {
                continue;
            }
            let Some(base) = candidate_path.parent().map(std::path::Path::to_path_buf) else {
                continue;
            };
            let candidate_stem = candidate_path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("");
            // A file directly under `src/bin/` is a binary crate root, so
            // like `lib`/`main`/`mod` roots its inline modules resolve from
            // its own directory, not from a stem directory (#20074). The
            // stem directory is kept as a second layout because the same
            // file can also be mounted as a module of another root; when
            // both layouts name different files each stands on its own,
            // and when two declarations name the same file the
            // duplicate-layout rule below decides.
            let is_bin_root = base.file_name().is_some_and(|dir| dir == "bin")
                && base
                    .parent()
                    .and_then(|dir| dir.file_name())
                    .is_some_and(|dir| dir == "src");
            let mut directories = Vec::new();
            if matches!(candidate_stem, "lib" | "main" | "mod") || is_bin_root {
                directories.push(base.clone());
            }
            if !matches!(candidate_stem, "lib" | "main" | "mod") {
                let mut stem_directory = base.clone();
                stem_directory.push(candidate_stem);
                directories.push(stem_directory);
            }
            for directory in &mut directories {
                for inline in &declaration.inline_names {
                    directory.push(inline);
                }
            }
            let is_own = own_name.as_deref() == Some(name);
            let mut children: Vec<std::path::PathBuf> = match &declaration.path_literal {
                // A declaration of another name is only a fallback, and
                // rustc does not resolve its `#[path]` against the
                // declaring file's parent, so that location is not read.
                Some(literal) => directories
                    .iter()
                    .map(|directory| normalize_path(&directory.join(literal)))
                    .chain(is_own.then(|| normalize_path(&base.join(literal))))
                    .collect(),
                None => directories
                    .iter()
                    .flat_map(|directory| {
                        [
                            normalize_path(&directory.join(format!("{name}.rs"))),
                            normalize_path(&directory.join(name).join("mod.rs")),
                        ]
                    })
                    .collect(),
            };
            children.sort();
            children.dedup();
            if children.contains(&target) {
                if declaration.absent_from_test_build {
                    absent_matches.push((is_own, candidate_path.clone(), declaration.scopes()));
                } else if is_own {
                    own_matches.push((candidate_path.clone(), declaration.scopes()));
                } else {
                    other_matches.push((candidate_path.clone(), declaration.scopes()));
                }
            }
        }
    }
    // A declaration no test build contains, such as a `#[cfg(any())]` twin,
    // cannot be a second parent of a test that runs. It is read only when it
    // is the one declaration there is, so its names are never lost (#20074).
    if own_matches.is_empty() && other_matches.is_empty() {
        for (is_own, path, scopes) in absent_matches {
            if is_own {
                own_matches.push((path, scopes));
            } else {
                other_matches.push((path, scopes));
            }
        }
    }
    // Own-name declarations win; another name is read only when no
    // own-name declaration names this file, so an unrelated remap cannot
    // make the real parent ambiguous.
    let matches = if own_matches.is_empty() {
        other_matches
    } else {
        own_matches
    };
    // The same layout declared under more than one crate root (for
    // example an inline `mod outer { mod tests; }` in both `lib.rs` and
    // `main.rs`) names the same test file from each root. When every
    // root's scope chain binds the same names, that chain is the parent
    // whichever root compiled the test; when any scope in the chain
    // differs (the immediate parent or an ancestor a `super` glob can
    // climb to), no single parent is established and the layout must
    // not credit a bare input as the variant (#20074).
    let mut unique: Vec<(std::path::PathBuf, Vec<ParentModule>)> = Vec::new();
    for matched in matches {
        if !unique.iter().any(|existing| existing.1 == matched.1) {
            unique.push(matched);
        }
    }
    let found = match unique.as_slice() {
        [single] => Some(single.clone()),
        [] => None,
        [first, ..] => Some((first.0.clone(), vec![ParentModule::ambiguous_layout()])),
    };
    cache.parents.insert(file.to_path_buf(), found.clone());
    let (parent_file, mut scopes) = found?;
    if scopes.is_empty() {
        return None;
    }
    let module = scopes.remove(0);
    Some(MountedModule {
        file: parent_file,
        module,
        ancestors: scopes,
    })
}

fn mounted_parent_from_provenance(
    index: &crate::analysis::rust_index::RustIndex,
    file: &std::path::Path,
    cache: &mut ParentCache,
) -> Option<MountedModule> {
    use crate::analysis::facts::SourceRoleProvenanceEdgeKind;
    let provenance = &index.files().get(file)?.role_provenance;
    if provenance.earliest_unresolved_reason.is_some()
        || provenance
            .edges
            .iter()
            .any(|edge| edge.kind != SourceRoleProvenanceEdgeKind::Module)
    {
        return None;
    }
    let edge = provenance.edges.last()?.clone();
    let cached = match cache.parents.get(file) {
        Some(cached) => cached.clone(),
        None => {
            let found = index.files().get(&edge.parent).and_then(|facts| {
                let declarations = cache.declarations(index, &edge.parent, &facts.source);
                let (root, declarations) = declarations.as_ref().as_ref()?;
                let scopes =
                    ParentModule::declaring_scopes(declarations, &edge.declaration, edge.line)
                        .unwrap_or_else(|| vec![root.clone()]);
                Some((edge.parent.clone(), scopes))
            });
            cache.parents.insert(file.to_path_buf(), found.clone());
            found
        }
    }?;
    let (parent_file, mut scopes) = cached;
    if scopes.is_empty() {
        return None;
    }
    let module = scopes.remove(0);
    Some(MountedModule {
        file: parent_file,
        module,
        ancestors: scopes,
    })
}

/// The parent of the module `file`'s root represents: its provenance
/// declaring scope when an edge proves it, otherwise the unique inline
/// declaration found by layout. `None` leaves the reading as it was.
fn mounted_parent_of_file(
    index: &crate::analysis::rust_index::RustIndex,
    file: &std::path::Path,
    cache: &mut ParentCache,
) -> Option<MountedModule> {
    mounted_parent_from_provenance(index, file, cache)
        .or_else(|| mounted_parent_by_search(index, file, cache))
}

fn mounted_parent_module(
    index: &crate::analysis::rust_index::RustIndex,
    current: &MountedModule,
    cache: &mut ParentCache,
) -> Option<MountedModule> {
    if let Some((module, rest)) = current.ancestors.split_first() {
        return Some(MountedModule {
            file: current.file.clone(),
            module: module.clone(),
            ancestors: rest.to_vec(),
        });
    }
    mounted_parent_of_file(index, &current.file, cache)
}

/// The modules a file-root `use super::*` of `file` provably names: the
/// module that `depth` file-root `super` segments name, and, while that
/// module itself globs `super::*`, the modules above it. A segment may stay
/// in the same file when the parent is an inline module. Requires every
/// provenance edge of each stepped-from file to be a resolved module edge
/// (`#[path]` included); `None` leaves the reading as it was.
fn mounted_modules(
    index: &crate::analysis::rust_index::RustIndex,
    file: &std::path::Path,
    depth: usize,
    cache: &mut ParentCache,
) -> Option<Vec<ParentModule>> {
    if depth == 0 {
        return None;
    }
    let mut current = mounted_parent_of_file(index, file, cache)?;
    for _ in 1..depth {
        current = mounted_parent_module(index, &current, cache)?;
    }
    let mut chain = Vec::new();
    // Bounded: a glob chain deeper than this is read no further.
    for _ in 0..4 {
        let next = current.module.super_glob_depth();
        chain.push(current.module.clone());
        let Some(next_depth) = next else {
            break;
        };
        let mut stepped = current.clone();
        for _ in 0..next_depth {
            let Some(parent) = mounted_parent_module(index, &stepped, cache) else {
                return Some(chain);
            };
            stepped = parent;
        }
        current = stepped;
    }
    Some(chain)
}

fn is_variant_name(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_uppercase())
        && name.chars().any(|ch| ch.is_ascii_lowercase())
}

fn literal_value(text: &str) -> Option<LiteralValue> {
    let text = text.trim();
    match text {
        "true" => return Some(LiteralValue::Bool(true)),
        "false" => return Some(LiteralValue::Bool(false)),
        _ => {}
    }
    // Cooked and raw strings (`"a"`, `r#"a=>b"#`) compare by their decoded
    // value, through the same lexer reveal's literal rule uses. The text
    // must be exactly one literal.
    if text.starts_with(['"', 'r']) {
        let literals = lex_strings(text);
        if let [(0, end, Some(value))] = literals.as_slice()
            && *end == text.len()
        {
            return Some(LiteralValue::Str(value.clone()));
        }
        if text.starts_with('"') {
            return None;
        }
    }
    if let Some(inner) = text
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return decoded_char_literal_inner(inner).map(|ch| LiteralValue::Char(ch.to_string()));
    }
    integer_value(text)
        .or_else(|| byte_literal_value(text))
        .map(LiteralValue::Int)
}

/// A byte literal (`b'a'`, `b'\\'`) is a `u8`, so it is the integer with
/// the same value: `b'a'` and `97` take the same inputs (#18957). Only an
/// ASCII byte is read; `b'\xFF'` and anything else is not a byte literal
/// here, so the judgment stays unknown.
fn byte_literal_value(text: &str) -> Option<i128> {
    let inner = text.trim().strip_prefix("b'")?.strip_suffix('\'')?;
    // A byte literal has no unicode escape.
    if inner.starts_with("\\u") {
        return None;
    }
    let ch = decoded_char_literal_inner(inner)?;
    ch.is_ascii().then(|| i128::from(u32::from(ch)))
}

/// The one scalar inside a `'…'` literal after the outer quotes are removed.
fn decoded_char_literal_inner(inner: &str) -> Option<char> {
    if inner.is_empty() {
        return None;
    }
    if let Some(rest) = inner.strip_prefix('\\') {
        let (decoded, tail) = match rest.as_bytes().first().copied()? {
            b'n' => ('\n', &rest[1..]),
            b'r' => ('\r', &rest[1..]),
            b't' => ('\t', &rest[1..]),
            b'0' => ('\0', &rest[1..]),
            b'\\' => ('\\', &rest[1..]),
            b'\'' => ('\'', &rest[1..]),
            b'"' => ('"', &rest[1..]),
            b'x' => {
                let hex_digits = rest.get(1..)?;
                let hex = hex_digits.get(0..2)?;
                if hex.len() < 2
                    || !hex.as_bytes()[0].is_ascii_hexdigit()
                    || !hex.as_bytes()[1].is_ascii_hexdigit()
                {
                    return None;
                }
                let value = u8::from_str_radix(hex, 16).ok()?;
                if value > 0x7F {
                    return None;
                }
                (char::from(value), hex_digits.get(2..).unwrap_or(""))
            }
            b'u' => {
                let after_u = rest.get(1..)?;
                let body = after_u.strip_prefix('{')?;
                let end = body.find('}')?;
                let digits = &body[..end];
                // Rust requires a leading hex digit and at most six hex digits
                // (`_` separators allowed after the first digit).
                if !digits.starts_with(|ch: char| ch.is_ascii_hexdigit()) {
                    return None;
                }
                if digits.chars().filter(|ch| *ch != '_').count() > 6 {
                    return None;
                }
                let mut value = 0u32;
                for ch in digits.chars() {
                    if ch == '_' {
                        continue;
                    }
                    let digit = ch.to_digit(16)?;
                    value = value.checked_mul(16)?.checked_add(digit)?;
                }
                let decoded = char::from_u32(value)?;
                (decoded, body.get(end + 1..).unwrap_or(""))
            }
            _ => return None,
        };
        if !tail.is_empty() {
            return None;
        }
        return Some(decoded);
    }
    (!inner.contains(['\'', '\\']) && inner.chars().count() == 1)
        .then(|| inner.chars().next())
        .flatten()
}

/// Decimal, hex, octal or binary integer literals with `_` separators and an
/// optional integer type suffix. `0x07FF` and `0x7FF` are the same value.
fn integer_value(text: &str) -> Option<i128> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let (radix, digits) = if let Some(rest) = digits.strip_prefix("0x") {
        (16, rest)
    } else if let Some(rest) = digits.strip_prefix("0o") {
        (8, rest)
    } else if let Some(rest) = digits.strip_prefix("0b") {
        (2, rest)
    } else {
        (10, digits)
    };
    // A decimal literal starts with a digit: `_1` is an identifier.
    if radix == 10 && !digits.starts_with(|ch: char| ch.is_ascii_digit()) {
        return None;
    }
    let digits = strip_integer_suffix(digits, radix);
    let cleaned = digits.replace('_', "");
    if cleaned.is_empty() || !cleaned.chars().all(|ch| ch.is_digit(radix)) {
        return None;
    }
    let value = i128::from_str_radix(&cleaned, radix).ok()?;
    Some(if negative { -value } else { value })
}

fn strip_integer_suffix(digits: &str, radix: u32) -> &str {
    for suffix in [
        "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8", "i8",
    ] {
        // A hex literal's own digits can end in what looks like a suffix
        // only through `u`/`i`, which are not hex digits, so stripping is
        // safe in every radix.
        if let Some(rest) = digits.strip_suffix(suffix)
            && (radix != 16 || !rest.is_empty())
        {
            return rest;
        }
    }
    digits
}

fn owner_has_self_parameter(owner: &FunctionSummary) -> bool {
    let signature = owner.body.lines().next().unwrap_or_default();
    let Some(open) = signature.find('(') else {
        return false;
    };
    let first = signature[open + 1..]
        .split([',', ')'])
        .next()
        .unwrap_or_default();
    // `self`, `mut self`, `&self`, `&mut self`, `&'a self`, `self: Box<Self>`.
    let name = first.split(':').next().unwrap_or_default().trim();
    let name = name.strip_prefix('&').unwrap_or(name).trim_start();
    let name = match name.strip_prefix('\'') {
        Some(rest) => rest
            .split_once(char::is_whitespace)
            .map_or("", |(_, rest)| rest)
            .trim_start(),
        None => name,
    };
    name.strip_prefix("mut ").unwrap_or(name).trim() == "self"
}

/// `name` from `name`, `mut name`, or a destructuring-free parameter.
fn parameter_name(parameter: &str) -> &str {
    parameter
        .trim()
        .strip_prefix("mut ")
        .unwrap_or(parameter.trim())
        .trim()
}

/// The enclosing `match` of the arm that starts on `arm_line`: its
/// scrutinee and the patterns of the arms before it, in source order.
/// `None` when the arm's enclosing brace is not a `match`, the line does
/// not start an arm, or an earlier arm cannot be delimited.
struct EnclosingMatch {
    scrutinee: String,
    earlier_patterns: Vec<String>,
    reached: bool,
    /// `(pattern, body)` of the changed arm and every arm after it, or
    /// `None` when they cannot be delimited up to the match's closing brace
    /// or were not asked for.
    arms_from_changed: Option<Vec<(String, String)>>,
    /// Whether only the owner body's closing `}` follows the match.
    match_is_tail: bool,
    /// Whether the match value is consumed before it can be the owner's
    /// return value: a method call on the match (`match .. {..}.map_err(..)`)
    /// or a `let` binding that the owner does not return as its bare tail.
    /// Such a consumer may map unequal arm results to one value (#12143).
    result_remapped: bool,
    /// Whether no arm pattern uses `&` or `ref` (#19663): a `match &p` then
    /// sees `p`'s own variants. Computed only for a reference-reading
    /// `enclosing_match`.
    borrow_ignored: bool,
}

/// The `match` head around an arm line, before any judgment of its shape.
struct RawMatch {
    masked: String,
    source: String,
    arm_offset: usize,
    brace: usize,
    keyword: usize,
    /// Masked text: string contents blanked. Drives every shape judgment.
    scrutinee: String,
    /// The same span with comments blanked and string contents kept, for display.
    scrutinee_source: String,
}

/// The byte offset in the owner's text of the 1-based character `column` of
/// file line `arm_line`.
fn owner_offset(owner: &FunctionSummary, arm_line: usize, column: usize) -> Option<usize> {
    let relative = arm_line.checked_sub(owner.start_line)?;
    let mut lines = owner.body.split_inclusive('\n');
    let line_offset = lines.by_ref().take(relative).map(str::len).sum::<usize>();
    let (column_offset, _) = lines.next()?.char_indices().nth(column.checked_sub(1)?)?;
    Some(line_offset + column_offset)
}

/// Whether every `=>` on the line of the arm at `offset` of the owner's text
/// belongs to the same `match` as that arm. A line holding arms of two
/// matches does not say which one a line-based reading means, so it is not
/// read (#15629).
fn line_holds_one_match_arms(owner: &FunctionSummary, offset: usize) -> bool {
    let masked = mask_comments_and_strings(&owner.body);
    let start = masked
        .get(..offset)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |at| at + 1);
    let end = masked
        .get(offset..)
        .and_then(|after| after.find('\n'))
        .map_or(masked.len(), |at| offset + at);
    let mut open = Vec::new();
    let mut braces_at_arrows = Vec::new();
    let mut own = None;
    for (at, byte) in masked.bytes().enumerate().take(end) {
        if at == offset {
            own = open.last().copied();
        }
        match byte {
            b'{' | b'(' | b'[' => open.push(at),
            b'}' | b')' | b']' => {
                open.pop();
            }
            b'=' if at >= start && masked.as_bytes().get(at + 1) == Some(&b'>') => {
                braces_at_arrows.push(open.last().copied());
            }
            _ => {}
        }
    }
    own.is_some() && braces_at_arrows.iter().all(|brace| *brace == own)
}

/// The innermost enclosing `match` head of the arm that starts on `arm_line`
/// with its raw scrutinee text, whatever that text is. An `arm_column` places
/// the arm by its pattern's exact start; without one the line names it.
fn raw_enclosing_match(
    owner: &FunctionSummary,
    arm_line: usize,
    arm_column: Option<usize>,
) -> Option<RawMatch> {
    let exact = match arm_column {
        Some(column) => Some(owner_offset(owner, arm_line, column)?),
        None => None,
    };
    if let Some(layout) = match_layout::owner_match_layout(owner).as_ref().as_ref()
        && let Some(arm) = layout.arms.iter().find(|arm| match exact {
            Some(offset) => arm.pattern_start == offset,
            None => arm.line == arm_line,
        })
    {
        return Some(RawMatch {
            masked: layout.masked.as_ref().to_string(),
            source: layout.source.as_ref().to_string(),
            arm_offset: arm.pattern_start,
            brace: layout.brace,
            keyword: layout.keyword,
            scrutinee: layout.scrutinee.clone(),
            scrutinee_source: layout.scrutinee_source.clone(),
        });
    }
    let relative = arm_line.checked_sub(owner.start_line)?;
    let masked = mask_comments_and_strings(&owner.body);
    let source = without_comments(&owner.body)?;
    let arm_offset = exact.unwrap_or_else(|| {
        masked
            .split_inclusive('\n')
            .take(relative)
            .map(str::len)
            .sum::<usize>()
    });
    if arm_offset == 0 || arm_offset > masked.len() {
        return None;
    }
    let before = masked.get(..arm_offset)?;
    let mut depth = 0usize;
    let mut brace = None;
    for (index, byte) in before.bytes().enumerate().rev() {
        match byte {
            b'}' | b')' | b']' => depth += 1,
            b'{' | b'(' | b'[' => {
                if depth == 0 {
                    brace = (byte == b'{').then_some(index);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let brace = brace?;
    let head = &before[..brace];
    let keyword = *whole_word_offsets(head, "match").last()?;
    let scrutinee = head[keyword + "match".len()..].trim().to_string();
    if scrutinee.is_empty() || scrutinee.contains(['{', '}', ';']) {
        return None;
    }
    let scrutinee_source = source
        .get(keyword + "match".len()..brace)
        .map_or_else(|| scrutinee.clone(), |text| text.trim().to_string());
    Some(RawMatch {
        masked,
        source,
        arm_offset,
        brace,
        keyword,
        scrutinee,
        scrutinee_source,
    })
}

/// Whether the scrutinee is one of the plain shapes the selector reads
/// (`self`, a name, `name / N`, `name.field`, a tuple of those), and with
/// `reading_references` a `*param` or `&param` (#19663).
fn is_readable_scrutinee_shape(scrutinee: &str, reading_references: bool) -> bool {
    scrutinee == "*self"
        || is_identifier(scrutinee) && !is_variant_name(scrutinee)
        || integer_scrutinee(scrutinee).is_some()
        || tuple_scrutinee::scrutinee_parameters(scrutinee).is_some()
        || reading_references && reference_scrutinee::scrutinee_reference(scrutinee).is_some()
        || scrutinee.split_once('.').is_some_and(|(base, field)| {
            is_identifier(base) && !is_variant_name(base) && is_identifier(field)
        })
}

/// `with_later_arms` asks for the changed and later arms' bodies, which only
/// a changed pattern's moved-input credit reads.
fn enclosing_match(
    owner: &FunctionSummary,
    arm_line: usize,
    with_later_arms: bool,
) -> Option<EnclosingMatch> {
    enclosing_match_reading(owner, arm_line, None, with_later_arms, false)
}

/// `enclosing_match`; `reading_references` also admits a `*param` or
/// `&param` scrutinee (#19663), which only the arm selector reads.
fn enclosing_match_reading(
    owner: &FunctionSummary,
    arm_line: usize,
    arm_column: Option<usize>,
    with_later_arms: bool,
    reading_references: bool,
) -> Option<EnclosingMatch> {
    // The arm is the one whose pattern starts at the column, never another
    // arm that starts on the same line.
    let exact = match arm_column {
        Some(column) => Some(owner_offset(owner, arm_line, column)?),
        None => None,
    };
    if exact.is_some_and(|offset| !line_holds_one_match_arms(owner, offset)) {
        return None;
    }
    if let Some(layout) = match_layout::owner_match_layout(owner).as_ref().as_ref()
        && let Some(arm_index) = match exact {
            Some(offset) => layout
                .arms
                .iter()
                .position(|arm| arm.pattern_start == offset),
            None => layout.arm_index_for_line(arm_line),
        }
        && is_readable_scrutinee_shape(&layout.scrutinee, reading_references)
    {
        let masked = layout.masked.as_ref();
        let earlier_patterns = layout.arms[..arm_index]
            .iter()
            .map(|arm| arm.pattern.clone())
            .collect();
        let borrow_ignored = reading_references
            && reference_scrutinee::patterns_ignore_borrow(
                layout.arms.iter().map(|arm| arm.pattern.as_str()),
            );
        let arms_from_changed = with_later_arms.then(|| {
            layout.arms[arm_index..]
                .iter()
                .map(|arm| (arm.pattern.clone(), arm.body.clone()))
                .collect()
        });
        let rest = masked.get(layout.arms_close + 1..);
        let match_is_tail = rest.is_some_and(|rest| rest.trim() == "}");
        let result_remapped = rest.is_some_and(|rest| {
            let rest = rest.trim_start();
            rest.starts_with(|c: char| ".?[%+-*/&|^<>=!".contains(c))
                || rest
                    .strip_prefix("as")
                    .is_some_and(|after| after.starts_with(char::is_whitespace))
                || let_binding_before(&masked[..layout.keyword]).is_some_and(|name| {
                    !binding_returned_bare(rest, &name)
                        && !tuple_return::binding_returned_in_tuple(rest, &name)
                })
        });
        return Some(EnclosingMatch {
            scrutinee: layout.scrutinee.clone(),
            earlier_patterns,
            reached: match_always_runs(&masked[..layout.keyword]),
            arms_from_changed,
            match_is_tail,
            result_remapped,
            borrow_ignored,
        });
    }
    let RawMatch {
        masked,
        source,
        arm_offset,
        brace,
        keyword,
        scrutinee,
        ..
    } = raw_enclosing_match(owner, arm_line, arm_column)?;
    if !is_readable_scrutinee_shape(&scrutinee, reading_references) {
        return None;
    }
    let earlier_patterns = earlier_arm_patterns(&masked, &source, brace + 1, arm_offset)?;
    let close = matching_close_brace(&masked, brace);
    let borrow_ignored = reading_references
        && close
            .and_then(|close| arms_with_bodies(&masked, &source, brace + 1, close))
            .is_some_and(|arms| {
                reference_scrutinee::patterns_ignore_borrow(
                    arms.iter().map(|(pattern, _)| pattern.as_str()),
                )
            });
    let arms_from_changed = with_later_arms
        .then_some(close)
        .flatten()
        .and_then(|close| arms_with_bodies(&masked, &source, arm_offset, close));
    let rest = close.and_then(|close| masked.get(close + 1..));
    let match_is_tail = rest.is_some_and(|rest| rest.trim() == "}");
    let result_remapped = rest.is_some_and(|rest| {
        let rest = rest.trim_start();
        rest.starts_with(|c: char| ".?[%+-*/&|^<>=!".contains(c))
            || rest
                .strip_prefix("as")
                .is_some_and(|after| after.starts_with(char::is_whitespace))
            || let_binding_before(&masked[..keyword]).is_some_and(|name| {
                !binding_returned_bare(rest, &name)
                    && !tuple_return::binding_returned_in_tuple(rest, &name)
            })
    });
    Some(EnclosingMatch {
        scrutinee,
        earlier_patterns,
        reached: match_always_runs(&masked[..keyword]),
        arms_from_changed,
        match_is_tail,
        result_remapped,
        borrow_ignored,
    })
}

/// The name a `let [mut] name[: Type] =` binding ends the text with, when the
/// last statement before a `match` keyword is exactly such a binding head.
fn let_binding_before(head: &str) -> Option<String> {
    let statement = head.trim_end().strip_suffix('=')?;
    let statement = statement.rsplit([';', '{', '}']).next()?.trim();
    let statement = statement.strip_prefix("let")?;
    if !statement.starts_with(char::is_whitespace) {
        return None;
    }
    let statement = statement.trim_start();
    let statement = statement
        .strip_prefix("mut")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(statement, str::trim_start);
    let name = statement.split(':').next()?.trim();
    is_identifier(name).then(|| name.to_string())
}

/// Whether the text after a `let name = match .. {..}` is `;` and the bare
/// `name` as the owner's final expression, so the arm result is returned as it
/// stands.
fn binding_returned_bare(rest: &str, name: &str) -> bool {
    rest.trim_start()
        .strip_prefix(';')
        .map(str::trim)
        .and_then(|tail| tail.strip_suffix('}'))
        .is_some_and(|tail| tail.trim() == name)
}

const INTEGER_TYPES: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// `name / N` or `name % N` (decision 6): a plain lowercase name, one
/// operator and a positive integer literal. `self` and anything longer
/// are not read.
fn integer_scrutinee(scrutinee: &str) -> Option<(&str, ScrutineeArithmetic)> {
    let (name, operator, literal) = match (scrutinee.split_once('/'), scrutinee.split_once('%')) {
        (Some((name, literal)), None) => (name, '/', literal),
        (None, Some((name, literal))) => (name, '%', literal),
        _ => return None,
    };
    let name = name.trim();
    if !is_identifier(name) || is_variant_name(name) || name == "self" {
        return None;
    }
    let divisor = integer_value(literal.trim()).filter(|divisor| *divisor > 0)?;
    Some((
        name,
        if operator == '/' {
            ScrutineeArithmetic::Div(divisor)
        } else {
            ScrutineeArithmetic::Rem(divisor)
        },
    ))
}

/// Whether the test's own statement on `line` starts with an assertion and
/// stands directly in the body of a `for` whose pattern binds `name`, with
/// nothing before it in that body that may skip a row (`continue`, `break`,
/// `return`, `?`) and no block, closure or call around it. An assertion a
/// check helper lends (#6482) sits outside the test body and never reads
/// the test's table (decision 7).
fn runs_in_table_loop(test: &TestSummary, line: usize, name: &str) -> bool {
    let Some(relative) = line.checked_sub(test.start_line) else {
        return false;
    };
    let masked = mask_comments_and_strings(&test.body);
    let offset = masked
        .split_inclusive('\n')
        .take(relative)
        .map(str::len)
        .sum::<usize>();
    if relative == 0 || offset >= masked.len() {
        return false;
    }
    let statement = masked[offset..].trim_start();
    if !(statement.starts_with("assert_eq!")
        || statement.starts_with("std::assert_eq!")
        || statement.starts_with("core::assert_eq!"))
    {
        return false;
    }
    let statement_start = masked.len() - statement.len();
    whole_word_offsets(&masked[..statement_start], "for")
        .into_iter()
        .rev()
        .any(|keyword| {
            let after = &masked[keyword + "for".len()..statement_start];
            let Some(in_at) = whole_word_offsets(after, "in").first().copied() else {
                return false;
            };
            if whole_word_offsets(&after[..in_at], name).is_empty() {
                return false;
            }
            let Some(open) = masked[keyword..statement_start]
                .find('{')
                .map(|at| keyword + at)
            else {
                return false;
            };
            let Some(close) = matching_close_brace(&masked, open) else {
                return false;
            };
            if close < statement_start {
                return false;
            }
            let before = strip_skip_guard(&masked[open + 1..statement_start]);
            let mut depth = 0i32;
            for byte in before.bytes() {
                match byte {
                    b'{' | b'(' | b'[' => depth += 1,
                    b'}' | b')' | b']' => depth -= 1,
                    _ => {}
                }
            }
            depth == 0
                && !before.contains('?')
                && ["continue", "break", "return"]
                    .iter()
                    .all(|word| whole_word_offsets(before, word).is_empty())
                && (before.trim().is_empty() || before.trim_end().ends_with([';', '}']))
        })
}

/// `before` without its opening `if SKIPPED.contains(&key) { continue; }`:
/// the one skip guard `syntax::skipping_table_column` resolves. Whether the
/// guard names a literal list and a loop key is that function's to
/// establish; this only lets the text scan step over its `continue`.
fn strip_skip_guard(before: &str) -> &str {
    let trimmed = before.trim_start();
    let Some(rest) = trimmed.strip_prefix("if") else {
        return before;
    };
    let Some(open) = rest.find('{') else {
        return before;
    };
    let condition: String = rest[..open]
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let Some(call) = condition.strip_suffix(')') else {
        return before;
    };
    let Some((list, key)) = call.split_once(".contains(&") else {
        return before;
    };
    if !is_identifier(list) || !is_identifier(key) {
        return before;
    }
    let Some(close) = matching_close_brace(rest, open) else {
        return before;
    };
    let block: String = rest[open..=close]
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    if block == "{continue;}" {
        &rest[close + 1..]
    } else {
        before
    }
}

/// The offset of the `}` that closes the `{` at `open`.
fn matching_close_brace(masked: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b'}').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// `(pattern, body)` of each arm in `masked[start..end]`, delimited like
/// `earlier_arm_patterns`. The scan must consume the range exactly.
fn arms_with_bodies(
    masked: &str,
    source: &str,
    start: usize,
    end: usize,
) -> Option<Vec<(String, String)>> {
    let bytes = masked.as_bytes();
    let mut arms = Vec::new();
    let mut arm_start = start;
    let mut index = start;
    let mut depth = 0usize;
    while index < end {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b'=' if depth == 0 && bytes.get(index + 1) == Some(&b'>') => {
                // The last arm may end at the closing brace without a `,`.
                let body_end = match arm_expression_end(masked, index + 2, end) {
                    Some(body_end) => body_end,
                    None if !masked.get(index + 2..end)?.contains("=>") => end,
                    None => return None,
                };
                arms.push((
                    source.get(arm_start..index)?.trim().to_string(),
                    source.get(index + 2..body_end)?.trim().to_string(),
                ));
                index = body_end;
                arm_start = index;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    (depth == 0 && masked.get(arm_start..end)?.trim().is_empty()).then_some(arms)
}

/// Whether the owner's body always reaches a `match` whose keyword ends
/// `masked_before_match`: everything between the body's opening `{` and
/// the keyword is complete `let` statements with no block, closure, branch,
/// short circuit, loop, early exit or macro, and the match's own statement
/// starts directly with it or with exactly `let <name> =`.
fn match_always_runs(masked_before_match: &str) -> bool {
    let Some(body_open) = masked_before_match.find('{') else {
        return false;
    };
    let prefix = &masked_before_match[body_open + 1..];
    let control = [
        "if", "else", "match", "loop", "while", "for", "return", "break", "continue",
    ];
    if prefix.contains(['{', '}', '?', '|', '!', '#'])
        || prefix.contains("=>")
        || prefix.contains("&&")
        || control
            .iter()
            .any(|keyword| !whole_word_offsets(prefix, keyword).is_empty())
    {
        return false;
    }
    let (statements, head) = prefix.rsplit_once(';').unwrap_or(("", prefix));
    let head = head.trim();
    let head_runs = head.is_empty()
        || head
            .strip_prefix("let ")
            .and_then(|binding| binding.strip_suffix('='))
            .is_some_and(|pattern| {
                let pattern = pattern.split_once(':').map_or(pattern, |(name, _)| name);
                let pattern = pattern.trim();
                is_identifier(pattern.strip_prefix("mut ").unwrap_or(pattern).trim())
            });
    head_runs
        && statements
            .split(';')
            .map(str::trim)
            .all(|statement| statement.is_empty() || statement.starts_with("let "))
}

/// Arm patterns in `masked[start..end]`, the part of a match body before
/// the changed arm. Each arm is `pattern => expression` ended by a
/// top-level `,`, or `pattern => { block }` with an optional `,`. The scan
/// must end exactly at an arm boundary, or the changed line does not start
/// an arm of this match.
fn earlier_arm_patterns(
    masked: &str,
    source: &str,
    start: usize,
    end: usize,
) -> Option<Vec<String>> {
    let bytes = masked.as_bytes();
    let mut patterns = Vec::new();
    let mut arm_start = start;
    let mut index = start;
    let mut depth = 0usize;
    while index < end {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b'=' if depth == 0 && bytes.get(index + 1) == Some(&b'>') => {
                patterns.push(source.get(arm_start..index)?.trim().to_string());
                index = arm_expression_end(masked, index + 2, end)?;
                arm_start = index;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    (depth == 0 && masked.get(arm_start..end)?.trim().is_empty()).then_some(patterns)
}

/// The offset just past an arm expression that starts at `from`: past its
/// block (and an optional `,`) or past its top-level `,`.
pub(super) fn arm_expression_end(masked: &str, from: usize, end: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut index = from;
    while index < end && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let block = bytes.get(index) == Some(&b'{');
    // #22773: an unbraced `if`, `match`, `unsafe` or loop needs no `,`.
    let block_like = starts_block_like(masked.get(index..end)?);
    let mut depth = 0usize;
    while index < end {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if block_like
                    && depth == 0
                    && bytes[index] == b'}'
                    && let Some(next) = next_pattern_after(masked, index + 1)
                {
                    return Some(next.min(end));
                }
                if block && depth == 0 {
                    let mut next = index + 1;
                    while next < end && bytes[next].is_ascii_whitespace() {
                        next += 1;
                    }
                    if bytes.get(next) == Some(&b',') {
                        next += 1;
                    }
                    return Some(next);
                }
            }
            b',' if depth == 0 => return Some(index + 1),
            // A block-like body this scan did not see end (a labeled block)
            // may have no comma; a second `=>` before the comma means the
            // next arm was swallowed.
            b'=' if depth == 0 && !block && bytes.get(index + 1) == Some(&b'>') => return None,
            _ => {}
        }
        index += 1;
    }
    None
}

/// Whether `expression` starts with a keyword whose block ends an arm without
/// a comma.
fn starts_block_like(expression: &str) -> bool {
    ["if", "match", "unsafe", "loop", "while", "for"]
        .iter()
        .any(|keyword| {
            expression
                .strip_prefix(keyword)
                .is_some_and(|rest| rest.starts_with([' ', '\n', '\r', '\t', '{', '(']))
        })
}

/// The offset of the pattern that starts after a block-like body whose block
/// closes just before `from`. `None` when something else follows: a `,`, an
/// `else`, the block of a condition that itself ends in one, a method call or
/// an operator. Only a name, a number or `_` is read as a pattern.
fn next_pattern_after(masked: &str, from: usize) -> Option<usize> {
    let rest = masked.get(from..)?;
    let next = rest.trim_start();
    let word = next
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .next()?;
    (!word.is_empty() && !matches!(word, "else" | "as")).then_some(from + rest.len() - next.len())
}

/// The type segment before the variant in a qualified input path
/// (`Mode` in `Mode::Hot`, `Mode::Hot(1)`), or `None` when unqualified.
fn input_qualifier(input: &str) -> Option<&str> {
    let input = input.trim();
    let path_end = input
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':'))
        .unwrap_or(input.len());
    let mut segments = input[..path_end].rsplit("::");
    segments.next()?;
    segments.next()
}

/// The first segment of a qualified input path with segments above its
/// type (`a` in `a::Mode::Hot`), or `None` for `Mode::Hot` and `Hot`. A
/// leading `::` roots the path at an extern crate, read as an empty root.
fn input_path_root(input: &str) -> Option<&str> {
    let input = input.trim();
    let path_end = input
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':'))
        .unwrap_or(input.len());
    let segments = input[..path_end].split("::").collect::<Vec<_>>();
    (segments.len() > 2).then(|| segments[0])
}

struct ParameterDeclaration {
    mutable: bool,
    type_name: Option<String>,
    /// Whether the type is written as a path (`other::Kind`).
    qualified: bool,
    /// Whether the type is exactly `&T` / `&'a T` (#19663).
    shared_reference: bool,
    /// Whether the type does not start with `&` (#19663).
    by_value: bool,
}

/// How `name` is declared in the owner's one-line signature: whether it is
/// `mut name` or `&mut T`, and the last path segment of its type with
/// references and generic arguments dropped (`Option` for `Option<i32>`).
fn parameter_declaration(owner: &FunctionSummary, name: &str) -> Option<ParameterDeclaration> {
    let signature = owner.body.lines().next()?;
    let open = signature.find('(')?;
    let close = matching_parenthesis(signature, open)?;
    let entries = split_top_level_arguments(&signature[open + 1..close])?;
    let entry = entries.into_iter().find(|entry| {
        entry
            .split_once(':')
            .is_some_and(|(pattern, _)| parameter_name(pattern) == name)
    })?;
    let (pattern, ty) = entry.split_once(':')?;
    let ty = ty.trim();
    let mutable = pattern.trim().starts_with("mut ")
        || ty.starts_with("&mut")
        || ty.starts_with("&'") && ty.contains(" mut ");
    let base = ty.trim_start_matches('&');
    let base = match base.strip_prefix('\'') {
        Some(rest) => rest.split_once(' ').map_or("", |(_, rest)| rest),
        None => base,
    };
    let base = base.trim().strip_prefix("mut ").unwrap_or(base.trim());
    let base = base.split('<').next().unwrap_or(base).trim();
    let type_name = base
        .rsplit("::")
        .next()
        .filter(|name| is_identifier(name))
        .map(str::to_string);
    Some(ParameterDeclaration {
        mutable,
        type_name,
        qualified: base.contains("::"),
        shared_reference: reference_scrutinee::is_shared_reference_type(ty),
        by_value: reference_scrutinee::is_by_value_type(ty),
    })
}

/// The owner's body after its signature, masked: from the body's `{` or the
/// second line, whichever comes first, so a statement written on the
/// signature line (`{ let x = x + 1; match x { .. } }`) is still read.
fn owner_body_after_signature(owner: &FunctionSummary) -> String {
    let masked = mask_comments_and_strings(&owner.body);
    let next_line = masked.find('\n').map(|at| at + 1);
    let body_open = masked.find('{').map(|at| at + 1);
    let start = next_line.into_iter().chain(body_open).min();
    start.map_or(String::new(), |start| masked[start..].to_string())
}

/// Whether the parameter may hold something other than the caller's
/// argument when the match reads it. The whole body is read, not only the
/// part before the arm, because a loop can reassign it after the match. A
/// binding position (`let x`, `Some(x) =`, `for x in`, `|x|`, `W { f: x }`),
/// an assignment, or, for a `mut`/`&mut` parameter, any method call or
/// further use refuses. Plain reads of an immutable parameter do not. A use
/// inside call arguments (`f(x)`) also refuses: telling it from a pattern
/// position needs a parser.
fn parameter_may_change(owner: &FunctionSummary, name: &str, mutable: bool) -> bool {
    parameter_may_change_in(&owner_body_after_signature(owner), name, mutable)
}

/// `parameter_may_change` over an owner body after its signature, masked.
fn parameter_may_change_in(body: &str, name: &str, mutable: bool) -> bool {
    whole_word_offsets(body, name).into_iter().any(|offset| {
        let prefix = body[..offset].trim_end();
        let suffix = body[offset + name.len()..].trim_start();
        if prefix.ends_with("match") && suffix.starts_with('{') {
            return false;
        }
        // #17328: after an opening delimiter or a comma the name may start
        // a pattern that rebinds it (`let (d, e) = ..`, `Some(d) =>`). A
        // name that an arithmetic or comparison operator follows is an
        // expression operand instead (`Some(d + 1)`, `(d * 2, 0)`): no
        // pattern spells a binding that way.
        let opens_operand = ["(", ",", "{", "["]
            .iter()
            .any(|marker| prefix.ends_with(marker))
            && reads_as_operator_operand(suffix);
        mutable
            || (!opens_operand
                && [
                    "let", "mut", "ref", "for", "|", "(", ",", "{", "@", "[", "&",
                ]
                .iter()
                .any(|marker| prefix.ends_with(marker)))
            || (prefix.ends_with(':') && !prefix.ends_with("::"))
            || (suffix.starts_with('=') && !suffix.starts_with("=="))
            || [
                "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>=", "@", "in ",
            ]
            .iter()
            .any(|marker| suffix.starts_with(marker))
            || (suffix.starts_with(':') && !suffix.starts_with("::"))
    })
}

/// Whether `suffix` (the text after a name) opens with a binary arithmetic or
/// comparison operator, so the name is that operator's left operand. An
/// assignment, a compound assignment, `=>`, `->`, `..`, `|`, `||` and `&`
/// are not in the list: each can follow a binding or a mutation.
fn reads_as_operator_operand(suffix: &str) -> bool {
    let compound = ["+=", "-=", "*=", "/=", "%=", "<<=", ">>="];
    if compound.iter().any(|marker| suffix.starts_with(marker)) || suffix.starts_with("->") {
        return false;
    }
    [
        "==", "!=", "<=", ">=", "&&", "+", "-", "*", "/", "%", "<", ">",
    ]
    .iter()
    .any(|marker| suffix.starts_with(marker))
}

/// Whether a `mut self`/`&mut self`/`self: &mut Self`/`self: Pin<&mut
/// Self>` method may change `self` before or between reads of the match:
/// any use of `self` other than the match's own scrutinee refuses. An
/// immutable receiver cannot be reassigned. The signature is read up to the
/// body's `{`, so a receiver on a later signature line is still seen.
fn receiver_may_change(owner: &FunctionSummary) -> bool {
    let masked = mask_comments_and_strings(&owner.body);
    let masked_signature = masked.split('{').next().unwrap_or_default();
    let mutable = whole_word_offsets(masked_signature, "self")
        .into_iter()
        .any(|offset| {
            if masked_signature[..offset].trim_end().ends_with("mut") {
                return true;
            }
            // A typed receiver: `mut` anywhere in its type (`&mut Self`,
            // `Pin<&mut Self>`) lets the body change the scrutinee.
            masked_signature[offset + "self".len()..]
                .trim_start()
                .strip_prefix(':')
                .is_some_and(|rest| {
                    let receiver_type = rest.split([',', ')']).next().unwrap_or_default();
                    !whole_word_offsets(receiver_type, "mut").is_empty()
                })
        });
    if !mutable {
        return false;
    }
    let body = owner_body_after_signature(owner);
    whole_word_offsets(&body, "self").into_iter().any(|offset| {
        let prefix = body[..offset].trim_end().trim_end_matches('*').trim_end();
        let suffix = body[offset + "self".len()..].trim_start();
        !(prefix.ends_with("match") && suffix.starts_with('{'))
    })
}

/// Whether `offset` of `masked`, a text with its comments and strings masked,
/// lies in the token tree of a `stringify!`, whose tokens never run.
fn inside_stringify(masked: &str, offset: usize) -> bool {
    let mut closed = 0usize;
    for (at, byte) in masked[..offset].bytes().enumerate().rev() {
        match byte {
            b')' | b']' | b'}' => closed += 1,
            b'(' | b'[' | b'{' if closed > 0 => closed -= 1,
            b'(' | b'[' | b'{' => {
                let quotes = masked[..at]
                    .trim_end()
                    .strip_suffix('!')
                    .and_then(|head| head.trim_end().strip_suffix("stringify"))
                    .is_some_and(|head| !head.ends_with(|c: char| c.is_alphanumeric() || c == '_'));
                if quotes {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// [`super::reveal::test_body_shadows_owner`] for a test that may be named
/// like `owner`: its own signature shadows nothing (#20458).
pub(in crate::analysis) fn test_shadows_owner(test: &TestSummary, owner: &str) -> bool {
    match body_without_own_name(test, owner) {
        std::borrow::Cow::Borrowed(_) => super::reveal::test_body_shadows_owner(test, owner),
        std::borrow::Cow::Owned(body) => {
            let unnamed = TestSummary {
                body: body.into(),
                ..test.clone()
            };
            super::reveal::test_body_shadows_owner(&unnamed, owner)
        }
    }
}

/// The test's text with its own name blanked in its signature when it is
/// named like `owner` (#20458): `fn sign()` declares the test and is no use of
/// `Cmp::sign`, nor does it shadow a method or a `super::` path. A bare call of
/// that name would run the test itself, which returns nothing to compare.
/// Offsets are kept. A mention in the body stays a mention.
fn body_without_own_name<'t>(test: &'t TestSummary, owner: &str) -> std::borrow::Cow<'t, str> {
    let body = test.body.as_str();
    let borrowed = std::borrow::Cow::Borrowed(body);
    if rust_ident_name(test.name.as_str()) != rust_ident_name(owner) {
        return borrowed;
    }
    let masked = mask_comments_and_strings(body);
    let signature = masked.find('{').map_or("", |open| &masked[..open]);
    let Some((name, len)) = test_fn_name_spelling_in_signature(signature, owner) else {
        return borrowed;
    };
    std::borrow::Cow::Owned(format!(
        "{}{}{}",
        &body[..name],
        "_".repeat(len),
        &body[name + len..]
    ))
}

/// Byte span of this test function's name in its signature when it is named
/// like `owner` (#20458, #21552): `fn pick`, `fn r#pick`, and `fn r#try`
/// for owner `try` or `r#try`.
fn test_fn_name_spelling_in_signature(signature: &str, owner: &str) -> Option<(usize, usize)> {
    let bare = rust_ident_name(owner);
    if bare.is_empty() {
        return None;
    }
    let bytes = signature.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut search_from = 0;
    while let Some(rel) = signature[search_from..].find("fn") {
        let fn_at = search_from + rel;
        let after_fn = fn_at + 2;
        let whitespace = signature[after_fn..].len() - signature[after_fn..].trim_start().len();
        let at = after_fn + whitespace;
        if signature[at..].starts_with("r#")
            && signature[at + 2..].starts_with(bare)
            && !bytes
                .get(at.wrapping_sub(1))
                .is_some_and(|byte| is_word(*byte))
        {
            let after = at + 2 + bare.len();
            if !bytes.get(after).is_some_and(|byte| is_word(*byte)) {
                return Some((at, 2 + bare.len()));
            }
        }
        if signature[at..].starts_with(bare) {
            let before = at.checked_sub(1).and_then(|index| bytes.get(index));
            let after = at + bare.len();
            if !before.is_some_and(|byte| is_word(*byte))
                && !bytes.get(after).is_some_and(|byte| is_word(*byte))
            {
                return Some((at, bare.len()));
            }
        }
        search_from = fn_at + 2;
    }
    None
}

/// One direct owner call: `owner(..)`, `Path::owner(..)` or
/// `<receiver>.owner(..)`, with its byte span in the scanned text.
struct OwnerCall<'a> {
    span: (usize, usize),
    receiver: Option<&'a str>,
    arguments: Vec<&'a str>,
}

/// Owner calls in one line or operand. A method owner is read only through
/// `<receiver>.owner(..)` with a plain path or literal receiver; a free
/// owner only through `owner(..)` or `Path::owner(..)` whose first segment
/// is one of `local_roots`. Calls of the other form, through another root,
/// or whose receiver is computed, are left out, so a caller that counts
/// mentions sees the gap.
fn owner_calls_in<'a>(
    text: &'a str,
    owner: &str,
    method: bool,
    local_roots: &[String],
    method_forms: Option<&str>,
) -> Vec<OwnerCall<'a>> {
    let masked = mask_comments_and_strings(text);
    let mut calls = Vec::new();
    for offset in whole_word_offsets(&masked, owner) {
        let after = offset + owner.len();
        let open = after + (masked[after..].len() - masked[after..].trim_start().len());
        if masked.as_bytes().get(open) != Some(&b'(') {
            continue;
        }
        let Some(close) = matching_parenthesis(text, open) else {
            continue;
        };
        let Some(arguments) = split_top_level_arguments(&text[open + 1..close]) else {
            continue;
        };
        let arguments = arguments
            .into_iter()
            .filter(|argument| !argument.is_empty())
            .collect::<Vec<_>>();
        let prefix = masked[..offset].trim_end();
        if method {
            if let Some(entry_type) = method_forms
                && prefix.ends_with("::")
            {
                // UFCS: `Type::owner(&value, ..)` reads as `value.owner(..)`.
                let start = path_start(&masked[..prefix.len()]);
                let mut segments = masked[start..prefix.len() - 2]
                    .split("::")
                    .collect::<Vec<_>>();
                let type_segment = segments.pop();
                let rooted = segments
                    .first()
                    .is_none_or(|root| local_roots.iter().any(|local| local == root));
                if type_segment == Some(entry_type)
                    && rooted
                    && let Some((first, rest)) = arguments.split_first()
                    && let Some(receiver) = ufcs_receiver(first)
                {
                    calls.push(OwnerCall {
                        span: (start, close + 1),
                        receiver: Some(receiver),
                        arguments: rest.to_vec(),
                    });
                }
                continue;
            }
            let Some(receiver_end) = prefix.strip_suffix('.').map(str::len) else {
                continue;
            };
            let mut receiver_start = path_start(&masked[..receiver_end]);
            if method_forms.is_some()
                && receiver_start == receiver_end
                && masked[..receiver_end].ends_with(')')
            {
                // `Type::new(..).owner(..)`: the receiver is a constructor
                // call. Its type is the caller's to establish.
                let Some(open_paren) = matching_open_parenthesis(&masked, receiver_end - 1) else {
                    continue;
                };
                receiver_start = path_start(&masked[..open_paren]);
            }
            // Masking keeps byte length but not character boundaries inside
            // strings and comments, so the original text is sliced checked.
            let Some(receiver) = text.get(receiver_start..receiver_end).map(str::trim) else {
                continue;
            };
            let preceding = masked[..receiver_start].trim_end();
            if receiver.is_empty() || preceding.ends_with(['.', ')', ']', '?']) {
                continue;
            }
            calls.push(OwnerCall {
                span: (receiver_start, close + 1),
                receiver: Some(receiver),
                arguments,
            });
        } else {
            if prefix.ends_with('.') {
                continue;
            }
            let start = if prefix.ends_with("::") {
                let start = path_start(&masked[..prefix.len()]);
                let root = masked[start..offset].split("::").next().unwrap_or_default();
                if !local_roots.iter().any(|local| local == root) {
                    continue;
                }
                start
            } else {
                offset
            };
            calls.push(OwnerCall {
                span: (start, close + 1),
                receiver: None,
                arguments,
            });
        }
    }
    calls
}

/// The `(` matching the `)` at `close`, scanning back through `masked`.
fn matching_open_parenthesis(masked: &str, close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in masked.as_bytes()[..=close].iter().enumerate().rev() {
        match byte {
            b')' => depth += 1,
            b'(' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The receiver a UFCS call's first argument passes: a plain path or
/// constructor call, optionally behind `&`/`&mut`. Anything else (a cast,
/// a field, a method chain) is not read.
fn ufcs_receiver(argument: &str) -> Option<&str> {
    let argument = super::helper_transfer::strip_borrow_prefix(argument);
    (!argument.is_empty()).then_some(argument)
}

/// Where the ASCII path (`a::B`) that ends `text` starts: just past the last
/// character outside `[A-Za-z0-9_:]`, on a character boundary.
fn path_start(text: &str) -> usize {
    text.char_indices()
        .rev()
        .find(|(_, ch)| !(crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == ':'))
        .map_or(0, |(index, ch)| index + ch.len_utf8())
}

fn whole_word_offsets(text: &str, word: &str) -> Vec<usize> {
    if word.is_empty() {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let is_word = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
    text.match_indices(word)
        .map(|(offset, _)| offset)
        .filter(|offset| {
            let before = offset.checked_sub(1).and_then(|index| bytes.get(index));
            let after = bytes.get(offset + word.len());
            !before.is_some_and(|byte| is_word(*byte)) && !after.is_some_and(|byte| is_word(*byte))
        })
        .collect()
}

/// The distinct line starts of the lines holding `offsets`, in order.
/// Whether the owner name at `offset` is a call (`name(`, `.name(`) or a
/// plain value use: an operand right after `=`, `(`, `,`, `&` or `[` that
/// ends at `;`, `)`, `,` or `]` and does not sit in a pattern. Anything else
/// (a `let`/`fn`/`use` binding, a closure parameter, a tuple or variant
/// pattern such as `let (price_cents, _) = ..`, a path segment) may rebind
/// or shadow the name, so the reading cannot trust a call that follows it.
fn is_call_or_plain_value_use(masked: &str, offset: usize, name: &str) -> bool {
    let after = masked[offset + name.len()..].trim_start();
    if after.starts_with('(') {
        return true;
    }
    let before = masked[..offset].trim_end();
    let value_position = before.ends_with(['(', ',', '&', '['])
        || (before.ends_with('=')
            && !["==", "!=", "<=", ">="]
                .iter()
                .any(|operator| before.ends_with(operator)));
    value_position
        && after.starts_with([';', ')', ',', ']'])
        && !in_binding_pattern(masked, offset, offset + name.len())
}

/// Whether the word spanning `start..end` may sit in a binding pattern. The
/// reading is deliberately coarse, since withholding credit is the safe
/// direction: a single `|` since the previous `;` may open closure
/// parameters, and a plain `=`, a `=>` or an ` in ` before the next `;`,
/// at any brace depth, may end a `let`, `if let`, `match` arm or `for`
/// pattern (`let (a, S { b }) = ..`, `S { a: (b, _), .. } => ..`).
fn in_binding_pattern(masked: &str, start: usize, end: usize) -> bool {
    let statement_start = masked[..start].rfind(';').map_or(0, |index| index + 1);
    let prefix = &masked[statement_start..start];
    if prefix.replace("||", "").contains('|') {
        return true;
    }
    let rest = &masked[end..];
    let rest = &rest[..rest.find(';').unwrap_or(rest.len())];
    let bytes = rest.as_bytes();
    let binds = bytes.iter().enumerate().any(|(index, byte)| {
        *byte == b'='
            && index
                .checked_sub(1)
                .and_then(|previous| bytes.get(previous))
                .is_none_or(|previous| !matches!(previous, b'=' | b'!' | b'<' | b'>'))
            && bytes.get(index + 1).is_none_or(|next| *next != b'=')
    });
    binds || rest.split_whitespace().any(|word| word == "in")
}

fn line_starts_of(text: &str, offsets: &[usize]) -> Vec<usize> {
    let mut starts = offsets
        .iter()
        .map(|offset| text[..*offset].rfind('\n').map_or(0, |index| index + 1))
        .collect::<Vec<_>>();
    starts.dedup();
    starts
}

#[cfg(test)]
mod body_without_own_name_tests;
#[cfg(test)]
mod match_layout_tests;
#[cfg(test)]
mod tests;
