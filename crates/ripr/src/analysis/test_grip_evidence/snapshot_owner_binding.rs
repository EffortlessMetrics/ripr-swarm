//! Owner-result binding for snapshot oracles on return-value seams.
//!
//! A snapshot observes only the value it names (#8120/#8121). The seam-kind
//! match that admits `OracleKind::Snapshot` for a `ReturnValue` seam cannot
//! tell a snapshot of the owner's result from a snapshot of some other value
//! in the same test, so the snapshot discriminates the seam only when it
//! names the owner call or a plain local bound to a direct owner call.
//! Everything else stays unconfirmed: under-credit, never over-credit.

use super::call_text_contains_named_call;
use super::related_tests::strip_comments_and_strings;
use crate::analysis::extract::{
    complete_macro_arguments, group_end, mask_comments_and_strings, rust_identity_spans,
};
use crate::analysis::facts::{OracleFact, TestSummary};

/// Whether `oracle` (a snapshot) observes the result of `owner_name`.
pub(super) fn snapshot_observes_owner_result(
    owner_name: &str,
    oracle: &OracleFact,
    test: &TestSummary,
) -> bool {
    if owner_name.is_empty() {
        return false;
    }
    if let Some((path, _)) = mask_comments_and_strings(&oracle.text).split_once('!') {
        let path = path.split_whitespace().collect::<String>();
        if matches!(
            path.rsplit("::").next(),
            Some("assert_json_snapshot" | "assert_compact_json_snapshot")
        ) {
            let Some(args) = complete_macro_arguments(&oracle.text, &format!("{path}!")) else {
                return false;
            };
            let Some(operand) = json_snapshot_operand(&args) else {
                return false;
            };
            // String literals keep their quotes, so a `"label"` element
            // reads as a literal instead of vanishing.
            let masked = mask_keeping_string_quotes(operand);
            return whole_json_value(&masked, owner_name, &|name| {
                name_is_direct_owner_result(
                    name,
                    owner_name,
                    oracle,
                    test,
                    BindingReach::WholeOwnerCall,
                )
            });
        }
    }
    let snapshot = squash_whitespace(&strip_oracle_text(&oracle.text));
    if call_text_contains_named_call(&snapshot, owner_name) {
        return true;
    }
    free_identifiers(&snapshot).iter().any(|name| {
        // A binder in the assertion's own arguments (`{ let x = 7; x }`,
        // `Some(x) => x`, `|x| ..`, `x = 3`) is not the local read earlier.
        !binds_by_pattern(&snapshot, name)
            && !borrows_mutably(&snapshot, name)
            && !assigns_name(&snapshot, name)
            && name_is_direct_owner_result(
                name,
                owner_name,
                oracle,
                test,
                BindingReach::DirectOwnerCall,
            )
    })
}

// Insta 1.49 rewrites an inline expectation into the name slot. The
// following optional debug expression describes the value without comparing it.
fn json_snapshot_operand(args: &[String]) -> Option<&str> {
    let inline = |arg: &str| mask_comments_and_strings(arg).trim_start().starts_with('@');
    let args = match args {
        [rest @ .., last] if only_comments(last) => rest,
        _ => args,
    };
    match args {
        [value] => Some(value),
        [value, expected] if inline(expected) => Some(value),
        [value, debug, expected] if inline(expected) && !json_redaction_map(debug) => Some(value),
        [_, value] => Some(value),
        [_, value, debug] if !inline(debug) && !json_redaction_map(debug) => Some(value),
        _ => None,
    }
}

// A comment after a trailing comma is not an argument. A string or character
// literal also masks to blanks, but it is one.
fn only_comments(arg: &str) -> bool {
    mask_comments_and_strings(arg).trim().is_empty()
        && rust_identity_spans(arg).literal_ranges.is_empty()
}

// Serialized snapshots accept a map of selector => replacement entries,
// optionally prefixed with `match ..`. A block expression is also a valid
// debug description, so a brace by itself does not identify a redaction.
fn json_redaction_map(arg: &str) -> bool {
    let (masked, quotes) = crate::analysis::extract::mask_with_string_delimiter_quotes(arg);
    let Some((prefix, block)) = masked.split_once('{') else {
        return false;
    };
    let prefix = prefix.trim();
    if !prefix.is_empty()
        && prefix
            .strip_prefix("match")
            .is_none_or(|rest| rest.trim() != "..")
    {
        return false;
    }
    let Some(body) = block.trim_end().strip_suffix('}') else {
        return false;
    };
    if quotes == 0 && body.trim().is_empty() {
        return true;
    }
    let mut depth = 0usize;
    for (at, ch) in body.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 && body[at..].starts_with("=>") => return true,
            _ => {}
        }
    }
    false
}

// References and grouping preserve JSON serialization of the underlying value.
fn json_value_expression(mut text: &str) -> &str {
    loop {
        text = text.trim();
        if let Some(value) = text.strip_prefix('&') {
            text = value;
        } else if text.starts_with('(') && group_end(text, 0) == Some(text.len() - 1) {
            text = &text[1..text.len() - 1];
        } else {
            return text;
        }
    }
}

/// Whether the JSON operand `masked` serializes the owner's whole result
/// (#8121 review): the owner call or a name bound to it, after any `?`,
/// `.unwrap()`, `.clone()` or `.await` ending, or a `vec![..]`, array or
/// tuple whose elements are such values or literals, with at least one
/// owner value. A projection such as `% 2` or `.len()` stays unread.
fn whole_json_value(masked: &str, owner: &str, bound: &dyn Fn(&str) -> bool) -> bool {
    let value = whole_operand(masked);
    if whole_owner_call(value, owner) || (plain_identifier(value) && bound(value)) {
        return true;
    }
    let Some(elements) = collection_elements(value) else {
        return false;
    };
    let mut owner_seen = false;
    for element in &elements {
        if whole_json_value(element, owner, bound) {
            owner_seen = true;
        } else if !plain_literal(element) {
            return false;
        }
    }
    owner_seen
}

