//! #19024: the owner-side flow a changed `??` default needs before a test that
//! omits the option can be credited with observing it.
//!
//! The changed statement must run on every call that completes and its value
//! must reach the returned result. The adapter reads only two closed shapes
//! and refuses anything else:
//!
//! - `return <expr with the ?? chain>;` as the owner's first `return`, at the
//!   top level of the body;
//! - `const NAME = <expr with the ?? chain>;` at the top level of the body,
//!   whose `NAME` is declared once, never rebound, and read in the expression
//!   of the owner's first `return`, which is also at the top level and after
//!   the declaration.
//!
//! Nested blocks, loops, closures, `let`/`var`, an earlier `return`, a
//! re-declaration, shadowing or destructuring binding of `NAME`, an
//! assignment, and a read only behind `?`, `&&` or `||` all refuse.

use super::mock_payload_guard::{identifier_offsets, is_identifier_part, owner_body_from_mask};
use super::ts_mask_literals_and_comments;

/// `true` when the changed statement `line_text` of the owner `owner_source`
/// is a top-level `return` or `const` whose value reaches the first `return`.
pub(super) fn default_reaches_result(
    owner_source: &str,
    line_text: &str,
    params: &[String],
) -> bool {
    reaches_result(owner_source, line_text, params).is_some()
}

fn reaches_result(owner_source: &str, line_text: &str, params: &[String]) -> Option<()> {
    let head = line_text.trim();
    let masked = ts_mask_literals_and_comments(owner_source);
    if masked.len() != owner_source.len() {
        return None;
    }
    let body = owner_body_from_mask(&masked)?;
    let mut base = masked.len() - body.len();
    // An arrow with a block body: the statements are inside its braces.
    let lead = body.len() - body.trim_start().len();
    let mut text = body.as_str();
    if text.trim_start().starts_with('{') {
        text = &text[lead + 1..];
        base += lead + 1;
    }
    let mut starts = owner_source.match_indices(head).map(|(at, _)| at);
    let start = starts.next()?.checked_sub(base)?;
    if starts.next().is_some() {
        return None;
    }
    let tree = Tree::new(text)?;
    if start >= tree.text.len() || !tree.enclosing(start).is_empty() {
        return None;
    }
    let before = tree.text[..start].trim_end();
    if !(before.is_empty() || before.ends_with([';', '{', '}'])) {
        return None;
    }
    let returns: Vec<usize> = identifier_offsets(&tree.text, "return")
        .into_iter()
        .filter(|at| !tree.in_function(*at))
        .collect();
    let first = *returns.first()?;
    if starts_word(head, "return") {
        let newline_after = tree.text[start + "return".len()..]
            .trim_start_matches([' ', '\t'])
            .starts_with(['\n', '\r']);
        return (first == start && !newline_after).then_some(());
    }
    let rest = head.strip_prefix("const ")?;
    let name = rest.split_once('=')?.0.trim();
    if name.is_empty()
        || name.starts_with(|c: char| c.is_ascii_digit())
        || !name.chars().all(is_identifier_part)
        || params.iter().any(|param| param == name)
    {
        return None;
    }
    let occurrences = identifier_offsets(&tree.text, name);
    let declaration = *occurrences.iter().find(|at| **at > start)?;
    if tree.text[start..declaration].trim() != "const" {
        return None;
    }
    let mut reads = Vec::new();
    for &at in &occurrences {
        if at == declaration {
            continue;
        }
        if tree.is_object_key(at, name) {
            continue;
        }
        if !tree.is_plain_read(at, name) {
            return None;
        }
        reads.push(at);
    }
    // The owner's first `return` is at the top level, after the declaration,
    // and its expression reads the local ahead of any conditional operator.
    if !tree.enclosing(first).is_empty() || first < declaration {
        return None;
    }
    let end = tree.statement_end(first + "return".len());
    let expression = &tree.text[first + "return".len()..end];
    if expression.trim().is_empty()
        || expression.contains("=>")
        || !identifier_offsets(expression, "function").is_empty()
        || !identifier_offsets(expression, "class").is_empty()
    {
        return None;
    }
    let lead = first + "return".len();
    reads
        .iter()
        .any(|read| {
            *read > lead
                && *read < end
                && !["?", "&&", "||"]
                    .iter()
                    .any(|operator| tree.text[lead..*read].contains(operator))
        })
        .then_some(())
}

fn starts_word(text: &str, word: &str) -> bool {
    text.strip_prefix(word)
        .is_some_and(|rest| !rest.starts_with(is_identifier_part))
}

fn trailing_word(text: &str) -> &str {
    let text = text.trim_end();
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_identifier_part(*c))
        .last()
        .map_or(text.len(), |(at, _)| at);
    &text[start..]
}

/// The masked body up to its first unmatched closer, with every bracket pair.
struct Tree {
    text: String,
    /// `(open, close)` byte offsets of each balanced `()`, `[]`, `{}` pair.
    pairs: Vec<(usize, usize)>,
}

