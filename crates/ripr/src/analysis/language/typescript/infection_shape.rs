//! Change shapes whose infection the TypeScript preview adapter cannot model
//! (#10704).
//!
//! The adapter has no value-level infection model: whether a test input makes
//! the changed value differ is only decided for the shapes the classifier
//! guards read (boundary inputs, untaken `if` arms, ...). A literal return
//! value, a default parameter, a `??` / `||` fallback operand, a comment-only
//! edit or an arithmetic no-op therefore cannot be called `weakly_exposed` on
//! oracle strength alone: that reading asks for an assertion on the changed
//! expression text. This module names those shapes from the old and new line
//! so the classifier can fail closed to `infection_unknown`.
//!
//! Every function here is conservative: `None` keeps the ladder verdict, and a
//! shape is named only when the old and new lines differ in exactly that
//! position and nowhere else.

/// An edit whose effect on the returned value the adapter does not compute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnmodeledInfection {
    /// Stable shape name, spelled in the `typescript_infection_shape:` line.
    pub(crate) shape: &'static str,
    /// Why infection is not established for this shape.
    pub(crate) reason: &'static str,
    /// The edit is behavior-neutral by construction (a comment), so
    /// even an `exposed` ladder verdict is not an infection claim.
    pub(crate) behavior_neutral: bool,
}

/// The unmodeled shape the edit from `old` to `new` has, if any.
///
/// `predicate_seam` is true when the probe is a predicate: a literal operand
/// there is a boundary the boundary-input facts model, so no fallback shape is
/// named. A line with a JSX tag, a regex literal or an unterminated quote
/// (a multi-line template body) is declined: its text cannot be split into
/// code and comment reliably.
pub(crate) fn ts_unmodeled_infection(
    old: Option<&str>,
    new: &str,
    predicate_seam: bool,
) -> Option<UnmodeledInfection> {
    let old = old?;
    if old.trim() == new.trim() || is_undecidable_line(old) || is_undecidable_line(new) {
        return None;
    }
    let (old_code, new_code) = (code_of(old), code_of(new));
    // Comment-only needs identical executable syntax *including* the
    // semicolon: dropping `;` before a comment can let ASI join the next line
    // (`return f // c` then `(1);` returns `f(1)`).
    let (old_exec, new_exec) = (without_comment(old), without_comment(new));
    if old_exec == new_exec && !new_exec.is_empty() {
        return Some(UnmodeledInfection {
            shape: "comment_only",
            reason: "the edit changes only a comment, so no input changes the executed code; no infection exists to establish",
            behavior_neutral: true,
        });
    }
    if !predicate_seam
        && let (Some(before), Some(after)) = (
            old_code.strip_prefix("return "),
            new_code.strip_prefix("return "),
        )
        && floor_multiplier_change(before.trim_start(), after.trim_start()).is_some()
    {
        return Some(UnmodeledInfection {
            shape: "floor_multiplier",
            reason: "the multiplier is written differently in `Math.floor`, and the adapter cannot establish whether the call returns a different result for any tested input",
            behavior_neutral: false,
        });
    }
    if literal_respelled(&old_code, &new_code) {
        return Some(UnmodeledInfection {
            shape: "literal_respell",
            reason: "the edit only respells a literal (quote style, an interpolation-free template, or the same numeric value in another base or notation), so no input changes the executed code; no infection exists to establish",
            behavior_neutral: true,
        });
    }
    if edits_identity_operand(&old_code, &new_code) {
        return Some(UnmodeledInfection {
            shape: "arithmetic_noop",
            reason: "the edit adds or drops an identity operand (`+ 0`, `- 0`, `* 1`, `/ 1`), which the adapter does not fold; whether any input changes the value is not established (a string `+ 0` or a BigInt operand still changes behavior)",
            behavior_neutral: false,
        });
    }
    if !predicate_seam && fallback_literal_changed(&old_code, &new_code) {
        return Some(UnmodeledInfection {
            shape: "fallback_literal",
            reason: "the edit changes the literal operand of a `??` / `||` fallback, and the adapter does not model whether any test input takes the fallback",
            behavior_neutral: false,
        });
    }
    if default_parameter_changed(&old_code, &new_code) {
        return Some(unmodeled_default_parameter());
    }
    if literal_return_changed(&old_code, &new_code) {
        return Some(UnmodeledInfection {
            shape: "literal_return",
            reason: "the edit changes a literal return value, and the adapter does not model whether any test input reaches this return",
            behavior_neutral: false,
        });
    }
    None
}