/// `text` without grouping, value endings and field reads. A field read of the
/// result (`record.items`) keeps the credit it had before the projection rule:
/// which field changed is decided on the field's own seam.
fn whole_operand(text: &str) -> &str {
    let mut text = whole_value(text, CloneEnding::Read);
    while let Some((base, field)) = text.rsplit_once('.') {
        let field = field.trim();
        let index = !field.is_empty() && field.bytes().all(|b| b.is_ascii_digit());
        if base.trim().is_empty() || !(index || plain_identifier(field)) {
            break;
        }
        text = whole_value(base, CloneEnding::Read);
    }
    text
}

/// Whether a trailing `.clone()` is read as the whole value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CloneEnding {
    Read,
    /// `.clone()` on a type without `Clone` copies what it derefs to, so a
    /// local bound to it may hold only part of the result (#20672 review).
    Refuse,
}

/// `text` without grouping and value endings, in any nesting:
/// `(own(2).unwrap()).clone()` reads as `own(2)`.
fn whole_value(mut text: &str, clone: CloneEnding) -> &str {
    loop {
        let next = strip_value_endings(json_value_expression(text), clone);
        if next.len() == text.len() {
            return next;
        }
        text = next;
    }
}

/// `text` masked, with each terminated string's delimiter quotes restored.
fn mask_keeping_string_quotes(text: &str) -> String {
    let mut masked = mask_comments_and_strings(text).into_bytes();
    for (open, close, _) in crate::analysis::extract::string_literal_spans(text) {
        for at in [open, close] {
            if let Some(byte) = masked.get_mut(at) {
                *byte = b'"';
            }
        }
    }
    String::from_utf8(masked).unwrap_or_default()
}

/// The elements of a `vec![..]`, an array literal, or a tuple whose
/// grouping parentheses [`json_value_expression`] already removed. The comma
/// left at the end of `(value,)` tells a one-element tuple from a group.
fn collection_elements(value: &str) -> Option<Vec<String>> {
    let inner = if let Some(rest) = value.strip_prefix("vec!") {
        let rest = rest.trim_start();
        (rest.starts_with(['[', '(', '{']) && group_end(rest, 0) == Some(rest.len() - 1))
            .then(|| &rest[1..rest.len() - 1])?
    } else if value.starts_with('[') && group_end(value, 0) == Some(value.len() - 1) {
        &value[1..value.len() - 1]
    } else {
        value
    };
    let elements: Vec<String> = super::split_top_level_commas(inner)
        .into_iter()
        .map(|element| element.trim().to_string())
        .filter(|element| !element.is_empty())
        .collect();
    let listed = !std::ptr::eq(inner, value);
    (listed || elements.len() > 1 || value.ends_with(',')).then_some(elements)
}

/// A numeric, boolean or string literal element (contents masked, quotes kept).
fn plain_literal(text: &str) -> bool {
    let text = text.trim();
    matches!(text, "true" | "false")
        || (text.len() >= 2 && text.starts_with('"') && text.ends_with('"'))
        || (text.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.'))
}

/// `text` without trailing `?`, `.unwrap()`, `.expect(..)`, `.await` or, when
/// `clone` reads it, `.clone()` endings, which pass the owner's whole value on
/// (#8121 review).
fn strip_value_endings(mut text: &str, clone: CloneEnding) -> &str {
    loop {
        let trimmed = text.trim_end();
        let next = trimmed
            .strip_suffix('?')
            .or_else(|| strip_method_ending(trimmed, "unwrap"))
            .or_else(|| strip_expect_ending(trimmed))
            .or_else(|| {
                (clone == CloneEnding::Read)
                    .then(|| strip_method_ending(trimmed, "clone"))
                    .flatten()
            })
            .or_else(|| {
                trimmed
                    .strip_suffix("await")
                    .and_then(|rest| rest.trim_end().strip_suffix('.'))
            });
        match next {
            Some(rest) => text = rest,
            None => return trimmed,
        }
    }
}

/// `text` without a trailing `.expect(<message>)`: one argument, which
/// `.unwrap()`'s reading treats like the empty call (#20672 review).
fn strip_expect_ending(text: &str) -> Option<&str> {
    let open = text.rfind("expect")? + "expect".len();
    let after = text[open..].trim_start();
    let paren = text.len() - after.len();
    if !after.starts_with('(') || group_end(text, paren) != Some(text.len() - 1) {
        return None;
    }
    // The text may have its strings blanked or stripped, so the message can
    // read as blanks or nothing; only a second argument refuses.
    let message = &text[paren + 1..text.len() - 1];
    if super::split_top_level_commas(message).len() > 1 {
        return None;
    }
    text[..open - "expect".len()].trim_end().strip_suffix('.')
}

fn strip_method_ending<'a>(text: &'a str, method: &str) -> Option<&'a str> {
    let rest = text
        .strip_suffix(')')?
        .trim_end()
        .strip_suffix('(')?
        .trim_end();
    rest.strip_suffix(method)?.trim_end().strip_suffix('.')
}

fn plain_identifier(text: &str) -> bool {
    text.as_bytes()
        .first()
        .is_some_and(|&b| is_identifier_start(b))
        && text.bytes().all(is_identifier_byte)
}

fn whole_owner_call(text: &str, owner: &str) -> bool {
    let text = json_value_expression(text.trim_end_matches(';'));
    let Some((callee, _)) = text.split_once('(') else {
        return false;
    };
    let callee_path = callee.trim().trim_start_matches("::");
    let path = match callee_path.find("::<") {
        Some(at)
            if crate::analysis::extract::turbofish_len(&callee_path[at..])
                == callee_path.len() - at =>
        {
            &callee_path[..at]
        }
        _ => callee_path,
    };
    let segments = path
        .split("::")
        .flat_map(|part| part.split('.'))
        .map(str::trim);
    segments.clone().all(plain_identifier)
        && segments.last() == Some(owner)
        && group_end(text, callee.len()) == Some(text.len() - 1)
}

