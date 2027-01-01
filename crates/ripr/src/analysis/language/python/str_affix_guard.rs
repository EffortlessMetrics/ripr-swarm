//! `NAME.startswith(..)` / `NAME.endswith(..)` guards, for the guarded-arm
//! reader (#17965; RIPR-SPEC-0260, "Understood guard forms").
//!
//! `if path.endswith(".py"):` guards a line no test reaches when every call
//! passes `"notes.txt"`, and a strong exact-value oracle passes either way.
//! The guard reader refuses any call in a condition, because a call can
//! change what another operand reads. These two are read because nothing
//! they could change exists once the conditions below hold:
//!
//! - the conjunct is exactly `NAME.startswith(ARG)` or `NAME.endswith(ARG)`,
//!   optionally under `not`, where `ARG` is one plain string literal or a
//!   tuple of them. No start or end index, no keyword, no name, no prefixed,
//!   escaped, triple-quoted or concatenated literal;
//! - the call row binds `NAME` to a plain string literal of the same kind
//!   (the caller checks the binding is one the owner leaves alone). A `str`
//!   instance's methods cannot be replaced, so the call is the builtin one.
//!
//! Anything else is not this atom: the conjunct keeps its call, the reader
//! refuses the condition and the row keeps its credit. A row that binds
//! `NAME` to something other than a plain string (`None`, a number) raises
//! at the guard, which is not a truth value this reader reports.

/// One parsed `NAME.startswith(..)` / `NAME.endswith(..)` conjunct.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AffixAtom<'a> {
    pub(super) name: &'a str,
    suffix: bool,
    /// The decoded text of each literal the call may match.
    affixes: Vec<&'a str>,
}

impl AffixAtom<'_> {
    /// Whether the call holds for `value`, a bound literal in source
    /// spelling. `None` when the value is not a plain string literal.
    pub(super) fn holds(&self, value: &str) -> Option<bool> {
        let text = plain_string(value)?;
        Some(self.affixes.iter().any(|affix| {
            if self.suffix {
                text.ends_with(affix)
            } else {
                text.starts_with(affix)
            }
        }))
    }
}

/// `text` as an affix atom, or `None` when it is any other shape.
pub(super) fn affix_atom(text: &str) -> Option<AffixAtom<'_>> {
    let text = text.trim();
    let (name, rest) = text.split_once('.')?;
    let mut chars = name.chars();
    if !(chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_'))
    {
        return None;
    }
    let (suffix, rest) = match rest.strip_prefix("startswith(") {
        Some(rest) => (false, rest),
        None => (true, rest.strip_prefix("endswith(")?),
    };
    let argument = rest.strip_suffix(')')?.trim();
    let affixes = match argument.strip_prefix('(') {
        // A tuple of literals: `("a", "b")`, `("a",)`. A parenthesized single
        // literal `("a")` is one string and reads the same.
        Some(inner) => {
            let inner = inner.strip_suffix(')')?;
            let mut parts: Vec<&str> = split_literals(inner)?;
            if parts.last().is_some_and(|last| last.trim().is_empty()) {
                parts.pop();
            }
            parts
                .into_iter()
                .map(plain_string)
                .collect::<Option<Vec<_>>>()?
        }
        None => vec![plain_string(argument)?],
    };
    (!affixes.is_empty()).then_some(AffixAtom {
        name,
        suffix,
        affixes,
    })
}

/// Whether `conjunct`, with any leading `not` removed, is an affix atom.
/// Such a conjunct calls a builtin `str` method on literals only, so it
/// cannot change what another conjunct reads.
pub(super) fn is_affix_conjunct(conjunct: &str) -> bool {
    let conjunct = conjunct.trim();
    affix_atom(conjunct.strip_prefix("not ").unwrap_or(conjunct)).is_some()
}

/// The comma-separated pieces of a tuple body made only of quoted literals.
/// A comma inside a literal does not split; any text outside a literal other
/// than commas and whitespace refuses the whole body.
fn split_literals(body: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    for (index, ch) in body.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == ',' => {
                parts.push(&body[start..index]);
                start = index + 1;
            }
            None if ch.is_ascii_whitespace() => {}
            None => return None,
        }
    }
    if quote.is_some() {
        return None;
    }
    parts.push(&body[start..]);
    Some(parts)
}

/// The content of a plain string literal: one pair of matching quotes, no
/// prefix, no backslash, and no quote of its own kind inside (which a
/// triple-quoted or concatenated literal would have).
fn plain_string(literal: &str) -> Option<&str> {
    let literal = literal.trim();
    let quote = literal
        .chars()
        .next()
        .filter(|ch| matches!(ch, '"' | '\''))?;
    let body = literal.strip_prefix(quote)?.strip_suffix(quote)?;
    (!body.contains(quote) && !body.contains('\\')).then_some(body)
}
