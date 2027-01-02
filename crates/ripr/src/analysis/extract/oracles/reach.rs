//! Execution reach for oracle extraction (RIPR-SPEC-0231 rule 8, #7638).
//!
//! A test statement that never runs cannot notice a wrong value, so it is
//! not an oracle. This reading is lexical and deliberately narrow: it marks
//! a line unreached only when every code byte on it sits inside one of
//! three never-executed regions, and it keeps every other line reached.
//!
//! - the block of an `if` or `while` whose whole condition is the literal
//!   `false` or `!true` (an `else` block still runs);
//! - a `let NAME = |..| ..;` closure statement when `NAME` is never named
//!   again in the text that follows (a closure that is never referenced is
//!   never called);
//! - the statements after an unconditional `return`, `panic!`,
//!   `unreachable!`, `todo!`, `unimplemented!`, `std::process::exit(..)` or
//!   `std::process::abort()` statement, up to the end of the same block or the first item
//!   declaration (a nested `fn` stays callable from earlier code);
//! - the statements after a statement that always diverges on a constant
//!   (#14968): a `let`-`else` whose single-variant pattern can never match
//!   its literal value (`let Some(x) = None else { .. };`, `Ok` against
//!   `Err(..)`, `Err` against `Ok(..)`, `None` against `Some(..)`, each
//!   optionally with a turbofish), or a statement that starts with a literal
//!   `Err(..)?` or `None?`, also spelled `Result::Err(..)?` or `Option::None?`
//!   (#15005). A `return` at the root of that `else` block is
//!   one execution admission reads, so it governs like a plain `return`.
//!
//! Unbalanced delimiters, and regions inside a macro invocation's input,
//! read as reached. Both adapters filter their oracle facts through
//! [`retain_reached_oracles`] so they agree by construction.
//!
//! One kind of oracle stays for a later authority: a strong `assert!` or
//! `assert_eq!` inside a literal-false block, an uncalled closure or after a
//! `return`. RIPR-SPEC-0197 execution admission already refuses that
//! assertion's owner pin and names why ("not credited"), so removing it here
//! would only hide that explanation and could let a weaker sibling oracle
//! read as the test's evidence. After `panic!`, `unreachable!`, `todo!`,
//! `unimplemented!`, `process::exit(..)` or `process::abort()` that admission
//! sees no exit, so
//! every oracle there is dropped.

use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::OracleFact;
use crate::domain::OracleStrength;

use super::patterns::contains_macro_invocation;

/// A never-executed line, and whether every code byte on it lies in a
/// region RIPR-SPEC-0197 execution admission already refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unreached {
    /// Inside a literal-false block, an uncalled closure or after a
    /// `return`: an admission-governed assertion stays for that refusal.
    AdmissionRefused,
    /// Some code byte is unreached only after a diverging macro,
    /// `process::exit(..)` or `process::abort()`, which that admission does
    /// not read.
    Unrefused,
}

/// Drop the oracles whose fact line `unreached_lines` marks unreached.
/// `text` is the scanned function text whose first line is `start_line`.
pub(crate) fn retain_reached_oracles(oracles: &mut Vec<OracleFact>, text: &str, start_line: usize) {
    let unreached = unreached_lines(text);
    if unreached.is_empty() {
        return;
    }
    oracles.retain(|oracle| {
        let Some(offset) = oracle.line.checked_sub(start_line) else {
            return true;
        };
        match unreached.get(&offset) {
            None => true,
            Some(Unreached::AdmissionRefused) => is_admission_governed(oracle),
            Some(Unreached::Unrefused) => false,
        }
    });
}

/// A strong `assert!` / `assert_eq!` oracle: the spellings whose owner pin
/// RIPR-SPEC-0197 execution admission decides.
fn is_admission_governed(oracle: &OracleFact) -> bool {
    if oracle.strength != OracleStrength::Strong {
        return false;
    }
    let masked = mask_comments_and_strings(&oracle.text);
    if contains_macro_invocation(&masked, "assert_eq!") {
        return true;
    }
    contains_macro_invocation(&masked, "assert!")
        && !super::patterns::boolean_assertion_with_concrete_equality(&oracle.text)
}