fn strip_oracle_text(text: &str) -> String {
    text.lines()
        .map(strip_comments_and_strings)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Identifiers read as plain names: not a field/method (`.x`), a path
/// segment (`a::x`), a macro or a callee.
fn free_identifiers(code: &str) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut names = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if !is_identifier_start(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_identifier_byte(bytes[index]) {
            index += 1;
        }
        // A lifetime (`'x`) or a literal suffix (`1e5`, `0xFF`) is no local.
        if code[..start].ends_with(|ch: char| ch == '\'' || ch.is_ascii_digit()) {
            continue;
        }
        let before = code[..start].trim_end().chars().next_back();
        let after = code[index..].trim_start().chars().next();
        let qualified = matches!(before, Some('.') | Some(':'));
        let callee_or_macro = matches!(after, Some('(') | Some('!') | Some(':'));
        if !qualified && !callee_or_macro {
            names.push(code[start..index].to_string());
        }
    }
    names
}

fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// How strictly a `let` initializer must name the owner call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindingReach {
    /// The initializer is the owner call itself, with an optional `?`,
    /// `.unwrap()` or `.expect(..)`; a `mut` binding withdraws the credit.
    DirectOwnerCall,
    /// A local serialized as a whole JSON operand: the owner call, with
    /// optional `?`, `.unwrap()`, `.expect(..)` or `.await` endings and no
    /// other projection. `.clone()` is refused: it can copy a deref target.
    WholeOwnerCall,
    /// An unqualified owner call with no projection or receiver.
    BareOwnerCall,
    /// The initializer contains an owner call anywhere and the binding may be
    /// `mut`; an assignment, shadow or pattern binder still withdraws it.
    OwnerCallInInitializer,
}

impl BindingReach {
    pub(crate) fn matches_initializer(self, initializer: &str, owner: &str) -> bool {
        match self {
            Self::WholeOwnerCall => whole_owner_call(
                whole_value(initializer.trim_end_matches(';'), CloneEnding::Refuse),
                owner,
            ),
            Self::OwnerCallInInitializer => text_calls(initializer, owner),
            Self::DirectOwnerCall | Self::BareOwnerCall => {
                initializer_is_owner_call(initializer, owner, self)
            }
        }
    }
}

/// The latest statement before `oracle_line` that introduces or reassigns
/// `name` must be a plain `let name = <expr naming the owner call>;`.
/// A `mut` binding, a destructuring pattern, a compound assignment, or a
/// rebinding to anything else withdraws the credit.
fn name_is_direct_owner_result(
    name: &str,
    owner_name: &str,
    oracle: &OracleFact,
    test: &TestSummary,
    reach: BindingReach,
) -> bool {
    let oracle_line = oracle.line;
    // The assertion's own line is read up to the assertion macro, so a
    // shadow or closure parameter earlier on that line counts.
    let macro_name = oracle.text.trim().split('!').next().unwrap_or("").trim();
    // Literals and comments are blanked over the whole body first: a `}` or
    // `;` on its own line inside a multi-line string is not code.
    let body = blank_literals_and_comments(&test.body);
    let before: Vec<String> = body
        .lines()
        .enumerate()
        .take_while(|(offset, _)| test.start_line + offset <= oracle_line)
        .map(|(offset, line)| {
            if test.start_line + offset < oracle_line {
                return strip_comments_and_strings(line);
            }
            match line.rfind(macro_name).filter(|_| !macro_name.is_empty()) {
                Some(at) => strip_comments_and_strings(&line[..at]),
                None => strip_comments_and_strings(line),
            }
        })
        .collect();
    walk_bindings(&before.join("\n"), name, owner_name, reach, true)
}

/// Whether the live binding of `name` at the end of `code` is bound to the
/// owner's result. `code` is Rust with comments and strings already masked and
/// ends exactly where the asserting operation begins, so a binding that
/// follows the assertion, sits in a closed block, or is replaced by a later
/// `let` or assignment (even on the same line) never reaches it. A statement
/// still open at the cut is judged too.
pub(crate) fn local_is_owner_result_before(
    code: &str,
    name: &str,
    owner_name: &str,
    reach: BindingReach,
) -> bool {
    walk_bindings(code, name, owner_name, reach, true)
}

/// Some macro invocation in `code` (`m!(..)`, `m!{..}`, `m![..]`, path
/// qualified, an unclosed one runs to the end) has `name` as a whole word in
/// its arguments and is not one of the macros that only read them.
fn macro_argument_names(code: &str, name: &str) -> bool {
    let bytes = code.as_bytes();
    // Any `use` or `extern crate` item before the assertion can rename,
    // glob-import or re-root a macro (`use foo::bump as dbg;`, `use foo as
    // std;`, `use foo::*;`), so the allowlist is off for the whole body.
    let reads_only = !code
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '#'))
        .any(|word| word == "use" || word == "extern");
    for (bang, _) in code.match_indices('!') {
        if bytes.get(bang + 1) == Some(&b'=') {
            continue;
        }
        let macro_path = macro_path_before(&code[..bang]);
        if macro_path.is_empty() {
            continue;
        }
        let after = &code[bang + 1..];
        let after = after.trim_start();
        let Some(opener) = after
            .chars()
            .next()
            .filter(|ch| matches!(ch, '(' | '[' | '{'))
        else {
            continue;
        };
        let mut depth = 0usize;
        let mut end = after.len();
        for (at, ch) in after.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = at;
                        break;
                    }
                }
                _ => {}
            }
        }
        let _ = opener;
        if contains_word(&after[..end], name) && !(reads_only && macro_only_reads(&macro_path)) {
            return true;
        }
    }
    false
}

