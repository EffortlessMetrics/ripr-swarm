//! #17417: a change that only adds an input-conditional alternative needs a
//! tested input that activates it.
//!
//! `["./", "../"].some((p) => s.startsWith(p))` becoming
//! `["./", "../", ".../"].some(...)` changes the owner's result only for an
//! input that the added element matches, and `s.replace(/&/g, "&amp;")`
//! gaining `.replace(/~/g, "&#126;")` changes it only for an input that holds
//! `~`. An exact assertion on `isRel("./a")` passes on both versions, however
//! exact the matcher is, so reach plus a strong oracle does not discriminate
//! the change. An `exposed` ladder result whose change is one such addition
//! keeps its credit only when a related strong assertion's owner call shows
//! an activating input: a literal argument holding the added text, or, when
//! an argument is not a closed literal (a table row, a variable) or the call
//! is not read, a test file that holds the added text outside its imports.
//! An added operand of a `&&` / `||` chain is the #16969 rule's, not this
//! one's.
//!
//! The rule only withdraws credit. Only a plain string element of an array
//! literal that a membership or search method reads (`some`, `includes`,
//! `find`, `indexOf` and their siblings), and a whole appended
//! `.replace(...)` / `.replaceAll(...)` call, are read as an added
//! alternative; every other edit keeps the ladder verdict. A replace pattern
//! the reader cannot turn into literal text has no readable activating input,
//! so it is never witnessed (fail closed toward `weakly_exposed`).

use super::*;

/// What one side of the change adds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AddedAlternativeKind {
    /// A string element added to an array literal that `method` searches.
    ArrayElement { method: String },
    /// A whole `.replace(...)` / `.replaceAll(...)` call appended to a chain.
    ChainedReplace { method: String },
}

/// One added input-conditional alternative and the text an input must hold
/// to activate it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AddedAlternative {
    pub(crate) kind: AddedAlternativeKind,
    /// The added text as written (`".../"`, `.replace(/~/g, "&#126;")`).
    pub(crate) added: String,
    /// Texts of which an activating input holds at least one; `None` when
    /// the pattern is not read as literal text.
    pub(crate) needles: Option<Vec<String>>,
    /// The replace pattern carries the `i` flag.
    pub(crate) case_insensitive: bool,
}