/// Zero-based line offsets of `text` whose every code byte never executes.
pub(crate) fn unreached_lines(text: &str) -> BTreeMap<usize, Unreached> {
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let Some(groups) = Groups::new(bytes) else {
        return BTreeMap::new();
    };
    lines_inside(bytes, &dead_regions(&masked, &groups))
}

/// Zero-based line offsets of `text` with any code byte that never
/// executes, or every line when the delimiters do not balance. A positive
/// reading that must not rest on dead code (`return; assert_eq!(..)` on one
/// line) refuses these lines; [`unreached_lines`] keeps a mixed line reached.
pub(crate) fn lines_touching_unreached(text: &str) -> Option<BTreeSet<usize>> {
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let groups = Groups::new(bytes)?;
    let dead = dead_regions(&masked, &groups);
    let mut lines = BTreeSet::new();
    let mut line = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            line += 1;
        } else if !byte.is_ascii_whitespace()
            && dead
                .iter()
                .any(|region| region.start <= index && index < region.end)
        {
            lines.insert(line);
        }
    }
    Some(lines)
}

/// The never-executed regions of `masked`, outside macro inputs.
fn dead_regions(masked: &str, groups: &Groups) -> Vec<Region> {
    let bytes = masked.as_bytes();
    let mut dead: Vec<Region> = Vec::new();
    let mut previous: Option<u8> = None;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if !is_ident_start(byte) || (index > 0 && is_ident_byte(bytes[index - 1])) {
            previous = Some(byte);
            index += 1;
            continue;
        }
        let end = ident_end(bytes, index);
        let at_statement_start = previous.is_none_or(|byte| matches!(byte, b'{' | b';' | b'}'));
        match &masked[index..end] {
            "if" | "while" => {
                if let Some(block_end) = never_entered_block_end(bytes, end, groups) {
                    dead.push(Region::refused(index, block_end));
                }
            }
            "let" if at_statement_start => {
                if let Some(statement_end) = uncalled_closure_statement_end(masked, end, groups) {
                    dead.push(Region::refused(index, statement_end));
                } else if let Some(region) = after_refuted_let_else(masked, end, groups) {
                    dead.push(region);
                }
            }
            _ if at_statement_start => {
                if let Some(region) = after_diverging_statement(masked, index, groups) {
                    dead.push(region);
                }
            }
            _ => {}
        }
        previous = Some(bytes[end - 1]);
        index = end;
    }
    dead.retain(|region| {
        region.start < region.end && !groups.inside_macro_input(region.start, region.end)
    });
    dead
}

/// A never-executed byte range `start..end`.
#[derive(Clone, Copy, Debug)]
struct Region {
    start: usize,
    end: usize,
    /// RIPR-SPEC-0197 execution admission already refuses an assertion here.
    admission_refused: bool,
}

impl Region {
    fn refused(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            admission_refused: true,
        }
    }
}