/// The full macro path ending at the end of `head`, whitespace around `::`
/// ignored (`my :: dbg` reads as `my::dbg`), so a qualifier is never dropped.
fn macro_path_before(head: &str) -> String {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '#');
    let mut rest = head.trim_end();
    let mut segments: Vec<String> = Vec::new();
    let mut leading = false;
    loop {
        let word: String = rest
            .chars()
            .rev()
            .take_while(|ch| is_word(*ch))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        rest = rest[..rest.len() - word.len()].trim_end();
        if !word.is_empty() {
            segments.push(word);
            leading = false;
        }
        match rest.strip_suffix("::") {
            Some(before) => {
                leading = true;
                rest = before.trim_end();
            }
            None => break,
        }
    }
    segments.reverse();
    let joined = segments.join("::");
    if leading && !joined.is_empty() {
        format!("::{joined}")
    } else {
        joined
    }
}

/// Standard and snapshot macros that evaluate their arguments without
/// binding or rewriting a name in the caller, by exact name.
fn macro_only_reads_name(name: &str) -> bool {
    matches!(
        name,
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "assert_matches"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "assert_snapshot"
            | "assert_debug_snapshot"
            | "assert_display_snapshot"
            | "assert_yaml_snapshot"
            | "assert_json_snapshot"
            | "assert_toml_snapshot"
            | "assert_ron_snapshot"
            | "assert_csv_snapshot"
            | "assert_compact_debug_snapshot"
            | "assert_compact_json_snapshot"
            | "assert_binary_snapshot"
            | "format"
            | "format_args"
            | "print"
            | "println"
            | "eprint"
            | "eprintln"
            | "matches"
            | "vec"
            | "dbg"
            | "concat"
            | "stringify"
            | "with_settings"
            | "panic"
            | "todo"
            | "unimplemented"
            | "unreachable"
    )
}

/// The macro at `path` (`dbg`, `std::dbg`, `insta::assert_snapshot`) is one
/// of those, spelled bare or rooted at `std`, `core`, `insta` or
/// `expect_test`; any other qualification or a raw identifier is a user
/// macro. A bare name shadowed by a module-level macro is not detected.
fn macro_only_reads(path: &str) -> bool {
    if path.contains('#') {
        return false;
    }
    let path = path.strip_prefix("::").unwrap_or(path);
    let segments: Vec<&str> = path.split("::").collect();
    let Some(last) = segments.last() else {
        return false;
    };
    let rooted = segments.len() == 1
        || (segments.len() == 2 && matches!(segments[0], "std" | "core" | "insta" | "expect_test"));
    rooted && macro_only_reads_name(last)
}

/// `text` with every whitespace run replaced by one space, and a space after
/// a keyword that is followed directly by punctuation (`for(a, x) in`,
/// `let[x] =`, `match(x) {`), so keywords are matched as `kw ` everywhere.
fn squash_whitespace(text: &str) -> String {
    const KEYWORDS: [&str; 12] = [
        "for", "let", "if", "while", "match", "fn", "move", "in", "else", "loop", "unsafe", "async",
    ];
    let mut squashed = String::with_capacity(text.len());
    let mut last_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_space {
                squashed.push(' ');
            }
            last_space = true;
        } else {
            squashed.push(ch);
            last_space = false;
        }
    }
    let chars: Vec<char> = squashed.chars().collect();
    let mut out = String::with_capacity(squashed.len() + 8);
    let mut at = 0;
    while at < chars.len() {
        if !(crate::analysis::is_name_letter(chars[at]) || chars[at] == '_') {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let start = at;
        while at < chars.len() && (crate::analysis::is_name_letter(chars[at]) || chars[at] == '_') {
            at += 1;
        }
        let word: String = chars[start..at].iter().collect();
        out.push_str(&word);
        let raw = start >= 2 && chars[start - 2] == 'r' && chars[start - 1] == '#';
        if !raw
            && KEYWORDS.contains(&word.as_str())
            && chars.get(at).is_some_and(|next| *next != ' ')
        {
            out.push(' ');
        }
    }
    out
}

/// The statement in progress. `skeleton` elides what sits inside braces
/// (`{}`), so a binder inside a closure body is not read as a binder of the
/// enclosing statement; `full` keeps everything, for the initializer and the
/// pattern of a `let`.
#[derive(Default)]
struct Pending {
    skeleton: String,
    full: String,
}

impl Pending {
    fn push(&mut self, ch: char) {
        self.skeleton.push(ch);
        self.full.push(ch);
    }

    fn is_blank(&self) -> bool {
        self.skeleton.trim().is_empty()
    }

    fn starts_with_let(&self) -> bool {
        without_attributes(self.skeleton.trim_start()).starts_with("let ")
    }
}

/// One open `{`: the enclosing statement it interrupts.
struct OpenBrace {
    /// The enclosing statement when this brace is part of it (a closure or
    /// `async` body, a struct literal or block in a `let` initializer) with
    /// its brace depth and parenthesis nesting; `None` for a plain block,
    /// which ends its header statement.
    resumes: Option<(Pending, usize, usize)>,
    /// A struct-like or pattern brace: its text stays visible to binder
    /// detection (`Foo { x }`), unlike a closure body.
    keep_text: bool,
    /// The body of a `match`: a `{` before an arm's `=>` is a pattern.
    in_match: bool,
    /// The enclosing brace level's text so far.
    outer_text: String,
}