pub(super) fn unmodeled_default_parameter() -> UnmodeledInfection {
    UnmodeledInfection {
        shape: "default_parameter",
        reason: "the edit changes a default parameter value, and the adapter does not model whether any test call omits the argument",
        behavior_neutral: false,
    }
}

/// A literal initializer written alone on its parameter line (#18139). This
/// is only a cheap syntax filter; the caller proves the edit belongs to the
/// owner's own signature before treating it as a default.
fn standalone_default_binding(line: &str) -> Option<&str> {
    let line = without_comment(line).trim_end_matches(',').trim_end();
    let (binding, value) = line.split_once('=')?;
    let name = binding.split(':').next()?.trim();
    (is_identifier(name) && is_literal(value)).then_some(name)
}

pub(super) fn standalone_literal_default_changed(
    owner: &super::TypeScriptOwner,
    line: usize,
    new: &str,
    old: Option<&str>,
) -> bool {
    if line <= owner.start_line || !new.contains('=') {
        return false;
    }
    let (Some(old), Some(source), Some(name)) = (
        old,
        owner.source_text.as_deref(),
        standalone_default_binding(new),
    ) else {
        return false;
    };
    standalone_default_binding(old) == Some(name)
        && owner.params.iter().any(|param| param == name)
        && super::unused_default_guard::changed_default_parameter(
            &owner.file,
            source,
            line - owner.start_line,
            new,
            old,
        )
        .is_some()
}

/// Whether the one changed default is a literal before and after the edit, as
/// [`default_parameter_changed`] requires of the line text (#20530).
pub(super) fn literal_default_changed(
    binding: &super::unused_default_guard::ChangedDefaultBinding,
) -> bool {
    [&binding.old_defaults, &binding.new_defaults]
        .iter()
        .all(|defaults| {
            defaults
                .get(binding.change.index)
                .and_then(Option::as_deref)
                .is_some_and(is_literal)
        })
}

/// Whether two lines have the same executable text (a trailing `//` comment
/// and surrounding whitespace aside; the semicolon is part of the text) and
/// both split into code and comment reliably (#10706).
pub(crate) fn same_executable_text(old: &str, new: &str) -> bool {
    let (old_exec, new_exec) = (without_comment(old), without_comment(new));
    !is_undecidable_line(old)
        && !is_undecidable_line(new)
        && old_exec == new_exec
        && !new_exec.is_empty()
}

/// The line with a trailing `//` comment and a trailing `;` removed. Quotes
/// are tracked so a `//` inside a string literal is kept.
fn without_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut cut = line.len();
    let mut previous: Option<char> = None;
    for (index, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
        } else if line[index..].starts_with("//") && previous.is_none_or(char::is_whitespace) {
            // A comment opens at line start or after whitespace; `a//b`,
            // `http://x` and `/\//g` are code.
            cut = index;
            break;
        }
        previous = Some(ch);
    }
    line[..cut].trim()
}

/// The line without a trailing comment and without a trailing `;`, for the
/// shape comparisons that explicitly permit semicolon normalization.
fn code_of(line: &str) -> String {
    let code = without_comment(line);
    code.strip_suffix(';')
        .unwrap_or(code)
        .trim_end()
        .to_string()
}

fn is_undecidable_line(line: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous_code: Option<char> = None;
    let chars: Vec<char> = line.chars().collect();
    for (index, &ch) in chars.iter().enumerate() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '<' if chars
                .get(index + 1)
                .is_some_and(|next| next.is_alphabetic() || *next == '/' || *next == '>') =>
            {
                return true;
            }
            // A block comment can hide a `//` (`x /* a // b */ y`), which the
            // line-comment cut would misread; fail closed (#11723).
            '/' if chars.get(index + 1) == Some(&'*') => return true,
            // A trailing `//` comment ends the code; its text is not scanned.
            '/' if chars.get(index + 1) == Some(&'/')
                && index
                    .checked_sub(1)
                    .is_none_or(|p| chars[p].is_whitespace()) =>
            {
                break;
            }
            // A `/` after an operator or opener starts a regex literal.
            '/' if chars.get(index + 1) != Some(&'/')
                && (previous_code.is_none_or(|p| "(,=:[!&|?{};+-*%~^".contains(p))
                    || follows_regex_keyword(&chars[..index])) =>
            {
                return true;
            }
            _ => {}
        }
        if !ch.is_whitespace() {
            previous_code = Some(ch);
        }
    }
    quote.is_some()
}