/// Matched delimiter pairs of masked text. `None` when unbalanced.
struct Groups {
    /// `close[open]` is the matching closer of the opener at `open`.
    close: std::collections::HashMap<usize, usize>,
    /// Groups that are a macro invocation's input (`name!(..)`, `name! {..}`,
    /// `macro_rules! name {..}`).
    macro_inputs: Vec<(usize, usize)>,
    /// An unadorned local value item's name and the block in which it is visible,
    /// including uses before its declaration.
    variant_items: Vec<(Option<usize>, &'static str)>,
}

impl Groups {
    fn new(bytes: &[u8]) -> Option<Self> {
        let mut close = std::collections::HashMap::new();
        let mut macro_inputs = Vec::new();
        let mut variant_items = Vec::new();
        let mut stack: Vec<(u8, usize)> = Vec::new();
        for (index, &byte) in bytes.iter().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => stack.push((byte, index)),
                b')' | b']' | b'}' => {
                    let (open_byte, open) = stack.pop()?;
                    let expected = match open_byte {
                        b'(' => b')',
                        b'[' => b']',
                        _ => b'}',
                    };
                    if byte != expected {
                        return None;
                    }
                    close.insert(open, index);
                    if opens_macro_input(bytes, open) {
                        macro_inputs.push((open, index));
                    }
                }
                b'c' | b'f' if index == 0 || !is_ident_byte(bytes[index - 1]) => {
                    let end = ident_end(bytes, index);
                    // An attributed item may be compiled out (e.g. #[cfg(any())]).
                    if matches!(&bytes[index..end], b"const" | b"fn")
                        && last_code_byte_before(bytes, index)
                            .is_none_or(|at| matches!(bytes[at], b'{' | b';' | b'}'))
                    {
                        let name = skip_whitespace(bytes, end);
                        if let Some(variant) = variant_name(&bytes[name..ident_end(bytes, name)]) {
                            let scope = stack.last().map(|&(_, open)| open);
                            variant_items.push((scope, variant));
                        }
                    }
                }
                _ => {}
            }
        }
        stack.is_empty().then_some(Self {
            close,
            macro_inputs,
            variant_items,
        })
    }

    fn close_of(&self, open: usize) -> Option<usize> {
        self.close.get(&open).copied()
    }

    /// Only claim a bare item in the very block that declares it. An
    /// associated item in an enclosing impl is not a method-local binding.
    fn local_variant_item(&self, masked: &str, at: usize, variant: &str) -> bool {
        if self.variant_items.is_empty() {
            return false;
        }
        let scope = self
            .close
            .iter()
            .filter_map(|(&open, &close)| (open < at && at < close).then_some(open))
            .max();
        if !self
            .variant_items
            .iter()
            .any(|&(owner, name)| owner == scope && name == variant)
        {
            return false;
        }
        // A completed let in this block can rebind a function name, even
        // when the item declaration appears later. Skip nested blocks and
        // look only at the binding pattern, never the initializer.
        let bytes = masked.as_bytes();
        let mut pos = scope.map_or(0, |open| open + 1);
        while pos < at {
            if let Some(close) = self.close_of(pos) {
                pos = close + 1;
            } else if (pos == 0 || !is_ident_byte(bytes[pos - 1]))
                && let Some(end) = word_end(bytes, pos, "let")
            {
                if let Some(semi) = statement_semicolon(bytes, end, self)
                    && semi < at
                {
                    let pattern_end = top_level_assignment(bytes, end, semi, self).unwrap_or(semi);
                    if names_word(&masked[end..pattern_end], variant) {
                        return false;
                    }
                    pos = semi + 1;
                } else {
                    pos = end;
                }
            } else {
                pos += 1;
            }
        }
        true
    }

    fn inside_macro_input(&self, start: usize, end: usize) -> bool {
        self.macro_inputs
            .iter()
            .any(|&(open, close)| open < start && end <= close)
    }
}

/// `name!(`, `name![`, `name! {` or `macro_rules! name {`.
fn opens_macro_input(bytes: &[u8], open: usize) -> bool {
    let Some(before) = last_code_byte_before(bytes, open) else {
        return false;
    };
    if bytes[before] == b'!' {
        return before > 0 && is_ident_byte(bytes[before - 1]);
    }
    if !is_ident_byte(bytes[before]) {
        return false;
    }
    let mut start = before;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    last_code_byte_before(bytes, start).is_some_and(|bang| bytes[bang] == b'!')
}

fn last_code_byte_before(bytes: &[u8], at: usize) -> Option<usize> {
    (0..at)
        .rev()
        .find(|&index| !bytes[index].is_ascii_whitespace())
}

/// After `if` / `while` at `after_keyword`: the end (exclusive) of the
/// block when the whole condition is `false` or `!true`.
fn never_entered_block_end(bytes: &[u8], after_keyword: usize, groups: &Groups) -> Option<usize> {
    let mut at = skip_whitespace(bytes, after_keyword);
    if bytes.get(at) == Some(&b'!') {
        at = word_end(bytes, skip_whitespace(bytes, at + 1), "true")?;
    } else {
        at = word_end(bytes, at, "false")?;
    }
    let open = skip_whitespace(bytes, at);
    if bytes.get(open) != Some(&b'{') {
        return None;
    }
    groups.close_of(open).map(|close| close + 1)
}