/// Walk `code` statement by statement, keeping the bindings of `name` in
/// scope, innermost last, each with the brace depth it was introduced at.
/// Every `{` opens a scope, wherever it sits (a block, a closure or `async`
/// body inside a call, a block in a `let` initializer): its statements are
/// judged at their own `;`, and its closing brace drops the bindings made
/// inside it so a shadow in a finished block never masks the outer value.
/// Only parentheses and brackets (an argument list, an array repeat `[x; n]`)
/// keep a `;` from ending a statement.
fn walk_bindings(
    code: &str,
    name: &str,
    owner_name: &str,
    reach: BindingReach,
    judge_open_statement: bool,
) -> bool {
    // Keywords are matched followed by one space: every whitespace run
    // (newline, tab, a masked comment) is one space before anything is read.
    let squashed = squash_whitespace(code);
    let code = squashed.as_str();
    // A macro defined in the test can bind any name it is handed
    // (`macro_rules! m { ($n:ident) => { let $n = 5; } }`): not tracked.
    if contains_word(code, "macro_rules") || contains_word(code, "macro") {
        return false;
    }
    // A macro defined elsewhere (module level, imported) can rebind the
    // local it is handed too: the name inside the arguments of any macro that
    // is not known to only read its arguments withholds.
    if macro_argument_names(code, name) {
        return false;
    }
    let mut scope: Vec<(usize, bool)> = Vec::new();
    let mut depth = 0usize;
    let mut statement_depth = 0usize;
    // Open parentheses and brackets of the statement in progress.
    let mut nest = 0usize;
    let mut statement = Pending::default();
    let mut text = String::new();
    let mut open: Vec<OpenBrace> = Vec::new();
    let judge =
        |statement: &mut Pending, statement_depth: usize, scope: &mut Vec<(usize, bool)>| {
            match statement_binding_verdict(
                &statement.skeleton,
                &statement.full,
                name,
                owner_name,
                reach,
            ) {
                Some(BindingVerdict::Scoped(owner_bound)) => {
                    scope.retain(|(bound_at, _)| *bound_at < statement_depth);
                    scope.push((statement_depth, owner_bound));
                }
                // A reassignment or a pattern binder we do not scope-track may
                // leave any enclosing binding changed after its block ends.
                Some(BindingVerdict::Withdrawn) => {
                    for (_, owner_bound) in scope.iter_mut() {
                        *owner_bound = false;
                    }
                    scope.push((statement_depth, false));
                }
                None => {}
            }
            *statement = Pending::default();
        };
    for ch in code.chars() {
        if statement.is_blank() {
            statement_depth = depth;
        }
        match ch {
            '{' => {
                let in_arm_pattern = open.last().is_some_and(|brace| brace.in_match)
                    && !statement
                        .skeleton
                        .rsplit(',')
                        .next()
                        .unwrap_or("")
                        .contains("=>");
                let pattern_brace = in_arm_pattern || in_pattern_position(&statement.skeleton);
                // `my_macro! { let x = 5; }`: the body is not a block.
                let macro_brace = statement.skeleton.trim_end().ends_with('!');
                let part_of_statement = nest > 0
                    || statement.starts_with_let()
                    || pattern_brace
                    || struct_like_statement(&statement.skeleton)
                    || macro_brace;
                let keep_text =
                    pattern_brace || macro_brace || ends_with_type_like_name(&statement.skeleton);
                let in_match = contains_word(&statement.skeleton, "match");
                let resumes = if part_of_statement {
                    // A binder in the header (a closure parameter, `if let
                    // Some(x) = ..` in an argument or initializer) is in scope
                    // inside the body only, and the body is where the cut may
                    // fall: the statement is judged again, whole, at its `;`.
                    // This holds even when the enclosing `let` binds the same
                    // name (`let x = |x| {`), which its own verdict calls a
                    // plain shadow.
                    if header_binds(&statement.skeleton, name)
                        || matches!(
                            statement_binding_verdict(
                                &statement.skeleton,
                                &statement.full,
                                name,
                                owner_name,
                                reach,
                            ),
                            Some(BindingVerdict::Withdrawn)
                        )
                    {
                        scope.push((depth + 1, false));
                    }
                    // Keep what precedes the brace; the statement resumes at
                    // the matching `}`.
                    Some((std::mem::take(&mut statement), statement_depth, nest))
                } else {
                    statement.push(ch);
                    judge(&mut statement, statement_depth, &mut scope);
                    None
                };
                open.push(OpenBrace {
                    resumes,
                    keep_text,
                    in_match,
                    outer_text: std::mem::take(&mut text),
                });
                nest = 0;
                depth += 1;
                continue;
            }
            '}' => {
                // The unterminated tail of the block is a statement too.
                judge(&mut statement, statement_depth, &mut scope);
                depth = depth.saturating_sub(1);
                scope.retain(|(bound_at, _)| *bound_at <= depth);
                let inner = std::mem::take(&mut text);
                match open.pop() {
                    Some(brace) => {
                        text = format!("{}{{{}}}", brace.outer_text, inner);
                        if let Some((mut before, before_depth, before_nest)) = brace.resumes {
                            if brace.keep_text {
                                before.skeleton.push_str(&format!("{{{inner}}}"));
                            } else {
                                before.skeleton.push_str("{}");
                            }
                            before.full.push_str(&format!("{{{inner}}}"));
                            statement = before;
                            statement_depth = before_depth;
                            nest = before_nest;
                        } else {
                            nest = 0;
                        }
                    }
                    None => nest = 0,
                }
                continue;
            }
            '(' | '[' => {
                nest += 1;
                statement.push(ch);
            }
            ')' | ']' => {
                nest = nest.saturating_sub(1);
                statement.push(ch);
            }
            ';' => {
                statement.push(ch);
                if nest == 0 {
                    judge(&mut statement, statement_depth, &mut scope);
                }
            }
            _ => statement.push(ch),
        }
        text.push(ch);
    }
    if judge_open_statement {
        // A `let` still open has not bound its name yet: the initializer
        // (where the cut falls) reads the previous binding. The initializer
        // itself can still shadow or rewrite it (`let x = |x|`,
        // `let x = (mem::replace(&mut x, 1),`), which is read from it alone.
        let pending_let = statement.starts_with_let()
            && !matches!(
                statement_binding_verdict(
                    &statement.skeleton,
                    &statement.full,
                    name,
                    owner_name,
                    reach,
                ),
                Some(BindingVerdict::Withdrawn)
            );
        if !pending_let {
            judge(&mut statement, statement_depth, &mut scope);
        } else if initializer_binds(&statement.skeleton, name) {
            for (_, owner_bound) in scope.iter_mut() {
                *owner_bound = false;
            }
            scope.push((statement_depth, false));
        }
    }
    scope.last().is_some_and(|(_, owner_bound)| *owner_bound)
}