/// Whether the text before a `/` ends in a keyword after which `/` opens a
/// regex literal (`return /a/`), not a division.
fn follows_regex_keyword(before: &[char]) -> bool {
    let text: String = before.iter().collect();
    let word = text
        .trim_end()
        .rsplit(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .next()
        .unwrap_or_default();
    matches!(
        word,
        "return"
            | "typeof"
            | "case"
            | "in"
            | "of"
            | "delete"
            | "void"
            | "throw"
            | "new"
            | "else"
            | "do"
            | "yield"
            | "await"
    )
}

/// #19469: the two lines are equal once every string literal is replaced by
/// its decoded text and every numeric literal by its value, and at least one
/// literal is actually respelled. Declines (keeps the ladder verdict) on
/// anything the reader cannot settle exactly: differing escape sequences, a
/// template holding `${`, a BigInt suffix, an unparseable number, or any
/// non-literal difference — including `1` -> `true` (a coercion rule, not a
/// spelling) and added parentheses (not a literal).
fn literal_respelled(old: &str, new: &str) -> bool {
    if old == new {
        return false;
    }
    // A thrown error's message is the observable behavior its tests
    // discriminate (the verdict corpus kills empty-message mutants on
    // exactly these lines), so a throw line keeps the ladder verdict
    // instead of retiring the seam's credit as neutral.
    if old.contains("throw ") || new.contains("throw ") {
        return false;
    }
    match (normalize_literals(old), normalize_literals(new)) {
        (Some((old_norm, old_respelled)), Some((new_norm, new_respelled))) => {
            old_norm == new_norm && (old_respelled || new_respelled)
        }
        _ => false,
    }
}

/// `(line with literals canonicalized, any literal raw differs from its
/// canonical spelling)`. `None` declines the whole line.
fn normalize_literals(line: &str) -> Option<(String, bool)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut respelled = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if matches!(ch, '"' | '\'' | '`') {
            let (raw, decoded, next) = read_string_literal(&chars, i)?;
            respelled |= raw != format!("\"{decoded}\"");
            out.push_str(&format!("\u{1}S{decoded}\u{1}"));
            i = next;
        } else if !(i > 0
            && (crate::analysis::is_name_letter(chars[i - 1]) || matches!(chars[i - 1], '_' | '$')))
            && (ch.is_ascii_digit()
                || (ch == '.' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())))
        {
            let (raw, value, next) = read_numeric_literal(&chars, i)?;
            respelled |= raw != value;
            out.push_str(&format!("\u{1}N{value}\u{1}"));
            i = next;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    Some((out, respelled))
}

/// The raw literal (with quotes), its decoded text, and the index just past
/// it. A template with `${` or an unterminated literal declines.
fn read_string_literal(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let open = chars[start];
    let mut raw = String::new();
    let mut decoded = String::new();
    let mut i = start;
    while i < chars.len() {
        let ch = chars[i];
        raw.push(ch);
        if i > start {
            if ch == '\\' {
                // Keep the escape sequence raw in the decoded text, so two
                // literals match only when their escapes are identical too.
                let next = chars.get(i + 1)?;
                raw.push(*next);
                decoded.push(ch);
                decoded.push(*next);
                i += 2;
                continue;
            }
            if open == '`' && ch == '$' && chars.get(i + 1) == Some(&'{') {
                return None;
            }
            if ch == open {
                return Some((raw, decoded, i + 1));
            }
            decoded.push(ch);
        }
        i += 1;
    }
    None
}

/// The raw literal, its canonical value spelling, and the index just past
/// it. Integer forms compare exactly (base 2/8/10/16, `_` separators);
/// fractional/exponent forms compare by parsed value. BigInt declines.
fn read_numeric_literal(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let mut i = start;
    while i < chars.len()
        && (crate::analysis::is_name_letter(chars[i]) || matches!(chars[i], '_' | '.'))
    {
        i += 1;
    }
    // A `.` that ends a member access (`5.toString`) is not part of the value.
    let mut raw: String = chars[start..i].iter().collect();
    if raw.ends_with('.') {
        raw.pop();
        i -= 1;
    }
    if raw.ends_with('n') {
        return None;
    }
    let cleaned = raw.replace('_', "");
    let integer = if let Some(hex) = cleaned.strip_prefix("0x").or(cleaned.strip_prefix("0X")) {
        u128::from_str_radix(hex, 16).ok()
    } else if let Some(oct) = cleaned.strip_prefix("0o").or(cleaned.strip_prefix("0O")) {
        u128::from_str_radix(oct, 8).ok()
    } else if let Some(bin) = cleaned.strip_prefix("0b").or(cleaned.strip_prefix("0B")) {
        u128::from_str_radix(bin, 2).ok()
    } else if !cleaned.contains(['.', 'e', 'E']) {
        if cleaned.len() > 1 && cleaned.starts_with('0') && cleaned.as_bytes()[1].is_ascii_digit() {
            // A legacy octal-style literal (`010` is 8, not 10); decimal
            // parsing would misread its value, so decline the line.
            return None;
        }
        cleaned.parse::<u128>().ok()
    } else {
        None
    };
    if let Some(value) = integer {
        return Some((raw, value.to_string(), i));
    }
    let value: f64 = cleaned.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some((raw, value.to_string(), i))
}