/// After `let` at `after_let`: the end (exclusive) of a
/// `let [mut] NAME = [move] |..| ..;` statement whose `NAME` is never named
/// again in the following text.
fn uncalled_closure_statement_end(
    masked: &str,
    after_let: usize,
    groups: &Groups,
) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut at = skip_whitespace(bytes, after_let);
    if let Some(after_mut) = word_end(bytes, at, "mut") {
        at = skip_whitespace(bytes, after_mut);
    }
    if !bytes.get(at).copied().is_some_and(is_ident_start) {
        return None;
    }
    let name_end = ident_end(bytes, at);
    let name = &masked[at..name_end];
    if matches!(name, "mut" | "ref") {
        return None;
    }
    at = skip_whitespace(bytes, name_end);
    if bytes.get(at) != Some(&b'=') || bytes.get(at + 1) == Some(&b'=') {
        return None;
    }
    at = skip_whitespace(bytes, at + 1);
    if let Some(after_move) = word_end(bytes, at, "move") {
        at = skip_whitespace(bytes, after_move);
    }
    if bytes.get(at) != Some(&b'|') {
        return None;
    }
    let semicolon = statement_semicolon(bytes, at, groups)?;
    let rest = &masked[semicolon + 1..];
    (!names_word(rest, name)).then_some(semicolon + 1)
}

/// At an identifier `start` that begins a statement: the never-executed
/// region after the statement when it diverges unconditionally.
fn after_diverging_statement(masked: &str, start: usize, groups: &Groups) -> Option<Region> {
    let bytes = masked.as_bytes();
    let head_end = diverging_head_end(masked, start)
        .or_else(|| constant_try_head_end(masked, start, groups))?;
    let semicolon = statement_semicolon(bytes, head_end, groups)?;
    let region_start = semicolon + 1;
    let region_end = region_end_in_block(masked, region_start, groups)?;
    Some(Region {
        start: region_start,
        end: region_end,
        admission_refused: masked[start..].starts_with("return"),
    })
}

/// After `let` at `after_let`: the never-executed region after a
/// `let PATTERN = VALUE else { .. };` statement whose pattern is one variant
/// (`Some(..)`, `Ok(..)`, `Err(..)` or `None`) that the literal `VALUE` of
/// another variant can never match, so the `else` block always runs and
/// diverges (#14968).
fn after_refuted_let_else(masked: &str, after_let: usize, groups: &Groups) -> Option<Region> {
    let bytes = masked.as_bytes();
    let semicolon = statement_semicolon(bytes, after_let, groups)?;
    let equals = top_level_assignment(bytes, after_let, semicolon, groups)?;
    let else_at = top_level_else(masked, equals + 1, semicolon, groups)?;
    let block = skip_whitespace(bytes, else_at + "else".len());
    if bytes.get(block) != Some(&b'{')
        || skip_whitespace(bytes, groups.close_of(block)? + 1) != semicolon
    {
        return None;
    }
    let pattern = whole_variant(masked, after_let, equals, groups)?;
    let value = whole_variant(masked, equals + 1, else_at, groups)?;
    let refuted = matches!(
        (pattern, value),
        ("Some", "None") | ("None", "Some") | ("Ok", "Err") | ("Err", "Ok")
    );
    if !refuted {
        return None;
    }
    let region_start = semicolon + 1;
    let region_end = region_end_in_block(masked, region_start, groups)?;
    // RIPR-SPEC-0197 execution admission reads a `return` at the root of
    // the `else` block as an earlier return and names it, so a strong
    // assertion after it stays for that refusal, as after a plain `return`.
    Some(Region {
        start: region_start,
        end: region_end,
        admission_refused: block_has_root_return(masked, block, groups)?,
    })
}

/// Whether the block opening at `open` holds a `return` at its own depth,
/// outside any nested group.
fn block_has_root_return(masked: &str, open: usize, groups: &Groups) -> Option<bool> {
    let bytes = masked.as_bytes();
    let close = groups.close_of(open)?;
    let mut at = open + 1;
    while at < close {
        match bytes[at] {
            b'(' | b'[' | b'{' => at = groups.close_of(at)? + 1,
            byte if is_ident_start(byte) && !is_ident_byte(bytes[at - 1]) => {
                if word_end(bytes, at, "return").is_some() {
                    return Some(true);
                }
                at = ident_end(bytes, at);
            }
            _ => at += 1,
        }
    }
    Some(false)
}