/// `text` with string, raw-string, char and comment content removed. Every
/// newline is kept so line offsets still match the original source.
fn blank_literals_and_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        let next = chars.get(at + 1).copied();
        if ch == '/' && next == Some('/') {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
            out.push(' ');
            continue;
        }
        if ch == '/' && next == Some('*') {
            at += 2;
            let mut depth = 1usize;
            while at < chars.len() && depth > 0 {
                if chars[at] == '*' && chars.get(at + 1) == Some(&'/') {
                    depth -= 1;
                    at += 2;
                    continue;
                }
                if chars[at] == '/' && chars.get(at + 1) == Some(&'*') {
                    depth += 1;
                    at += 2;
                    continue;
                }
                if chars[at] == '\n' {
                    out.push('\n');
                }
                at += 1;
            }
            out.push(' ');
            continue;
        }
        let word_start =
            at == 0 || !(crate::analysis::is_name_letter(chars[at - 1]) || chars[at - 1] == '_');
        // `r"`, `br"` and `cr"` raw strings: a `b`/`c` prefix must not leave
        // the raw content to the escape-aware plain-string branch.
        let raw_at = if (ch == 'b' || ch == 'c') && next == Some('r') {
            at + 1
        } else {
            at
        };
        if chars[raw_at] == 'r' && word_start {
            let mut quote = raw_at + 1;
            while chars.get(quote) == Some(&'#') {
                quote += 1;
            }
            if chars.get(quote) == Some(&'"') {
                let hashes = quote - raw_at - 1;
                at = quote + 1;
                while at < chars.len() {
                    if chars[at] == '"' && (1..=hashes).all(|n| chars.get(at + n) == Some(&'#')) {
                        at += 1 + hashes;
                        break;
                    }
                    if chars[at] == '\n' {
                        out.push('\n');
                    }
                    at += 1;
                }
                out.push(' ');
                continue;
            }
        }
        if ch == '"' {
            at += 1;
            while at < chars.len() {
                match chars[at] {
                    '\\' => {
                        if chars.get(at + 1) == Some(&'\n') {
                            out.push('\n');
                        }
                        at += 2;
                        continue;
                    }
                    '"' => {
                        at += 1;
                        break;
                    }
                    '\n' => out.push('\n'),
                    _ => {}
                }
                at += 1;
            }
            out.push(' ');
            continue;
        }
        if ch == '\'' {
            if next == Some('\\') {
                // Skip the opening quote, the backslash and the escaped
                // character first, so `'\''` does not stop on its own escape.
                at += 3;
                while at < chars.len() && chars[at] != '\'' {
                    at += 1;
                }
                at += 1;
                out.push(' ');
                continue;
            }
            if chars.get(at + 2) == Some(&'\'') {
                at += 3;
                out.push(' ');
                continue;
            }
        }
        out.push(ch);
        at += 1;
    }
    out
}

enum BindingVerdict {
    /// A `let` of `name`: scoped to its block.
    Scoped(bool),
    /// A reassignment or other binder of `name`: withdraws all credit.
    Withdrawn,
}

/// `Scoped(true)` for a plain owner binding of `name`, `Scoped(false)` for a
/// `let` that shadows it with anything else, `Withdrawn` for a reassignment
/// or a pattern binder (`if let`, `while let`, `for`, match arm, closure
/// parameter), `None` when the statement does not bind `name`.
fn statement_binding_verdict(
    skeleton: &str,
    full: &str,
    name: &str,
    owner_name: &str,
    reach: BindingReach,
) -> Option<BindingVerdict> {
    let trimmed = without_attributes(skeleton.trim());
    if let Some(rest) = without_attributes(full.trim()).strip_prefix("let ") {
        let (pattern, initializer) = match rest.split_once('=') {
            Some((pattern, initializer)) => (pattern.trim(), Some(initializer)),
            None => (rest.trim_end_matches(';').trim(), None),
        };
        if !contains_word(pattern, name) {
            // Binders are read outside braces: a closure parameter, not a
            // pattern in the closure's body.
            let outside = trimmed.strip_prefix("let ").unwrap_or(rest);
            let rewrites = outside
                .split_once('=')
                .is_some_and(|(_, initializer)| assigns_name(initializer, name));
            return (binds_by_pattern(outside, name) || borrows_mutably(outside, name) || rewrites)
                .then_some(BindingVerdict::Withdrawn);
        }
        let bound = pattern
            .split_once(':')
            .map_or(pattern, |(pattern, _)| pattern.trim());
        let plain = match reach {
            BindingReach::DirectOwnerCall
            | BindingReach::WholeOwnerCall
            | BindingReach::BareOwnerCall => bound == name,
            BindingReach::OwnerCallInInitializer => {
                bound == name
                    || bound
                        .strip_prefix("mut ")
                        .is_some_and(|bound| bound.trim() == name)
            }
        };
        return Some(BindingVerdict::Scoped(
            plain
                && initializer
                    .is_some_and(|initializer| reach.matches_initializer(initializer, owner_name)),
        ));
    }
    if binds_by_pattern(trimmed, name) || borrows_mutably(trimmed, name) {
        return Some(BindingVerdict::Withdrawn);
    }
    assigns_name(trimmed, name).then_some(BindingVerdict::Withdrawn)
}