/// A dropped trailing `+ 0` or `- 0`. RIPR-SPEC-0248 leaves a literal term
/// outside the dropped-term rule, so its credit stands.
pub(super) fn drops_zero_term(old: &str, new: &str) -> bool {
    [" + 0", " - 0"]
        .iter()
        .any(|suffix| old.strip_suffix(suffix) == Some(new))
}

/// A candidate identity operand. Coercion, precedence, and signed zero
/// mean the spelling alone cannot establish that the result is unchanged.
pub(super) fn edits_identity_operand(old: &str, new: &str) -> bool {
    const IDENTITY: [&str; 4] = [" + 0", " - 0", " * 1", " / 1"];
    IDENTITY.iter().any(|suffix| {
        (new.strip_suffix(suffix) == Some(old) || old.strip_suffix(suffix) == Some(new))
            && !old.is_empty()
            && !new.is_empty()
    })
}

fn is_literal(token: &str) -> bool {
    let token = token.trim();
    if token.is_empty() {
        return false;
    }
    if matches!(token, "true" | "false" | "null" | "undefined") {
        return true;
    }
    let unsigned = token.strip_prefix('-').unwrap_or(token);
    if unsigned.starts_with(|c: char| c.is_ascii_digit()) {
        return unsigned.replace('_', "").parse::<f64>().is_ok();
    }
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let last = chars.next_back().unwrap_or(first);
    if token.len() < 2
        || first != last
        || !matches!(first, '"' | '\'' | '`')
        || (first == '`' && token.contains("${"))
    {
        return false;
    }
    // The body may hold the quote only when escaped.
    let mut escaped = false;
    for ch in token[1..token.len() - 1].chars() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == first {
            return false;
        }
    }
    !escaped
}

/// Split `text` at its first top-level literal token: `(literal, rest)`. The
/// literal runs to the first `,`, `)`, `]`, `}` or `;` outside quotes.
fn leading_literal(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut end = text.len();
    for (index, ch) in text.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                // The opening quote closes: the literal ends here.
                end = index + ch.len_utf8();
                break;
            }
        } else if index == 0 && matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
        } else if matches!(ch, ',' | ')' | ']' | '}' | ';') || ch.is_whitespace() {
            end = index;
            break;
        }
    }
    let (literal, rest) = text.split_at(end);
    is_literal(literal).then_some((literal, rest))
}

/// Byte offset of the first (or last) occurrence of `pattern` outside string
/// literals.
fn find_outside_quotes(line: &str, pattern: &str, last: bool) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut found = None;
    for (index, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
        } else if line[index..].starts_with(pattern) {
            if !last {
                return Some(index);
            }
            found = Some(index);
        }
    }
    found
}

fn fallback_literal_changed(old: &str, new: &str) -> bool {
    ["??", "||"].iter().any(|operator| {
        let (Some(o), Some(n)) = (
            find_outside_quotes(old, operator, true),
            find_outside_quotes(new, operator, true),
        ) else {
            return false;
        };
        if old[..o] != new[..n] {
            return false;
        }
        match (
            leading_literal(&old[o + operator.len()..]),
            leading_literal(&new[n + operator.len()..]),
        ) {
            (Some((old_literal, old_rest)), Some((new_literal, new_rest))) => {
                old_literal != new_literal && old_rest == new_rest
            }
            _ => false,
        }
    })
}