/// At a statement start: the end of a literal `Err(..)?` or `None?` head
/// (optionally with a turbofish), which always returns early (#14968). The
/// variant may be spelled through its type, `Result::Err(..)?` or
/// `Option::None?`, with an optional turbofish on the type (#15005).
fn constant_try_head_end(masked: &str, start: usize, groups: &Groups) -> Option<usize> {
    let bytes = masked.as_bytes();
    let (variant, end) = match qualified_variant_start(masked, start, groups) {
        Some((type_name, variant_start)) => {
            let (variant, end) = qualified_variant_head(masked, variant_start, groups)?;
            let pairs = matches!((type_name, variant), ("Result", "Err") | ("Option", "None"));
            pairs.then_some((variant, end))?
        }
        None => variant_head(masked, start, groups)?,
    };
    let question = skip_whitespace(bytes, end);
    (matches!(variant, "Err" | "None") && bytes.get(question) == Some(&b'?'))
        .then_some(question + 1)
}

/// At `start`: a `Result::` or `Option::` type prefix (optionally
/// `Result::<..>::`), and the start of the variant name after it.
fn qualified_variant_start<'a>(
    masked: &'a str,
    start: usize,
    groups: &Groups,
) -> Option<(&'a str, usize)> {
    let bytes = masked.as_bytes();
    let name_end = ident_end(bytes, start);
    let type_name = &masked[start..name_end];
    if !matches!(type_name, "Result" | "Option") {
        return None;
    }
    let mut at = name_end;
    if masked[at..].starts_with("::<") {
        at = turbofish_end(bytes, at + 2, groups)?;
    }
    masked[at..]
        .starts_with("::")
        .then_some((type_name, at + 2))
        .filter(|(_, variant)| bytes.get(*variant).copied().is_some_and(is_ident_start))
}

/// A variant expression named through its type: unlike a bare `Err`, a
/// local `fn Err` or `const None` cannot rebind `Result::Err`, so no local
/// item check applies.
fn qualified_variant_head(
    masked: &str,
    start: usize,
    groups: &Groups,
) -> Option<(&'static str, usize)> {
    let bytes = masked.as_bytes();
    let name_end = ident_end(bytes, start);
    let variant = variant_name(&bytes[start..name_end])?;
    if variant == "None" {
        return bytes
            .get(name_end)
            .is_none_or(|byte| !is_ident_byte(*byte))
            .then_some((variant, name_end));
    }
    let open = skip_whitespace(bytes, name_end);
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    Some((variant, groups.close_of(open)? + 1))
}

/// The variant when `masked[start..end]`, trimmed, is exactly one literal
/// `None`, `Some(..)`, `Ok(..)` or `Err(..)` (optionally with a turbofish).
fn whole_variant(masked: &str, start: usize, end: usize, groups: &Groups) -> Option<&'static str> {
    let bytes = masked.as_bytes();
    let at = skip_whitespace(bytes, start);
    let mut trimmed_end = end;
    while trimmed_end > at && bytes[trimmed_end - 1].is_ascii_whitespace() {
        trimmed_end -= 1;
    }
    let (variant, head_end) = variant_head(masked, at, groups)?;
    (head_end == trimmed_end).then_some(variant)
}

fn variant_name(word: &[u8]) -> Option<&'static str> {
    match word {
        b"None" => Some("None"),
        b"Some" => Some("Some"),
        b"Ok" => Some("Ok"),
        b"Err" => Some("Err"),
        _ => None,
    }
}