/// `if let` / `while let` / `for` headers, match arms and closure
/// parameters that name `name`. Over-matching only withdraws credit.
fn binds_by_pattern(statement: &str, name: &str) -> bool {
    if !contains_word(statement, name) {
        return false;
    }
    let header = statement.trim_start_matches('}').trim_start();
    let header = header.strip_prefix("else ").unwrap_or(header);
    if header.starts_with("if let ")
        || header.starts_with("while let ")
        || header.starts_with("for ")
        || ["if let ", "while let ", "for "].iter().any(|keyword| {
            // The binder can sit inside an argument list or an initializer.
            statement.match_indices(keyword).any(|(at, _)| {
                !statement[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            })
        })
    {
        return true;
    }
    // A nested `fn` header binds its parameters; its body captures no local.
    if contains_word(statement, "fn") {
        return true;
    }
    // A `let` anywhere but at the start is a let chain (`c && let Some(x) =
    // ..`) or a binder in an initializer.
    let body = statement.strip_prefix("let ").unwrap_or(statement);
    if body.match_indices("let ").any(|(at, _)| {
        !body[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    }) {
        return true;
    }
    if statement.contains("=>") {
        let mut arms: Vec<&str> = statement.split("=>").collect();
        arms.pop();
        if arms
            .iter()
            .any(|pattern| contains_word(current_arm(pattern), name))
        {
            return true;
        }
    }
    closure_parameters_name(statement, name)
}

/// The pattern of the arm that ends at the `=>` after `piece`: what follows
/// the last top-level `,` (or the `{` that opened the match body), the whole
/// pattern including tuple and struct parts and any guard.
fn current_arm(piece: &str) -> &str {
    let mut stack: Vec<char> = Vec::new();
    let mut start = 0;
    for (at, ch) in piece.char_indices() {
        match ch {
            '(' | '[' | '{' => stack.push(ch),
            ')' | ']' | '}' => {
                stack.pop();
            }
            ',' if stack.is_empty() => start = at + 1,
            _ => {}
        }
    }
    // An unmatched `{` is the match body itself.
    if let Some(bottom) = stack_bottom_brace(piece) {
        start = start.max(bottom + 1);
    }
    &piece[start..]
}

/// Byte offset of the outermost brace left open at the end of `piece`.
fn stack_bottom_brace(piece: &str) -> Option<usize> {
    let mut stack: Vec<(usize, char)> = Vec::new();
    for (at, ch) in piece.char_indices() {
        match ch {
            '(' | '[' | '{' => stack.push((at, ch)),
            ')' | ']' | '}' => {
                stack.pop();
            }
            _ => {}
        }
    }
    stack
        .first()
        .filter(|(_, ch)| *ch == '{')
        .map(|(at, _)| *at)
}

/// The initializer of an open `let` (what follows its first `=`) binds or
/// mutably borrows `name`.
fn initializer_binds(skeleton: &str, name: &str) -> bool {
    let trimmed = without_attributes(skeleton.trim());
    let Some((_, initializer)) = trimmed.split_once('=') else {
        return false;
    };
    binds_by_pattern(initializer, name)
        || borrows_mutably(initializer, name)
        || assigns_name(initializer, name)
}

/// A binder of `name` in the header of the brace being opened. The pattern of
/// a `let` is not part of its own initializer (`let x = |Foo { y }| {`).
fn header_binds(skeleton: &str, name: &str) -> bool {
    let trimmed = without_attributes(skeleton.trim());
    match trimmed.strip_prefix("let ") {
        Some(rest) => rest
            .split_once('=')
            .is_some_and(|(_, initializer)| binds_by_pattern(initializer, name)),
        None => binds_by_pattern(trimmed, name),
    }
}

/// A brace after a type-like name outside an item or block header: a struct
/// pattern or literal that continues the statement (`Foo { x, y } = ..;`).
fn struct_like_statement(skeleton: &str) -> bool {
    let trimmed = without_attributes(skeleton.trim());
    let first = trimmed
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .next()
        .unwrap_or("");
    !matches!(
        first,
        "if" | "while"
            | "match"
            | "for"
            | "loop"
            | "else"
            | "unsafe"
            | "impl"
            | "struct"
            | "enum"
            | "trait"
            | "mod"
            | "fn"
            | "pub"
            | "type"
            | "union"
            | "return"
            | "async"
            | "move"
            | "const"
            | "static"
            | "extern"
            | "use"
    ) && ends_with_type_like_name(skeleton)
}

/// A single `|` in `statement` (a name was already found in it): a closure
/// parameter list, a bitwise or, or an or-pattern. They are not told apart, so
/// the statement is read as possibly binding `name`; over-matching only
/// withdraws credit. `||` (an empty parameter list, or a boolean or) binds
/// nothing and does not hide a later single `|`.
fn closure_parameters_name(statement: &str, _name: &str) -> bool {
    let bytes = statement.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'|' {
            at += 1;
        } else if bytes.get(at + 1) == Some(&b'|') {
            at += 2;
        } else {
            return true;
        }
    }
    false
}

/// `statement` ends in a type-like name (`Foo`, `Some`, `Self`): a brace after
/// it is a struct pattern or literal, not a block header (`else`, `loop`,
/// `async`, `unsafe`, `move`, a condition).
fn ends_with_type_like_name(statement: &str) -> bool {
    let mut statement = statement.trim_end();
    // `Foo::<u8> {`: a turbofish between the path and the brace.
    if statement.ends_with('>') {
        let mut angles = 0usize;
        let mut open_at = None;
        for (at, ch) in statement.char_indices().rev() {
            match ch {
                '>' if statement[..at].ends_with('-') => {}
                '>' => angles += 1,
                '<' => {
                    angles = angles.saturating_sub(1);
                    if angles == 0 {
                        open_at = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        match open_at.and_then(|at| statement[..at].strip_suffix("::")) {
            Some(path) => statement = path,
            None => return false,
        }
    }
    let word: String = statement
        .trim_end()
        .chars()
        .rev()
        .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    word.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_uppercase())
}

/// The statement is inside the pattern of an `if let`, `while let` or `for`
/// header: the keyword is open and its `=` (or `in`) has not come yet.
fn in_pattern_position(statement: &str) -> bool {
    ["let ", "for "]
        .iter()
        .filter_map(|keyword| {
            statement
                .match_indices(*keyword)
                .filter(|(at, _)| {
                    !statement[..*at]
                        .chars()
                        .next_back()
                        .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                })
                .last()
                .map(|(at, _)| (at, *keyword))
        })
        .max_by_key(|(at, _)| *at)
        .is_some_and(|(at, keyword)| {
            let rest = &statement[at + keyword.len()..];
            if keyword == "for " {
                !contains_word(rest, "in")
            } else {
                !rest.replace("=>", "").replace("==", "").contains('=')
            }
        })
}

/// The initializer's top-level expression is the owner call itself, with an
/// optional `?` / `.unwrap()`: `make_count(2)`, `svc.make_count(2)?`. A call
/// wrapped in another call, comparison or method chain is another value.
fn initializer_is_owner_call(initializer: &str, owner_name: &str, reach: BindingReach) -> bool {
    let text = initializer.trim().trim_end_matches(';').trim();
    let mut search = 0;
    while let Some(found) = text[search..].find(owner_name) {
        let start = search + found;
        search = start + owner_name.len();
        if reach == BindingReach::BareOwnerCall && start != 0 {
            return false;
        }
        let before_ok = text[..start]
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ':' | '.' | '&'));
        let boundary_ok = !text[..start]
            .chars()
            .next_back()
            .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
        if !before_ok || !boundary_ok || !text[search..].trim_start().starts_with('(') {
            continue;
        }
        let args = &text[search..].trim_start();
        let mut depth = 0usize;
        for (at, ch) in args.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let rest = args[at + 1..].trim();
                        return rest.is_empty()
                            || (reach == BindingReach::DirectOwnerCall
                                && (matches!(rest, "?" | ".unwrap()")
                                    || strip_expect_ending(rest) == Some("")));
                    }
                }
                _ => {}
            }
        }
    }
    false
}