impl Tree {
    fn new(masked: &str) -> Option<Self> {
        let mut stack: Vec<(char, usize)> = Vec::new();
        let mut pairs = Vec::new();
        let mut end = masked.len();
        for (at, c) in masked.char_indices() {
            match c {
                '(' | '[' | '{' => stack.push((c, at)),
                ')' | ']' | '}' => {
                    let Some((open, open_at)) = stack.pop() else {
                        end = at;
                        break;
                    };
                    if !matches!((open, c), ('(', ')') | ('[', ']') | ('{', '}')) {
                        return None;
                    }
                    pairs.push((open_at, at));
                }
                _ => {}
            }
        }
        if end == masked.len() && !stack.is_empty() {
            return None;
        }
        pairs.retain(|(_, close)| *close < end);
        Some(Self {
            text: masked[..end].to_string(),
            pairs,
        })
    }

    fn enclosing(&self, at: usize) -> Vec<(usize, usize)> {
        let mut found: Vec<(usize, usize)> = self
            .pairs
            .iter()
            .copied()
            .filter(|(open, close)| *open < at && at < *close)
            .collect();
        found.sort_unstable();
        found
    }

    fn pair_closing_at(&self, close: usize) -> Option<usize> {
        self.pairs
            .iter()
            .find(|(_, end)| *end == close)
            .map(|(open, _)| *open)
    }

    fn pair_opening_at(&self, open: usize) -> Option<usize> {
        self.pairs
            .iter()
            .find(|(start, _)| *start == open)
            .map(|(_, close)| *close)
    }

    /// `true` only when `at` sits in a block that is surely a function body:
    /// after `=>`, or after the parameter list of a `function` or a method.
    /// An unclear block is not a function, so a `return` in it counts.
    fn in_function(&self, at: usize) -> bool {
        self.enclosing(at).into_iter().any(|(open, _)| {
            if !self.text[open..].starts_with('{') {
                return false;
            }
            let before = self.text[..open].trim_end();
            if before.ends_with("=>") {
                return true;
            }
            let Some(list) = before
                .strip_suffix(')')
                .and_then(|_| self.pair_closing_at(before.len() - 1))
            else {
                return false;
            };
            let word = trailing_word(&self.text[..list]);
            !word.is_empty()
                && !["if", "for", "while", "switch", "catch", "with", "await"].contains(&word)
        })
    }

    /// The end of the statement that starts at `from`: the next `;` or
    /// unmatched closer outside brackets.
    fn statement_end(&self, from: usize) -> usize {
        let mut depth = 0usize;
        for (offset, c) in self.text[from..].char_indices() {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    if depth == 0 {
                        return from + offset;
                    }
                    depth -= 1;
                }
                ';' if depth == 0 => return from + offset,
                _ => {}
            }
        }
        self.text.len()
    }

    /// `name:` directly after `{` or `,` names a property, not the local.
    fn is_object_key(&self, at: usize, name: &str) -> bool {
        let before = self.text[..at].trim_end();
        let after = self.text[at + name.len()..].trim_start();
        (before.ends_with('{') || before.ends_with(','))
            && after.starts_with(':')
            && !after.starts_with("::")
    }

    /// `true` when this mention is a read of the local: no declaration, shadow,
    /// binding pattern, parameter, assignment, update, spread or `for` target.
    fn is_plain_read(&self, at: usize, name: &str) -> bool {
        let before = self.text[..at].trim_end();
        if ["const", "let", "var", "function", "class"].contains(&trailing_word(before))
            || before.ends_with("...")
            || before.ends_with("++")
            || before.ends_with("--")
        {
            return false;
        }
        let after_at = at + name.len();
        let after = self.text[after_at..].trim_start();
        let assigned = after.starts_with('=') && !after.starts_with("==");
        let compound = [
            "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=",
            "||=", "??=", "++", "--",
        ]
        .iter()
        .any(|operator| after.starts_with(operator));
        if assigned || compound || starts_word(after, "of") || starts_word(after, "in") {
            return false;
        }
        // `name(...) {` declares a method; a call is not followed by a block.
        if after.starts_with('(')
            && let Some(open) = self.text[after_at..].find('(').map(|i| after_at + i)
            && let Some(close) = self.pair_opening_at(open)
            && self.text[close + 1..].trim_start().starts_with('{')
        {
            return false;
        }
        self.enclosing(at)
            .into_iter()
            .all(|(open, close)| self.group_binds_nothing(open, close))
    }

    /// `false` when the bracket group around a mention could be a parameter
    /// list or a binding or assignment pattern.
    fn group_binds_nothing(&self, open: usize, close: usize) -> bool {
        let before = self.text[..open].trim_end();
        let after = self.text[close + 1..].trim_start();
        if self.text[open..].starts_with('(') {
            let word = trailing_word(before);
            let block_after = after.starts_with('{');
            return !(after.starts_with("=>")
                || after.starts_with(':')
                || word == "function"
                || word == "catch"
                || (block_after
                    && !["if", "for", "while", "switch", "with", "await"].contains(&word)));
        }
        !(["const", "let", "var"].contains(&trailing_word(before))
            || (after.starts_with('=') && !after.starts_with("=="))
            || starts_word(after, "of")
            || starts_word(after, "in"))
    }
}