/// At `start`: a `None`, `Some(..)`, `Ok(..)` or `Err(..)` variant
/// expression or pattern, optionally with a turbofish, and its end.
fn variant_head(masked: &str, start: usize, groups: &Groups) -> Option<(&'static str, usize)> {
    let bytes = masked.as_bytes();
    if start > 0 && is_ident_byte(bytes[start - 1]) {
        return None;
    }
    let name_end = ident_end(bytes, start);
    let variant = variant_name(&bytes[start..name_end])?;
    if groups.local_variant_item(masked, start, variant) {
        return None;
    }
    let mut at = name_end;
    if masked[at..].starts_with("::<") {
        at = turbofish_end(bytes, at + 2, groups)?;
    }
    if variant == "None" {
        return bytes
            .get(at)
            .is_none_or(|byte| !is_ident_byte(*byte))
            .then_some((variant, at));
    }
    let open = skip_whitespace(bytes, at);
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    Some((variant, groups.close_of(open)? + 1))
}

/// From the `<` at `open`: the end (exclusive) of its matching `>`, skipping
/// nested `(..)` and `[..]` groups. `None` at a `{`, `;` or a closer.
fn turbofish_end(bytes: &[u8], open: usize, groups: &Groups) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = open;
    while at < bytes.len() {
        match bytes[at] {
            b'<' => depth += 1,
            b'>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            b'(' | b'[' => at = groups.close_of(at)?,
            b'{' | b';' | b')' | b']' | b'}' => return None,
            _ => {}
        }
        at += 1;
    }
    None
}

/// The first top-level `=` in `from..to` that is an assignment, not part of
/// `==`, `!=`, `<=`, `>=` or `=>`.
fn top_level_assignment(bytes: &[u8], from: usize, to: usize, groups: &Groups) -> Option<usize> {
    let mut at = from;
    while at < to {
        match bytes[at] {
            b'(' | b'[' | b'{' => at = groups.close_of(at)?,
            b'=' => {
                let before = at.checked_sub(1).map(|index| bytes[index]);
                let after = bytes.get(at + 1).copied();
                if !matches!(before, Some(b'=' | b'!' | b'<' | b'>'))
                    && !matches!(after, Some(b'=' | b'>'))
                {
                    return Some(at);
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// The first top-level `else` keyword in `from..to`.
fn top_level_else(masked: &str, from: usize, to: usize, groups: &Groups) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut at = from;
    while at < to {
        match bytes[at] {
            b'(' | b'[' | b'{' => at = groups.close_of(at)?,
            byte if is_ident_start(byte) && !(at > 0 && is_ident_byte(bytes[at - 1])) => {
                if word_end(bytes, at, "else").is_some() {
                    return Some(at);
                }
                at = ident_end(bytes, at) - 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// The end of a diverging statement's head: `return`, a diverging macro
/// name with its `!` (optionally `std::` / `core::` qualified) followed by
/// its delimiter, or `std::process::exit` / `process::exit` /
/// `std::process::abort` / `process::abort` followed by `(` (#15005).
fn diverging_head_end(masked: &str, start: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut segments = Vec::new();
    let mut at = start;
    loop {
        let end = ident_end(bytes, at);
        segments.push(&masked[at..end]);
        if bytes.get(end) == Some(&b':')
            && bytes.get(end + 1) == Some(&b':')
            && bytes.get(end + 2).copied().is_some_and(is_ident_start)
        {
            at = end + 2;
            continue;
        }
        at = end;
        break;
    }
    if segments == ["return"] {
        let next = bytes.get(at).copied();
        return next
            .is_none_or(|byte| byte.is_ascii_whitespace() || matches!(byte, b';' | b'('))
            .then_some(at);
    }
    if bytes.get(at) == Some(&b'!') {
        let (last, prefix) = segments.split_last()?;
        let qualified = matches!(prefix, [] | ["std"] | ["core"]);
        let diverges = matches!(*last, "panic" | "unreachable" | "todo" | "unimplemented");
        let delimiter = skip_whitespace(bytes, at + 1);
        return (qualified && diverges && matches!(bytes.get(delimiter), Some(b'(' | b'[' | b'{')))
            .then_some(delimiter);
    }
    let exits = matches!(
        segments.as_slice(),
        ["std", "process", "exit" | "abort"] | ["process", "exit" | "abort"]
    );
    let open = skip_whitespace(bytes, at);
    (exits && bytes.get(open) == Some(&b'(')).then_some(open)
}

/// The first `;` at the statement's own depth from `from`, skipping nested
/// groups. `None` when the enclosing group closes first.
fn statement_semicolon(bytes: &[u8], from: usize, groups: &Groups) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b';' => return Some(at),
            b'(' | b'[' | b'{' => at = groups.close_of(at)? + 1,
            b')' | b']' | b'}' => return None,
            _ => at += 1,
        }
    }
    None
}

/// From `from`, the end (exclusive) of the never-executed tail: the closing
/// `}` of the enclosing block, or an earlier item declaration or attribute
/// at statement start. `None` when the enclosing group is not a block.
fn region_end_in_block(masked: &str, from: usize, groups: &Groups) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut previous = b';';
    let mut at = from;
    while at < bytes.len() {
        let byte = bytes[at];
        let at_statement_start = matches!(previous, b'{' | b';' | b'}');
        match byte {
            _ if byte.is_ascii_whitespace() => at += 1,
            b'}' => return Some(at),
            b')' | b']' => return None,
            b'(' | b'[' | b'{' => {
                let close = groups.close_of(at)?;
                previous = bytes[close];
                at = close + 1;
            }
            b'#' if at_statement_start => return Some(at),
            _ if is_ident_start(byte) && !(at > 0 && is_ident_byte(bytes[at - 1])) => {
                let end = ident_end(bytes, at);
                if at_statement_start && is_item_keyword(&masked[at..end]) {
                    return Some(at);
                }
                previous = bytes[end - 1];
                at = end;
            }
            _ => {
                previous = byte;
                at += 1;
            }
        }
    }
    None
}

fn is_item_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "struct"
            | "enum"
            | "union"
            | "impl"
            | "trait"
            | "mod"
            | "use"
            | "const"
            | "static"
            | "type"
            | "extern"
            | "pub"
            | "unsafe"
            | "async"
            | "macro_rules"
    )
}

/// Line offsets whose every non-whitespace byte lies inside `regions`.
fn lines_inside(bytes: &[u8], regions: &[Region]) -> BTreeMap<usize, Unreached> {
    let mut lines = BTreeMap::new();
    if regions.is_empty() {
        return lines;
    }
    // (inside any region, inside an admission-refused region)
    let reach = |index: usize| {
        regions
            .iter()
            .filter(|region| region.start <= index && index < region.end)
            .fold((false, false), |(_, refused), region| {
                (true, refused || region.admission_refused)
            })
    };
    let mut line = 0usize;
    let mut has_code = false;
    let mut all_inside = true;
    let mut all_refused = true;
    let mut close_line = |line: usize, has_code: bool, all_inside: bool, all_refused: bool| {
        if has_code && all_inside {
            let kind = if all_refused {
                Unreached::AdmissionRefused
            } else {
                Unreached::Unrefused
            };
            lines.insert(line, kind);
        }
    };
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            close_line(line, has_code, all_inside, all_refused);
            line += 1;
            has_code = false;
            all_inside = true;
            all_refused = true;
            continue;
        }
        if byte.is_ascii_whitespace() || !all_inside {
            has_code |= !byte.is_ascii_whitespace();
            continue;
        }
        has_code = true;
        let (inside, refused) = reach(index);
        all_inside = inside;
        all_refused &= refused;
    }
    close_line(line, has_code, all_inside, all_refused);
    lines
}

fn skip_whitespace(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

/// End of `word` at `at` when it stands there as a whole identifier.
fn word_end(bytes: &[u8], at: usize, word: &str) -> Option<usize> {
    let end = at + word.len();
    (bytes.get(at..end) == Some(word.as_bytes())
        && bytes.get(end).is_none_or(|byte| !is_ident_byte(*byte)))
    .then_some(end)
}

pub(super) fn names_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0usize;
    while let Some(relative) = text[from..].find(word) {
        let at = from + relative;
        let after = at + word.len();
        if (at == 0 || !is_ident_byte(bytes[at - 1]))
            && bytes.get(after).is_none_or(|byte| !is_ident_byte(*byte))
        {
            return true;
        }
        from = at + word.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn ident_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while bytes.get(end).copied().is_some_and(is_ident_byte) {
        end += 1;
    }
    end
}

fn is_ident_start(byte: u8) -> bool {
    (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_'
}

fn is_ident_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}