/// The left-hand side of every assignment in `statement` (`x = ..`, `x += ..`,
/// `x[0] = ..`, `(*x).y = ..`, `(x, y) = ..`, `Foo { x, .. } = ..`,
/// `Some(x) = ..`, the second of `y = x = 5`, the last argument of
/// `foo(y = 2, x = 5)`): at each `=` that is not part of a comparison
/// (`==`, `!=`, `<=`, `>=`), a match arm (`=>`) or a range (`..=`), the text
/// back to the previous separator at the same nesting (an unmatched opener,
/// `,`, `;`, `=>` or the previous assignment).
fn assignment_targets(statement: &str) -> Vec<&str> {
    let bytes = statement.as_bytes();
    let mut targets = Vec::new();
    let mut previous_end = 0usize;
    for at in 0..bytes.len() {
        let assigns = bytes[at] == b'='
            && !matches!(bytes.get(at + 1), Some(b'=') | Some(b'>'))
            && !matches!(
                at.checked_sub(1).map(|prev| bytes[prev]),
                Some(b'=') | Some(b'!') | Some(b'.')
            )
            && !is_comparison_angle(bytes, at);
        if !assigns {
            continue;
        }
        let mut start = previous_end;
        let mut depth = 0usize;
        for back in (previous_end..at).rev() {
            match bytes[back] {
                b')' | b']' | b'}' => depth += 1,
                b'(' | b'[' | b'{' if depth == 0 => {
                    start = back + 1;
                    break;
                }
                b'(' | b'[' | b'{' => depth -= 1,
                b',' | b';' if depth == 0 => {
                    start = back + 1;
                    break;
                }
                b'>' if depth == 0 && back > 0 && bytes[back - 1] == b'=' => {
                    start = back + 1;
                    break;
                }
                _ => {}
            }
        }
        let target = statement[start..at]
            .trim_end_matches(['+', '-', '*', '/', '%', '&', '|', '^', '<', '>'])
            .trim();
        if !target.is_empty() {
            targets.push(target);
        }
        previous_end = at + 1;
    }
    targets
}

/// Some assignment in `statement` has a left-hand side naming `name`.
fn assigns_name(statement: &str, name: &str) -> bool {
    assignment_targets(statement)
        .iter()
        .any(|target| contains_word(target, name))
}

/// `<=` / `>=` compare; `<<=` / `>>=` assign.
fn is_comparison_angle(bytes: &[u8], at: usize) -> bool {
    match at.checked_sub(1).map(|prev| bytes[prev]) {
        Some(angle @ (b'<' | b'>')) => at.checked_sub(2).map(|prev| bytes[prev]) != Some(angle),
        _ => false,
    }
}

/// `statement` without leading outer attributes (`#[inline] let x = ..`).
fn without_attributes(statement: &str) -> &str {
    let mut rest = statement;
    while let Some(attribute) = rest.strip_prefix("#[") {
        let mut depth = 1usize;
        let Some(end) = attribute.char_indices().find_map(|(at, ch)| {
            match ch {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at)
        }) else {
            return rest;
        };
        rest = attribute[end + 1..].trim_start();
    }
    rest
}

/// A mutable borrow of `name` in `statement` (`&mut name`, `& mut (name)`,
/// `&raw mut name`, `&mut *name`): the value may be swapped or rewritten
/// through the borrow (`mem::swap(&mut name, ..)`, `fill(&mut name)`).
fn borrows_mutably(statement: &str, name: &str) -> bool {
    statement.match_indices('&').any(|(at, _)| {
        let mut rest = statement[at + 1..].trim_start();
        if let Some(raw) = rest.strip_prefix("raw") {
            rest = raw.trim_start();
        }
        let Some(rest) = rest.strip_prefix("mut") else {
            return false;
        };
        if rest.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_') {
            return false;
        }
        let rest =
            rest.trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '(' | '*' | '&'));
        let rest = rest.strip_prefix("r#").unwrap_or(rest);
        rest.strip_prefix(name).is_some_and(|after| {
            !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
        })
    }) || statement.match_indices("addr_of_mut").any(|(at, _)| {
        let rest = statement[at + "addr_of_mut".len()..].trim_start_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, '!' | '(' | '[' | '{' | '*' | '&')
        });
        let rest = rest.strip_prefix("r#").unwrap_or(rest);
        rest.strip_prefix(name).is_some_and(|after| {
            !after.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
        })
    })
}

/// Whether `text` calls `name` (`name(` as a whole identifier).
pub(crate) fn text_calls(text: &str, name: &str) -> bool {
    !name.is_empty()
        && text.match_indices(name).any(|(at, _)| {
            !text[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                && text[at + name.len()..].trim_start().starts_with('(')
        })
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + word.len()..].chars().next();
        !before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            && !after.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    })
}

#[cfg(test)]
mod tests;