impl AddedAlternative {
    /// The missing-evidence line for the owner.
    pub(crate) fn limitation(&self, owner: &str) -> String {
        let what = match &self.kind {
            AddedAlternativeKind::ArrayElement { method } => format!(
                "only adds the element `{}` to the array that `.{method}(...)` searches",
                self.added
            ),
            AddedAlternativeKind::ChainedReplace { .. } => {
                format!("only appends `{}`", self.added)
            }
        };
        let activating = match &self.needles {
            Some(needles) => format!(
                "an input holding {}",
                needles
                    .iter()
                    .map(|needle| format!("`{needle}`"))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
            None => "an input the added pattern matches".to_string(),
        };
        format!(
            "The change to `{owner}` {what}, which changes the result only for {activating}, and no related test is shown to call `{owner}` with such an input; an exact assertion on the tested inputs passes on both versions. Add a case whose input the added alternative matches."
        )
    }

    fn matches(&self, text: &str) -> bool {
        let Some(needles) = &self.needles else {
            return false;
        };
        if self.case_insensitive {
            let text = text.to_lowercase();
            needles
                .iter()
                .any(|needle| text.contains(&needle.to_lowercase()))
        } else {
            needles.iter().any(|needle| text.contains(needle.as_str()))
        }
    }
}

/// Array methods whose result depends on which elements match the input.
const SEARCH_METHODS: [&str; 8] = [
    "some",
    "includes",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "indexOf",
    "lastIndexOf",
];

/// Search methods whose result is a position, which an element inserted
/// before others can shift.
const INDEX_METHODS: [&str; 4] = ["findIndex", "findLastIndex", "indexOf", "lastIndexOf"];

/// Search methods that compare their argument with each element by strict
/// equality; the rest take a predicate.
const VALUE_METHODS: [&str; 3] = ["includes", "indexOf", "lastIndexOf"];

/// Text-preserving calls that may sit between a replace chain's base and
/// the appended replace: they only remove characters at the ends, so every
/// substring of their result is a substring of their input.
const PRESERVING_CHAIN_METHODS: [&str; 3] = ["trim", "trimStart", "trimEnd"];

/// The alternative `new_line` adds to `old_line`, when `new_line` is
/// `old_line` with one inserted span that is a string element of a searched
/// array literal or a whole appended `.replace(...)` / `.replaceAll(...)`.
/// A removal (the reverse edit) is not read: dropping an alternative is
/// observed by any tested input that it matched, which is a different
/// witness.
pub(crate) fn ts_added_alternative(old_line: &str, new_line: &str) -> Option<AddedAlternative> {
    let (old, new) = (old_line.trim(), new_line.trim());
    let new_chars: Vec<char> = new.chars().collect();
    let old_chars: Vec<char> = old.chars().collect();
    let added_len = new_chars.len().checked_sub(old_chars.len())?;
    if added_len == 0 {
        return None;
    }
    let prefix = new_chars
        .iter()
        .zip(&old_chars)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = new_chars
        .iter()
        .rev()
        .zip(old_chars.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let first = old_chars.len().saturating_sub(suffix);
    if first > prefix {
        return None;
    }
    let masked: Vec<char> = ts_mask_literals_and_comments(new).chars().collect();
    let old_masked: Vec<char> = ts_mask_literals_and_comments(old).chars().collect();
    if masked.len() != new_chars.len() || old_masked.len() != old_chars.len() {
        return None;
    }
    (first..=prefix).find_map(|at| {
        let end = at + added_len;
        let inserted: String = new_chars[at..end].iter().collect();
        // The insertion point is code in the old line: neither neighbor is
        // masked literal or comment text. Whole-line masks are not compared
        // position by position, because regex masking near the span can
        // differ between the two lines, and a fragment is not re-masked on
        // its own, because out of context `<>` in a regex class reads as a
        // JSX fragment (#17417 review).
        let code_at = |index: usize| old_masked.get(index) == old_chars.get(index);
        if (at > 0 && !code_at(at - 1)) || !code_at(at) {
            return None;
        }
        // Both ends of the span are code, not masked literal text.
        if masked.get(at) != new_chars.get(at)
            || masked.get(end.saturating_sub(1)) != new_chars.get(end.saturating_sub(1))
        {
            return None;
        }
        added_array_element(&new_chars, &masked, at, end, &inserted)
            .or_else(|| appended_replace(&new_chars, &masked, at, end, &inserted))
    })
}

/// `[a, b]` -> `[a, b, "c"]` (or `["c", a, b]`, or a middle position), where
/// the array literal is searched by one of [`SEARCH_METHODS`].
fn added_array_element(
    new: &[char],
    masked: &[char],
    at: usize,
    end: usize,
    inserted: &str,
) -> Option<AddedAlternative> {
    let before: String = new[..at].iter().collect();
    let after: String = new[end..].iter().collect();
    let trimmed = inserted.trim();
    let (before_end, after_start) = (before.trim_end(), after.trim_start());
    let element = if let Some(rest) = trimmed.strip_prefix(',') {
        // `, "c"` after an element, before `]` or the next `,`.
        if before_end.ends_with(['[', ',']) || !after_start.starts_with([']', ',']) {
            return None;
        }
        rest.trim()
    } else {
        // `"c", ` after `[` or a `,`, before an element.
        let rest = trimmed.strip_suffix(',')?;
        if !before_end.ends_with(['[', ',']) || after_start.starts_with([']', ',']) {
            return None;
        }
        rest.trim()
    };
    let content = plain_string_literal(element)?;
    if content.is_empty() {
        return None;
    }
    let open = enclosing_open_bracket(masked, at)?;
    if !opens_array_literal(masked, open) {
        return None;
    }
    let close = matching_close_bracket(masked, open)?;
    let (method, arguments) = searched_by(new, masked, close + 1)?;
    // An index-returning search reports the position of the first (or last)
    // match, so an element inserted before others shifts the result for an
    // input that matches a later element without holding the added text
    // (#17589). Only an element appended at the end keeps every earlier
    // index.
    if INDEX_METHODS.contains(&method)
        && !(trimmed.starts_with(',') && after_start.starts_with(']'))
    {
        return None;
    }
    // The activating input holds the added text only when the search
    // compares the element with the input as a whole or as a substring of
    // it. A predicate such as `p => p.startsWith(s)` is activated by an
    // input the element starts with, and a transformed argument such as
    // `s.toLowerCase()` by an input that differs from the element (#17589).
    let [argument] = arguments.as_slice() else {
        return None;
    };
    let readable = if VALUE_METHODS.contains(&method) {
        identifier_path(argument.trim())
    } else {
        input_holds_element_predicate(argument.trim())
    };
    if !readable {
        return None;
    }
    Some(AddedAlternative {
        kind: AddedAlternativeKind::ArrayElement {
            method: (*method).to_string(),
        },
        added: element.to_string(),
        needles: Some(vec![content]),
        case_insensitive: false,
    })
}

/// `s.replace(/&/g, "&amp;")` -> `s.replace(/&/g, "&amp;").replace(/~/g,
/// "&#126;")`: the inserted span is exactly one whole replace call that
/// follows a value and is followed by the rest of the chain or the
/// statement's end.
fn appended_replace(
    new: &[char],
    masked: &[char],
    at: usize,
    end: usize,
    inserted: &str,
) -> Option<AddedAlternative> {
    let before: String = new[..at].iter().collect();
    let after: String = new[end..].iter().collect();
    let method = ["replaceAll", "replace"]
        .into_iter()
        .find(|method| inserted.starts_with(&format!(".{method}(")))?;
    let inner = &inserted[method.len() + 2..];
    let close = balanced_close_offset(inner)?;
    if close + 1 != inner.len() {
        return None;
    }
    let value_end = before
        .chars()
        .last()
        .is_some_and(|ch| ch == ')' || ch == ']' || ch.is_alphanumeric() || ch == '_' || ch == '$');
    let chain_continues =
        after.is_empty() || after.starts_with(['.', ';', ')', ',', '}', ' ', ']']);
    if !value_end || !chain_continues {
        return None;
    }
    let arguments = balanced_call_arguments(inner)?;
    let [pattern, _replacement] = arguments.as_slice() else {
        return None;
    };
    let (needles, case_insensitive) = pattern_needles(pattern.trim());
    if let Some(needles) = &needles
        && !earlier_chain_cannot_produce(new, masked, at, needles, case_insensitive)
    {
        // The value reaching the appended call can hold the needle for an
        // input that does not: `s.replace(/&/g, "&amp;")` writes the `;` that
        // an appended `.replace(/;/g, "")` then removes (#17589). Leave it on
        // the ladder verdict.
        return None;
    }
    Some(AddedAlternative {
        kind: AddedAlternativeKind::ChainedReplace {
            method: method.to_string(),
        },
        added: inserted.to_string(),
        needles,
        case_insensitive,
    })
}

/// The literal texts a replace pattern matches: a plain string's content,
/// a regex whose body is literal characters (escaped punctuation allowed),
/// or a regex whose body is one character class of such characters. Any
/// other pattern is `None`.
fn pattern_needles(pattern: &str) -> (Option<Vec<String>>, bool) {
    if let Some(content) = plain_string_literal(pattern) {
        return ((!content.is_empty()).then(|| vec![content]), false);
    }
    let Some(rest) = pattern.strip_prefix('/') else {
        return (None, false);
    };
    let Some(close) = rest.rfind('/') else {
        return (None, false);
    };
    let (body, flags) = (&rest[..close], &rest[close + 1..]);
    if body.is_empty()
        || !flags
            .chars()
            .all(|flag| matches!(flag, 'g' | 'i' | 'm' | 's' | 'u' | 'y' | 'd'))
    {
        return (None, false);
    }
    let case_insensitive = flags.contains('i');
    if let Some(class) = body.strip_prefix('[').and_then(|b| b.strip_suffix(']')) {
        let Some(chars) = literal_regex_chars(class, true) else {
            return (None, false);
        };
        if chars.is_empty() {
            return (None, false);
        }
        return (
            Some(chars.into_iter().map(String::from).collect()),
            case_insensitive,
        );
    }
    match literal_regex_chars(body, false) {
        Some(chars) if !chars.is_empty() => {
            (Some(vec![chars.into_iter().collect()]), case_insensitive)
        }
        _ => (None, false),
    }
}

/// The characters of a regex fragment made only of literal characters and
/// escaped punctuation. Inside a class, `-` (a range) and a leading `^`
/// (negation) are not literal.
fn literal_regex_chars(fragment: &str, in_class: bool) -> Option<Vec<char>> {
    let mut chars = Vec::new();
    let mut iter = fragment.chars();
    while let Some(ch) = iter.next() {
        if ch == '\\' {
            let escaped = iter.next()?;
            if escaped.is_alphanumeric() {
                return None;
            }
            chars.push(escaped);
            continue;
        }
        let special = if in_class {
            matches!(ch, '-' | '^' | '[' | ']')
        } else {
            matches!(
                ch,
                '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            )
        };
        if special {
            return None;
        }
        chars.push(ch);
    }
    Some(chars)
}

/// The content of a `"..."`, `'...'` or interpolation-free template literal
/// with no escape.
fn plain_string_literal(text: &str) -> Option<String> {
    let quote = text.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') || text.len() < 2 || !text.ends_with(quote) {
        return None;
    }
    let content = &text[1..text.len() - 1];
    if content.contains(['\\', quote]) || (quote == '`' && content.contains("${")) {
        return None;
    }
    Some(content.to_string())
}

/// The position of the unmatched `[` that encloses `at` in masked text.
fn enclosing_open_bracket(masked: &[char], at: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..at).rev() {
        match masked[index] {
            ']' | ')' | '}' => depth += 1,
            '(' | '{' => depth = depth.checked_sub(1)?,
            '[' if depth == 0 => return Some(index),
            '[' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The `]` matching the `[` at `open` in masked text.
fn matching_close_bracket(masked: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in masked.iter().enumerate().skip(open) {
        match ch {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (*ch == ']').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the `[` at `open` starts an array literal rather than an index
/// access: it follows an operator, opening punctuation, `return`, or the
/// start of the line.
fn opens_array_literal(masked: &[char], open: usize) -> bool {
    let before: String = masked[..open].iter().collect();
    let before = before.trim_end();
    let Some(last) = before.chars().last() else {
        return true;
    };
    if last.is_alphanumeric() || last == '_' || last == '$' {
        let word: String = before
            .chars()
            .rev()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == '$')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return matches!(word.as_str(), "return" | "yield" | "await");
    }
    !matches!(last, ')' | ']' | '}' | '"' | '\'' | '`' | '.')
}

/// Whether some related strong assertion's owner call shows an input that
/// activates the added alternative: a readable argument holding the added
/// text, or, when an argument is not a closed literal or the call's
/// arguments are not read, a test file holding the added text outside its
/// import lines. Anything else is no witness (fail closed).
pub(crate) fn ts_added_alternative_witnessed(
    alternative: &AddedAlternative,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if alternative.needles.is_none() {
        return false;
    }
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .filter(|candidate| {
            !local_identifier_declared_in_test_body(&candidate.test.body_text, &owner.name)
        })
        .any(|candidate| {
            let test = candidate.test;
            let receivers =
                unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
            let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
            let mut file_text: Option<Option<String>> = None;
            test.assertions.iter().any(|assertion| {
                if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                    return false;
                }
                let arguments =
                    ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
                        .map(|arguments| {
                            substitute_constant_arguments(
                                arguments,
                                test,
                                owner,
                                alias_map,
                                workspace_root,
                            )
                        });
                if let Some(arguments) = &arguments {
                    if arguments
                        .iter()
                        .any(|argument| alternative.matches(argument))
                    {
                        return true;
                    }
                    if arguments
                        .iter()
                        .all(|argument| closed_literal(argument.trim()))
                    {
                        return false;
                    }
                }
                file_text
                    .get_or_insert_with(|| test_file_code(test, workspace_root))
                    .as_deref()
                    .is_some_and(|text| alternative.matches(text))
            })
        })
}

/// A literal whose value is fixed by its text: a string with no
/// interpolation, a number, a boolean, `null`, or an array/object literal
/// with no identifier outside its string literals.
fn closed_literal(argument: &str) -> bool {
    if plain_string_literal(argument).is_some()
        || matches!(argument, "true" | "false" | "null")
        || argument.parse::<f64>().is_ok()
    {
        return true;
    }
    if argument.starts_with(['"', '\'']) {
        // An escaped string is still a fixed value.
        return argument.len() >= 2 && argument.ends_with(&argument[..1]);
    }
    false
}

/// The test file's text with its import and `require` lines removed, read
/// from the analyzed snapshot; the test body alone when it cannot be read.
fn test_file_code(test: &TypeScriptTest, workspace_root: Option<&Path>) -> Option<String> {
    let text = workspace_root
        .and_then(|root| {
            crate::analysis::committed_source::read_source_bytes(root, &test.file)
                .ok()
                .flatten()
        })
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_else(|| test.body_text.clone());
    Some(
        text.lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                !(trimmed.starts_with("import ")
                    || (trimmed.starts_with("export ") && trimmed.contains(" from "))
                    || trimmed.contains("require("))
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// The method name and argument texts of the `.method(...)` call that
/// starts at `from` (after optional whitespace), when `method` is one of
/// [`SEARCH_METHODS`] and the call closes on this line.
fn searched_by(new: &[char], masked: &[char], from: usize) -> Option<(&'static str, Vec<String>)> {
    let mut index = skip_spaces(masked, from);
    if masked.get(index) != Some(&'.') {
        return None;
    }
    index = skip_spaces(masked, index + 1);
    let name_end = index
        + masked[index..]
            .iter()
            .take_while(|ch| ch.is_alphanumeric() || **ch == '_' || **ch == '$')
            .count();
    let name: String = masked[index..name_end].iter().collect();
    let method = SEARCH_METHODS.into_iter().find(|method| *method == name)?;
    let open = skip_spaces(masked, name_end);
    if masked.get(open) != Some(&'(') {
        return None;
    }
    let close = matching_close(masked, open)?;
    let inner: String = new[open + 1..=close].iter().collect();
    Some((method, balanced_call_arguments(&inner)?))
}

fn skip_spaces(chars: &[char], mut index: usize) -> usize {
    while chars.get(index).is_some_and(|ch| ch.is_whitespace()) {
        index += 1;
    }
    index
}

/// The bracket that closes the `(`, `[` or `{` at `open` in masked text.
fn matching_close(masked: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in masked.iter().enumerate().skip(open) {
        match ch {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// An identifier or a dotted member path (`s`, `opts.mode`, `this.name`).
fn identifier_path(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
                && part
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
        })
}

/// An arrow predicate `(p) => s.startsWith(p)` (or `endsWith`, `includes`)
/// or `p => p === s`: every input it accepts for an element holds the
/// element's text. `s` is an identifier path other than the parameter.
fn input_holds_element_predicate(argument: &str) -> bool {
    let Some((parameters, body)) = argument.split_once("=>") else {
        return false;
    };
    let parameters = parameters.trim();
    let parameter = parameters
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .map_or(parameters, |inner| {
            inner.split_once(':').map_or(inner, |(name, _)| name)
        })
        .trim();
    if !identifier_path(parameter) || parameter.contains('.') {
        return false;
    }
    let mut body = body.trim();
    while let Some(inner) = body
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        body = inner.trim();
    }
    let other = |text: &str| {
        let text = text.trim();
        identifier_path(text) && text != parameter && text.split('.').next() != Some(parameter)
    };
    // Strict equality only: loose `==` coerces, so `p == s` with `s = true`
    // matches an added `"01"` that the input does not hold (#18570 review).
    if let Some((left, right)) = body.split_once("===") {
        let (left, right) = (left.trim(), right.trim());
        return (left == parameter && other(right)) || (right == parameter && other(left));
    }
    ["startsWith", "endsWith", "includes"].iter().any(|method| {
        body.strip_suffix(&format!(".{method}({parameter})"))
            .is_some_and(other)
    })
}

/// Whether the value the appended replace at `at` reads can hold a needle
/// only when the input does. The chain before it must start at an
/// identifier path and consist of [`PRESERVING_CHAIN_METHODS`] calls and
/// replace calls whose replacement is a plain string, without `$`
/// substitutions, that holds no needle. An earlier replace can still join
/// the text around a match into a longer needle, so a needle longer than one
/// character is read only when no replace precedes it.
fn earlier_chain_cannot_produce(
    new: &[char],
    masked: &[char],
    at: usize,
    needles: &[String],
    case_insensitive: bool,
) -> bool {
    let fold = |text: &str| {
        if case_insensitive {
            text.to_lowercase()
        } else {
            text.to_string()
        }
    };
    let mut index = at;
    loop {
        let end = trim_end_index(masked, index);
        if end == 0 {
            return false;
        }
        if masked[end - 1] != ')' {
            // The chain's base: a whole identifier path.
            let start = masked[..end]
                .iter()
                .rposition(|ch| !(ch.is_alphanumeric() || *ch == '_' || *ch == '$' || *ch == '.'))
                .map_or(0, |position| position + 1);
            let base: String = new[start..end].iter().collect();
            let preceding = trim_end_index(masked, start);
            return identifier_path(&base)
                && (preceding == 0 || !matches!(masked[preceding - 1], ')' | ']' | '.' | '}'));
        }
        let Some(open) = matching_open(masked, end - 1) else {
            return false;
        };
        let name_end = trim_end_index(masked, open);
        let name_start = masked[..name_end]
            .iter()
            .rposition(|ch| !(ch.is_alphanumeric() || *ch == '_' || *ch == '$'))
            .map_or(0, |position| position + 1);
        let name: String = masked[name_start..name_end].iter().collect();
        let dot = trim_end_index(masked, name_start);
        if dot == 0 || masked[dot - 1] != '.' {
            return false;
        }
        if name == "replace" || name == "replaceAll" {
            let inner: String = new[open + 1..end].iter().collect();
            let Some(arguments) = balanced_call_arguments(&inner) else {
                return false;
            };
            let [_, replacement] = arguments.as_slice() else {
                return false;
            };
            let Some(replacement) = plain_string_literal(replacement.trim()) else {
                return false;
            };
            let replacement = fold(&replacement);
            if replacement.contains('$')
                || needles
                    .iter()
                    .any(|needle| needle.chars().count() > 1 || replacement.contains(&fold(needle)))
            {
                return false;
            }
        } else if !PRESERVING_CHAIN_METHODS.contains(&name.as_str())
            || new[open + 1..end - 1].iter().any(|ch| !ch.is_whitespace())
        {
            return false;
        }
        index = dot - 1;
    }
}

fn trim_end_index(chars: &[char], mut end: usize) -> usize {
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    end
}

/// The `(` that opens the `)` at `close` in masked text.
fn matching_open(masked: &[char], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..=close).rev() {
        match masked[index] {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (masked[index] == '(').then_some(index);
                }
            }
            _ => {}
        }
    }
    None
}