fn default_parameter_changed(old: &str, new: &str) -> bool {
    let (Some(old_open), Some(new_open)) = (
        find_outside_quotes(old, "(", false),
        find_outside_quotes(new, "(", false),
    ) else {
        return false;
    };
    if old[..old_open] != new[..new_open] {
        return false;
    }
    if !is_declaration_head(&old[..old_open], &old[old_open..]) {
        return false;
    }
    let (Some(old_close), Some(new_close)) = (
        find_outside_quotes(old, ")", false),
        find_outside_quotes(new, ")", false),
    ) else {
        return false;
    };
    if old_close < old_open || new_close < new_open || old[old_close..] != new[new_close..] {
        return false;
    }
    let old_params: Vec<&str> = old[old_open + 1..old_close].split(',').collect();
    let new_params: Vec<&str> = new[new_open + 1..new_close].split(',').collect();
    if old_params.len() != new_params.len() {
        return false;
    }
    let mut changed = false;
    for (o, n) in old_params.iter().zip(&new_params) {
        if o.trim() == n.trim() {
            continue;
        }
        let (Some((o_head, o_value)), Some((n_head, n_value))) =
            (o.split_once(" = "), n.split_once(" = "))
        else {
            return false;
        };
        if o_head.trim() != n_head.trim() || !is_literal(o_value) || !is_literal(n_value) {
            return false;
        }
        changed = true;
    }
    changed
}

fn literal_return_changed(old: &str, new: &str) -> bool {
    match (
        old.trim().strip_prefix("return "),
        new.trim().strip_prefix("return "),
    ) {
        (Some(o), Some(n)) => is_literal(o) && is_literal(n) && o.trim() != n.trim(),
        _ => false,
    }
}

/// Only a returned `Math.floor(name * decimal)` (#11034). A bare arithmetic
/// edit such as `amount - 10` still follows the ordinary assertion rules.
pub(super) fn floor_multiplier_change<'a>(old: &'a str, new: &str) -> Option<(&'a str, f64, f64)> {
    let (name, before) = floor_multiplier(old)?;
    let (same, after) = floor_multiplier(new)?;
    if name != same || before == after {
        return None;
    }
    let (before, after) = (before.parse::<f64>().ok()?, after.parse::<f64>().ok()?);
    (before.is_finite() && after.is_finite()).then_some((name, before, after))
}

fn floor_multiplier(expression: &str) -> Option<(&str, &str)> {
    let (callee, args) = expression.split_once('(')?;
    let (operand, factor) = args.strip_suffix(')')?.split_once('*')?;
    let (operand, factor) = (operand.trim(), factor.trim());
    (callee.trim_end() == "Math.floor"
        && is_identifier(operand)
        && !matches!(operand, "true" | "false" | "null" | "this")
        && factor.bytes().all(|c| c.is_ascii_digit() || c == b'.'))
    .then_some((operand, factor))
}

/// A function or method declaration head, not a call such as `f(a = 1)` or
/// `myfunctionCall(a = 1) {`. Accepted: `[export|default|async|...] function
/// [*] [name](`, an arrow whose parameter list is followed by `=>`, and a
/// method `[modifiers] name(...)` whose line then opens a block with `{`.
fn is_declaration_head(head: &str, from_open: &str) -> bool {
    let head = head.trim_end();
    let tail = from_open
        .find(')')
        .map_or("", |close| from_open[close + 1..].trim());
    if let Some(at) = whole_word_offset(head, "function") {
        let after = head[at + "function".len()..]
            .trim()
            .trim_start_matches('*')
            .trim();
        return after.is_empty() || is_identifier(after);
    }
    if tail.starts_with("=>") || (tail.starts_with(':') && tail.contains("=>")) {
        return true;
    }
    const MODIFIERS: [&str; 9] = [
        "export",
        "default",
        "async",
        "static",
        "public",
        "private",
        "protected",
        "get",
        "set",
    ];
    const CONTROL: [&str; 6] = ["if", "while", "for", "switch", "catch", "with"];
    let mut words = head.split_whitespace().collect::<Vec<_>>();
    let Some(name) = words.pop() else {
        return false;
    };
    is_identifier(name)
        && !CONTROL.contains(&name)
        && words.iter().all(|word| MODIFIERS.contains(word))
        && (tail == "{" || (tail.starts_with(':') && tail.ends_with('{')))
}

fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|c: char| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
}

/// Byte offset of the last occurrence of `word` bounded by non-identifier
/// characters.
fn whole_word_offset(text: &str, word: &str) -> Option<usize> {
    text.match_indices(word)
        .filter(|(at, _)| {
            let before = text[..*at].chars().next_back();
            let after = text[*at + word.len()..].chars().next();
            !before.is_some_and(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
                && !after
                    .is_some_and(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
        })
        .map(|(at, _)| at)
        .last()
}
